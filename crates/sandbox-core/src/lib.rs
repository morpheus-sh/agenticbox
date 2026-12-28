mod runtime;

pub use runtime::ContainerRuntime;

use bollard::container::{
    Config, CreateContainerOptions, LogOutput, LogsOptions, RemoveContainerOptions,
    StartContainerOptions, StopContainerOptions, WaitContainerOptions,
};
use bollard::exec::{CreateExecOptions, StartExecResults};
use bollard::models::{HostConfig, MountTypeEnum};
use bollard::Docker;
use futures::StreamExt;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use uuid::Uuid;

pub use bollard::errors::Error as ContainerError;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SandboxConfig {
    pub image: String,
    pub cmd: Vec<String>,
    pub env: HashMap<String, String>,
    pub mounts: Vec<SandboxMount>,
    pub resources: SandboxResources,
    pub network_mode: String,
    pub working_dir: Option<String>,
    /// Container user (`Config.user`). Defaults to `SANDBOX_USER` (non-root).
    #[serde(default)]
    pub user: Option<String>,
    /// Request a GPU via the NVIDIA container runtime / CDI
    /// (e.g. `nvidia.com/gpu=all`). None = no GPU device access at all.
    #[serde(default)]
    pub gpu: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SandboxMount {
    pub source: String,
    pub target: String,
    pub read_only: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SandboxResources {
    pub memory_mb: Option<i64>,
    pub cpu_count: Option<i64>,
}

/// Process-count ceiling for a sandboxed container (fork-bomb guard).
pub const SANDBOX_PIDS_LIMIT: i64 = 256;

/// Non-root container user for sandboxed workloads.
pub const SANDBOX_USER: &str = "65532:65532";

impl Default for SandboxResources {
    fn default() -> Self {
        Self {
            memory_mb: Some(1024),
            cpu_count: Some(2),
        }
    }
}

pub struct SandboxHandle {
    pub id: String,
    client: Docker,
}

impl SandboxHandle {
    pub fn new(id: String, client: Docker) -> Self {
        Self { id, client }
    }

    pub async fn start(&self) -> anyhow::Result<()> {
        self.client
            .start_container(&self.id, None::<StartContainerOptions<String>>)
            .await?;
        Ok(())
    }

    pub async fn stop(&self, timeout: Option<i64>) -> anyhow::Result<()> {
        let opts = timeout.map(|t| StopContainerOptions { t });
        self.client.stop_container(&self.id, opts).await?;
        Ok(())
    }

    pub async fn remove(&self, force: bool) -> anyhow::Result<()> {
        let opts = RemoveContainerOptions {
            force,
            ..Default::default()
        };
        self.client.remove_container(&self.id, Some(opts)).await?;
        Ok(())
    }

    /// Stream logs (stdout + stderr) from the container in real-time.
    pub async fn stream_logs<F>(&self, on_line: F) -> anyhow::Result<()>
    where
        F: Fn(LogLine),
    {
        let options = Some(LogsOptions::<String> {
            follow: true,
            stdout: true,
            stderr: true,
            timestamps: false,
            ..Default::default()
        });

        let mut log_stream = self.client.logs(&self.id, options);
        while let Some(msg) = log_stream.next().await {
            match msg {
                Ok(LogOutput::StdOut { message }) => {
                    let text = String::from_utf8_lossy(&message);
                    for line in text.lines() {
                        on_line(LogLine::Stdout(line.to_string()));
                    }
                }
                Ok(LogOutput::StdErr { message }) => {
                    let text = String::from_utf8_lossy(&message);
                    for line in text.lines() {
                        on_line(LogLine::Stderr(line.to_string()));
                    }
                }
                Ok(_) => {}
                Err(e) => {
                    tracing::debug!("Log stream error: {:?}", e);
                    break;
                }
            }
        }
        Ok(())
    }

    /// Wait for the container to finish and return the exit code.
    pub async fn wait(&self) -> anyhow::Result<i64> {
        let options = Some(WaitContainerOptions {
            condition: "not-running",
        });

        let mut wait_stream = self.client.wait_container(&self.id, options);
        if let Some(msg) = wait_stream.next().await {
            match msg {
                Ok(resp) => Ok(resp.status_code),
                // bollard turns a non-zero exit into a wait error carrying the
                // code; that is the container's exit status, not a failure.
                Err(bollard::errors::Error::DockerContainerWaitError { code, .. }) => Ok(code),
                Err(e) => Err(anyhow::anyhow!("Wait failed: {:?}", e)),
            }
        } else {
            Ok(0)
        }
    }

    /// Exec into the container with an interactive stdin/stdout pipe.
    ///
    /// This is the ACP transport: the host can write to the agent's stdin
    /// and read from its stdout. The `on_output` callback receives each
    /// chunk of stdout/stderr as it arrives.
    ///
    /// The returned `ExecPipe` lets the caller write to the container's stdin.
    /// Drop it to close the pipe.
    pub async fn exec_interactive(
        &self,
        cmd: Vec<String>,
        tty: bool,
        on_output: impl Fn(ExecOutput) + Send + 'static,
    ) -> anyhow::Result<ExecPipe> {
        let exec = self
            .client
            .create_exec(
                &self.id,
                CreateExecOptions {
                    cmd: Some(cmd),
                    attach_stdout: Some(true),
                    attach_stderr: Some(!tty),
                    attach_stdin: Some(true),
                    tty: Some(tty),
                    ..Default::default()
                },
            )
            .await?;

        let exec_id = exec.id.clone();
        let client = self.client.clone();

        match self.client.start_exec(&exec.id, None).await? {
            StartExecResults::Attached { output, input } => {
                let input = Box::pin(input);
                let (exit_tx, exit_rx) = tokio::sync::oneshot::channel();

                tokio::spawn(async move {
                    let mut output = output;
                    while let Some(Ok(msg)) = output.next().await {
                        match msg {
                            LogOutput::StdOut { message } => {
                                let text = String::from_utf8_lossy(&message).to_string();
                                on_output(ExecOutput::Stdout(text));
                            }
                            LogOutput::StdErr { message } => {
                                let text = String::from_utf8_lossy(&message).to_string();
                                on_output(ExecOutput::Stderr(text));
                            }
                            _ => {}
                        }
                    }
                    // Output stream ended — fetch exit code
                    let code = match client.inspect_exec(&exec_id).await {
                        Ok(insp) => insp.exit_code.unwrap_or(0),
                        Err(_) => -1,
                    };
                    let _ = exit_tx.send(code);
                });

                Ok(ExecPipe {
                    input,
                    exit: exit_rx,
                })
            }
            StartExecResults::Detached => {
                Err(anyhow::anyhow!("Exec started detached — expected attached"))
            }
        }
    }

    /// Run a command inside the container and return when it finishes.
    /// Streams stdout/stderr to the callback. Non-interactive.
    pub async fn exec_and_wait(
        &self,
        cmd: Vec<String>,
        on_output: impl Fn(ExecOutput) + Send,
    ) -> anyhow::Result<i64> {
        let exec = self
            .client
            .create_exec(
                &self.id,
                CreateExecOptions {
                    cmd: Some(cmd),
                    attach_stdout: Some(true),
                    attach_stderr: Some(true),
                    attach_stdin: Some(false),
                    tty: Some(false),
                    ..Default::default()
                },
            )
            .await?;

        match self.client.start_exec(&exec.id, None).await? {
            StartExecResults::Attached {
                mut output,
                input: _,
            } => {
                while let Some(Ok(msg)) = output.next().await {
                    match msg {
                        LogOutput::StdOut { message } => {
                            let text = String::from_utf8_lossy(&message).to_string();
                            on_output(ExecOutput::Stdout(text));
                        }
                        LogOutput::StdErr { message } => {
                            let text = String::from_utf8_lossy(&message).to_string();
                            on_output(ExecOutput::Stderr(text));
                        }
                        _ => {}
                    }
                }

                let inspect = self.client.inspect_exec(&exec.id).await?;
                let exit_code = inspect.exit_code.unwrap_or(0);
                Ok(exit_code)
            }
            StartExecResults::Detached => {
                Err(anyhow::anyhow!("Exec started detached — expected attached"))
            }
        }
    }
}

/// A log line from the container — either stdout or stderr.
#[derive(Debug, Clone)]
pub enum LogLine {
    Stdout(String),
    Stderr(String),
}

/// Output from an exec'd process inside the container.
#[derive(Debug, Clone)]
pub enum ExecOutput {
    Stdout(String),
    Stderr(String),
}

/// A writable pipe to the stdin of an exec'd process inside the container.
/// The `exit` receiver resolves with the process exit code when it terminates.
pub struct ExecPipe {
    input: std::pin::Pin<Box<dyn tokio::io::AsyncWrite + Send>>,
    pub exit: tokio::sync::oneshot::Receiver<i64>,
}

impl ExecPipe {
    pub async fn write(&mut self, data: &[u8]) -> anyhow::Result<()> {
        use tokio::io::AsyncWriteExt;
        self.input.write_all(data).await?;
        self.input.flush().await?;
        Ok(())
    }

    pub async fn write_line(&mut self, line: &str) -> anyhow::Result<()> {
        self.write(line.as_bytes()).await?;
        self.write(b"\n").await?;
        Ok(())
    }
}

pub struct SandboxManager {
    client: Docker,
    runtime: ContainerRuntime,
    /// The socket/endpoint path the client is connected to (for diagnostics).
    socket: String,
}

impl SandboxManager {
    /// Create a `SandboxManager` by auto-detecting an available container runtime.
    ///
    /// Probes for Docker and Podman sockets in order of preference. See
    /// [`ContainerRuntime::detect`] for detection order and environment overrides.
    pub fn new() -> anyhow::Result<Self> {
        let (runtime, socket) = ContainerRuntime::detect()?;
        let client = Self::connect(&socket)?;
        Ok(Self {
            client,
            runtime,
            socket,
        })
    }

    /// Create a `SandboxManager` connected to an explicit runtime + endpoint.
    ///
    /// Use this when the caller has already resolved the runtime (e.g. from
    /// config) and does not want auto-detection.
    pub fn with_runtime(
        runtime: ContainerRuntime,
        socket: impl Into<String>,
    ) -> anyhow::Result<Self> {
        let socket = socket.into();
        let client = Self::connect(&socket)?;
        Ok(Self {
            client,
            runtime,
            socket,
        })
    }

    /// Which container runtime this manager is connected to.
    pub fn runtime(&self) -> ContainerRuntime {
        self.runtime
    }

    /// The socket/endpoint path the client is connected to.
    pub fn socket(&self) -> &str {
        &self.socket
    }

    /// Construct a bollard client for the given endpoint.
    ///
    /// On Unix, connects to a Unix socket path. On non-Unix (Windows/macOS),
    /// delegates to bollard's platform-aware `connect_with_local_defaults()`
    /// for standard Docker Desktop / named-pipe connections.
    #[cfg(unix)]
    fn connect(socket: &str) -> anyhow::Result<Docker> {
        // DOCKER_HOST-style URLs or "default" — let bollard resolve the endpoint.
        if socket == "default"
            || socket.starts_with("unix://")
            || socket.starts_with("tcp://")
            || socket.starts_with("http://")
            || socket.starts_with("https://")
            || socket.starts_with("npipe://")
        {
            Ok(Docker::connect_with_local_defaults()?)
        } else {
            // Bare socket path (e.g. /var/run/docker.sock).
            Ok(Docker::connect_with_unix(
                socket,
                120,
                bollard::API_DEFAULT_VERSION,
            )?)
        }
    }

    #[cfg(not(unix))]
    fn connect(socket: &str) -> anyhow::Result<Docker> {
        // On Windows, bollard's defaults handle Docker Desktop's named pipe.
        // Custom npipe:// or tcp:// endpoints are handled via DOCKER_HOST.
        let _ = socket; // acknowledged; bollard handles the platform default.
        Ok(Docker::connect_with_local_defaults()?)
    }

    /// Check if a Docker image exists locally.
    pub async fn image_exists(&self, image: &str) -> bool {
        self.client.inspect_image(image).await.is_ok()
    }

    /// Pull an image from registry. Prints progress via callback.
    pub async fn pull_image<F>(&self, image: &str, on_progress: F) -> anyhow::Result<()>
    where
        F: Fn(&str),
    {
        use bollard::image::CreateImageOptions;

        let mut stream = self.client.create_image(
            Some(CreateImageOptions::<String> {
                from_image: image.to_string(),
                ..Default::default()
            }),
            None,
            None,
        );

        while let Some(msg) = stream.next().await {
            match msg {
                Ok(info) => {
                    if let Some(status) = &info.status {
                        on_progress(status);
                    }
                }
                Err(e) => {
                    return Err(anyhow::anyhow!("Pull failed: {:?}", e));
                }
            }
        }
        Ok(())
    }

    pub async fn create(&self, config: SandboxConfig) -> anyhow::Result<SandboxHandle> {
        let id = format!("sandbox-{}", Uuid::new_v4());
        let container_config = container_config(&config);

        self.client
            .create_container(
                Some(CreateContainerOptions {
                    name: id.clone(),
                    ..Default::default()
                }),
                container_config,
            )
            .await?;

        Ok(SandboxHandle::new(id, self.client.clone()))
    }
}

/// Pure builder for the container spec of a sandbox. Kept free of Docker so
/// the hardening posture (capabilities dropped, read-only rootfs, pids limit,
/// non-root user) is unit-testable without a daemon.
///
/// `podman_hardening_flags` below mirrors this builder for the CLI path and a
/// test asserts the two agree — if you change a hardening knob here, change it
/// there too.
pub fn container_config(config: &SandboxConfig) -> Config<String> {
        let host_config = HostConfig {
            mounts: Some(
                config
                    .mounts
                    .iter()
                    .map(|m| bollard::models::Mount {
                        target: Some(m.target.clone()),
                        source: Some(m.source.clone()),
                        read_only: Some(m.read_only),
                        typ: Some(MountTypeEnum::BIND),
                        ..Default::default()
                    })
                    .collect(),
            ),
            memory: config.resources.memory_mb.map(|m| m * 1024 * 1024),
            cpu_count: config.resources.cpu_count,
            network_mode: Some(config.network_mode.clone()),
            // Security hardening: drop every Linux capability, forbid
            // privilege escalation and new namespaces, and bound the process
            // count. The image's own USER still applies; we never request
            // privileged or a host user namespace.
            cap_drop: Some(vec!["ALL".to_string()]),
            cap_add: None,
            privileged: Some(false),
            security_opt: Some(vec![
                "no-new-privileges:true".to_string(),
                // "seccomp=default" is not valid for the Docker API: the value
                // must be a JSON profile, not a name. Omit it and let the
                // daemon apply its default seccomp profile.
            ]),
            readonly_rootfs: Some(true),
            pids_limit: Some(SANDBOX_PIDS_LIMIT),
            // GPU device request, when the caller asked for one. `gpu` holds a
            // fully-qualified CDI device name (e.g. `nvidia.com/gpu=all`):
            // driver = everything before '=', device_ids = everything after.
            // No request means the container cannot see the GPU at all.
            //
            // Docker honours `DeviceRequests`. Podman's Docker-compatible API
            // ignores it, and Podman rejects a CDI name in `Devices`
            // (`stat nvidia.com/gpu=all: no such file`). A `/dev/dxg` device
            // mapping alone makes the node appear but NVML cannot open the
            // driver through it, so Podman needs CDI resolution (only the
            // `podman` CLI does that). The CLI therefore takes a separate
            // path for GPU requests; this field stays for Docker.
            //
            // `gpu` is kept verbatim as a single device id: a CDI name is not
            // a driver + id pair, and splitting it on `=` produced
            // driver="nvidia.com/gpu", device_ids=["nvidia.com/gpu"] and
            // capabilities=[["all"]], which Docker does not recognise. Emit the
            // name as the id and leave driver/capabilities unset so the daemon
            // resolves it as-is.
            device_requests: config
                .gpu
                .as_ref()
                .map(|cdi| {
                    vec![bollard::models::DeviceRequest {
                        device_ids: Some(vec![cdi.clone()]),
                        ..Default::default()
                    }]
                }),
            ..Default::default()
        };

        Config {
            image: Some(config.image.clone()),
            cmd: Some(config.cmd.clone()),
            env: Some(
                config
                    .env
                    .iter()
                    .map(|(k, v)| format!("{}={}", k, v))
                    .collect(),
            ),
            working_dir: config.working_dir.clone(),
            // Non-root by default: the image's own USER cannot be relied on,
            // so pin a non-root UID/GID (65532 = nobody:nogroup).
            user: Some(config.user.clone().unwrap_or_else(|| SANDBOX_USER.to_string())),
            host_config: Some(host_config),
            ..Default::default()
        }
}

/// Flags the `podman` CLI needs to reproduce the hardening that
/// `container_config` expresses as a HostConfig — for the GPU path, where CDI
/// resolution only happens in the CLI. Derived from the same `SandboxConfig`
/// so the two paths cannot drift.
pub fn podman_hardening_flags(config: &SandboxConfig) -> Vec<String> {
    let mut flags = vec![
        "--read-only".to_string(),
        "--cap-drop=ALL".to_string(),
        "--security-opt=no-new-privileges".to_string(),
        "--pids-limit".to_string(),
        SANDBOX_PIDS_LIMIT.to_string(),
        "--network".to_string(),
        config.network_mode.clone(),
        "--user".to_string(),
        config.user.clone().unwrap_or_else(|| SANDBOX_USER.to_string()),
    ];
    if let Some(mem_mb) = config.resources.memory_mb {
        flags.push("--memory".to_string());
        flags.push(format!("{}m", mem_mb));
    }
    if let Some(cpus) = config.resources.cpu_count {
        flags.push("--cpus".to_string());
        flags.push(cpus.to_string());
    }
    if let Some(workdir) = &config.working_dir {
        flags.push("--workdir".to_string());
        flags.push(workdir.clone());
    }
    flags
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(user: Option<&str>) -> SandboxConfig {
        SandboxConfig {
            image: "agenticbox/sandbox:latest".into(),
            cmd: vec!["sleep".into(), "60".into()],
            env: HashMap::new(),
            mounts: vec![SandboxMount {
                source: "/tmp/ws".into(),
                target: "/workspace".into(),
                read_only: false,
            }],
            resources: SandboxResources::default(),
            network_mode: "none".into(),
            working_dir: Some("/workspace".into()),
            user: user.map(str::to_string),
            gpu: None,
        }
    }

    #[test]
    fn host_config_drops_all_capabilities() {
        let hc = container_config(&config(None)).host_config.unwrap();
        assert_eq!(hc.cap_drop, Some(vec!["ALL".to_string()]));
        assert_eq!(hc.cap_add, None);
        assert_eq!(hc.privileged, Some(false));
    }

    #[test]
    fn host_config_forbids_privilege_escalation() {
        let hc = container_config(&config(None)).host_config.unwrap();
        let opts = hc.security_opt.unwrap();
        assert!(opts.iter().any(|o| o.starts_with("no-new-privileges")));
        // Default seccomp comes from the daemon; we never pass a literal
        // "seccomp=default" (the Docker API rejects non-JSON seccomp values).
        assert!(!opts.iter().any(|o| o == "seccomp=default"));
    }

    #[test]
    fn host_config_readonly_rootfs_and_pid_limit() {
        let hc = container_config(&config(None)).host_config.unwrap();
        assert_eq!(hc.readonly_rootfs, Some(true));
        assert_eq!(hc.pids_limit, Some(SANDBOX_PIDS_LIMIT));
    }

    #[test]
    fn host_config_keeps_resources_and_network() {
        let hc = container_config(&config(None)).host_config.unwrap();
        assert_eq!(hc.memory, Some(1024 * 1024 * 1024));
        assert_eq!(hc.cpu_count, Some(2));
        assert_eq!(hc.network_mode, Some("none".to_string()));
        assert_eq!(hc.mounts.as_ref().unwrap().len(), 1);
    }

    #[test]
    fn container_user_defaults_to_non_root() {
        let c = container_config(&config(None));
        assert_eq!(c.user, Some(SANDBOX_USER.to_string()));
        assert_ne!(c.user.as_deref(), Some("0"));
        assert_ne!(c.user.as_deref(), Some("root"));
    }

    #[test]
    fn container_user_can_be_overridden() {
        let c = container_config(&config(Some("1000:1000")));
        assert_eq!(c.user, Some("1000:1000".to_string()));
    }

    #[test]
    fn container_image_and_cmd_are_forwarded() {
        let c = container_config(&config(None));
        assert_eq!(c.image, Some("agenticbox/sandbox:latest".into()));
        assert_eq!(c.cmd, Some(vec!["sleep".into(), "60".into()]));
        assert_eq!(c.working_dir, Some("/workspace".into()));
    }

    #[test]
    fn no_gpu_request_means_no_device_requests() {
        let hc = container_config(&config(None)).host_config.unwrap();
        assert!(hc.device_requests.is_none());
    }

    #[test]
    fn gpu_request_becomes_cdi_device_request() {
        let mut cfg = config(None);
        cfg.gpu = Some("nvidia.com/gpu=all".into());
        let hc = container_config(&cfg).host_config.unwrap();
        let reqs = hc.device_requests.expect("device request emitted");
        assert_eq!(reqs.len(), 1);
        let ids = reqs[0].device_ids.as_ref().unwrap();
        assert_eq!(ids, &vec!["nvidia.com/gpu=all".to_string()]);
        // The /dev/dxg mapping was removed: it never reaches NVML on Podman.
        assert!(hc.devices.is_none());
    }

    #[test]
    fn podman_hardening_flags_match_the_api_host_config() {
        let cfg = config(None);
        let hc = container_config(&cfg).host_config.unwrap();
        let flags = podman_hardening_flags(&cfg);

        // Every hardening knob the API path sets has a CLI equivalent.
        if hc.readonly_rootfs == Some(true) {
            assert!(flags.iter().any(|f| f == "--read-only"));
        }
        assert_eq!(
            hc.cap_drop,
            Some(vec!["ALL".to_string()]),
            "cap drop is mirrored as --cap-drop=ALL below"
        );
        assert!(flags.iter().any(|f| f == "--cap-drop=ALL"));
        assert!(hc
            .security_opt
            .unwrap()
            .iter()
            .any(|o| o.starts_with("no-new-privileges")));
        assert!(flags.iter().any(|f| f == "--security-opt=no-new-privileges"));
        assert!(flags.contains(&"--pids-limit".to_string()));
        assert!(flags.contains(&hc.pids_limit.unwrap().to_string()));
        let network = hc.network_mode.unwrap();
        let net_idx = flags.iter().position(|f| f == "--network").unwrap();
        assert_eq!(flags[net_idx + 1], network);
        let mem_idx = flags.iter().position(|f| f == "--memory").unwrap();
        assert_eq!(
            flags[mem_idx + 1],
            format!("{}m", hc.memory.unwrap() / (1024 * 1024))
        );
        let cpus_idx = flags.iter().position(|f| f == "--cpus").unwrap();
        assert_eq!(flags[cpus_idx + 1], hc.cpu_count.unwrap().to_string());
        let wd_idx = flags.iter().position(|f| f == "--workdir").unwrap();
        assert_eq!(flags[wd_idx + 1], cfg.working_dir.clone().unwrap());
        let user_idx = flags.iter().position(|f| f == "--user").unwrap();
        assert_eq!(flags[user_idx + 1], SANDBOX_USER);
    }

    #[test]
    fn podman_hardening_flags_follow_the_config() {
        let mut cfg = config(None);
        cfg.user = Some("1000:1000".into());
        cfg.resources = SandboxResources {
            memory_mb: Some(4096),
            cpu_count: Some(4),
        };
        let flags = podman_hardening_flags(&cfg);
        let user_idx = flags.iter().position(|f| f == "--user").unwrap();
        assert_eq!(flags[user_idx + 1], "1000:1000");
        let mem_idx = flags.iter().position(|f| f == "--memory").unwrap();
        assert_eq!(flags[mem_idx + 1], "4096m");
        let cpus_idx = flags.iter().position(|f| f == "--cpus").unwrap();
        assert_eq!(flags[cpus_idx + 1], "4");
    }
}
