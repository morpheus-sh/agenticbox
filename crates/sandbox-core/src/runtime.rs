#[cfg(unix)]
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContainerRuntime {
    Docker,

    Podman,
}

impl ContainerRuntime {
    pub fn display_name(&self) -> &'static str {
        match self {
            Self::Docker => "Docker",
            Self::Podman => "Podman",
        }
    }

    #[cfg(unix)]
    fn unix_socket_candidates(&self) -> Vec<PathBuf> {
        match self {
            Self::Docker => {
                let mut sockets = vec![PathBuf::from("/var/run/docker.sock")];

                if let Some(home) = std::env::var_os("HOME") {
                    sockets.push(PathBuf::from(&home).join(".docker/run/docker.sock"));
                }
                sockets
            }
            Self::Podman => {
                let mut sockets = vec![PathBuf::from("/run/podman/podman.sock")];

                if let Ok(xdg) = std::env::var("XDG_RUNTIME_DIR") {
                    sockets.push(PathBuf::from(xdg).join("podman/podman.sock"));
                }
                sockets
            }
        }
    }

    #[cfg(unix)]
    fn describe_candidate_sockets(&self) -> Vec<String> {
        self.unix_socket_candidates()
            .iter()
            .map(|p| p.display().to_string())
            .collect()
    }

    #[cfg(unix)]
    pub fn detect() -> anyhow::Result<(Self, String)> {
        use std::path::Path;

        if let Ok(socket) = std::env::var("AGENTICBOX_CONTAINER_SOCKET") {
            let runtime = if socket.contains("podman") {
                Self::Podman
            } else {
                Self::Docker
            };
            tracing::info!(
                runtime = runtime.display_name(),
                socket = %socket,
                "Runtime via AGENTICBOX_CONTAINER_SOCKET override"
            );
            return Ok((runtime, socket));
        }

        if let Ok(host) = std::env::var("DOCKER_HOST") {
            tracing::info!("Runtime via DOCKER_HOST env var (assuming Docker)");
            return Ok((Self::Docker, host));
        }

        for runtime in [Self::Docker, Self::Podman] {
            for socket in runtime.unix_socket_candidates() {
                if Path::new(&socket).exists() {
                    let path = socket.to_string_lossy().to_string();
                    tracing::info!(
                        runtime = runtime.display_name(),
                        socket = %path,
                        "Runtime auto-detected"
                    );
                    return Ok((runtime, path));
                }
            }
        }

        let all_sockets: Vec<String> = [Self::Docker, Self::Podman]
            .iter()
            .flat_map(|r| r.describe_candidate_sockets())
            .collect();

        anyhow::bail!(
            "No container runtime found.\n\
             Checked sockets: {}\n\
             \n\
             To fix:\n  \
             • Start Docker Desktop / Rancher Desktop / `systemctl start docker`\n  \
             • Or start Podman: `systemctl --user start podman.socket`\n  \
             • Or set AGENTICBOX_CONTAINER_SOCKET=/path/to/socket",
            all_sockets.join(", ")
        )
    }

    #[cfg(not(unix))]
    pub fn detect() -> anyhow::Result<(Self, String)> {
        if let Ok(socket) = std::env::var("AGENTICBOX_CONTAINER_SOCKET") {
            let runtime = if socket.contains("podman") {
                Self::Podman
            } else {
                Self::Docker
            };
            return Ok((runtime, socket));
        }

        if let Ok(host) = std::env::var("DOCKER_HOST") {
            return Ok((Self::Docker, host));
        }

        Ok((Self::Docker, String::from("default")))
    }
}
