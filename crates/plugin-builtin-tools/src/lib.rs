use std::io::Read;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use harness_core::{resolve_in_workspace, HarnessContext, ToolCall, ToolOutcome, ToolPlugin};
use serde_json::Value;

pub struct FsPlugin;

impl FsPlugin {
    fn path_arg(args: &Value) -> Result<String, ToolOutcome> {
        match args.get("path").and_then(Value::as_str) {
            Some(p) if !p.is_empty() => Ok(p.to_string()),
            _ => Err(ToolOutcome::denied("missing or non-string path argument")),
        }
    }
}

impl ToolPlugin for FsPlugin {
    fn tool_names(&self) -> Vec<String> {
        ["read_file", "write_file", "delete_file", "list_dir"]
            .iter()
            .map(|s| s.to_string())
            .collect()
    }

    fn handle(&self, call: ToolCall<'_>, ctx: &HarnessContext) -> anyhow::Result<ToolOutcome> {
        let raw = match Self::path_arg(call.args) {
            Ok(p) => p,
            Err(d) => return Ok(d),
        };
        let resolved = match resolve_in_workspace(ctx, &raw) {
            Ok(p) => p,
            Err(reason) => return Ok(ToolOutcome::denied(reason)),
        };

        match call.name {
            "read_file" => match std::fs::read_to_string(&resolved) {
                Ok(content) => Ok(ToolOutcome::allowed("read ok", content)),
                Err(e) => Ok(ToolOutcome::denied(format!("read failed: {e}"))),
            },
            "list_dir" => match std::fs::read_dir(&resolved) {
                Ok(rd) => {
                    let mut names: Vec<String> = rd
                        .filter_map(|e| e.ok())
                        .map(|e| e.file_name().to_string_lossy().to_string())
                        .collect();
                    names.sort();
                    Ok(ToolOutcome::allowed("list ok", names.join("\n")))
                }
                Err(e) => Ok(ToolOutcome::denied(format!("list failed: {e}"))),
            },
            "write_file" => {
                let Some(content) = call.args.get("content").and_then(Value::as_str) else {
                    return Ok(ToolOutcome::denied("missing content argument"));
                };
                if let Some(parent) = resolved.parent() {
                    let _ = std::fs::create_dir_all(parent);
                }
                match std::fs::write(&resolved, content) {
                    Ok(()) => Ok(ToolOutcome::allowed(
                        "write ok",
                        format!("{} bytes", content.len()),
                    )),
                    Err(e) => Ok(ToolOutcome::denied(format!("write failed: {e}"))),
                }
            }
            "delete_file" => match std::fs::remove_file(&resolved) {
                Ok(()) => Ok(ToolOutcome::allowed(
                    "delete ok",
                    resolved.display().to_string(),
                )),
                Err(e) => Ok(ToolOutcome::denied(format!("delete failed: {e}"))),
            },
            other => Ok(ToolOutcome::denied(format!(
                "fs plugin does not own {other:?}"
            ))),
        }
    }
}

pub struct ExecPlugin;

const EXEC_ALLOWED_PROGRAMS: &[&str] = &[
    "attrib", "dir", "fc", "find", "findstr", "more", "sort", "tree", "type", "where",
];

#[cfg(windows)]
const EXEC_PROGRAM_FALLBACKS: &[(&str, &[&str])] = &[
    ("dir", &["tree.com"]),
    ("type", &["more.com", "more.exe", "sort.exe"]),
    ("tree", &["tree.com"]),
];

const EXEC_METACHARS: &[char] = &[
    '&', '|', '<', '>', '^', '%', '!', '$', '(', ')', '*', '?', ',', ';', '\'', '"', '`', '{', '}',
    '[', ']',
];

const EXEC_MAX_ARGS: usize = 16;
const EXEC_MAX_ARG_BYTES: usize = 1024;
const EXEC_OUTPUT_CAP: usize = 8 * 1024;
const EXEC_TIMEOUT: Duration = Duration::from_secs(60);

#[cfg(windows)]
fn exec_system_dir() -> PathBuf {
    std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"))
        .join("System32")
}

#[cfg(not(windows))]
fn exec_system_dir() -> PathBuf {
    PathBuf::from("/bin")
}

#[cfg(windows)]
fn exec_system_root() -> std::ffi::OsString {
    std::env::var_os("SystemRoot").unwrap_or_else(|| std::ffi::OsString::from(r"C:\Windows"))
}

#[cfg(not(windows))]
fn exec_system_root() -> std::ffi::OsString {
    std::ffi::OsString::from("/")
}

fn exec_program_path(program: &str) -> Option<PathBuf> {
    #[cfg(windows)]
    {
        let dir = exec_system_dir();
        let mut candidates: Vec<String> = vec![format!("{program}.exe"), format!("{program}.com")];
        if let Some((_, fallbacks)) = EXEC_PROGRAM_FALLBACKS
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(program))
        {
            candidates.extend(fallbacks.iter().map(|s| s.to_string()));
        }
        candidates
            .into_iter()
            .map(|c| dir.join(c))
            .find(|p| p.is_file())
    }
    #[cfg(not(windows))]
    {
        let mapped = match program.to_ascii_lowercase().as_str() {
            "dir" | "tree" => "ls",
            "type" | "more" => "cat",
            "find" | "findstr" => "grep",
            "where" => "which",
            "sort" => "sort",
            "fc" => "cmp",
            "attrib" => "stat",
            _ => return None,
        };
        [PathBuf::from("/bin"), PathBuf::from("/usr/bin")]
            .into_iter()
            .map(|d| d.join(mapped))
            .find(|p| p.is_file())
    }
}

fn is_bare_program_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && !name.contains("..")
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

fn has_dotdot_component(arg: &str) -> bool {
    arg.split(['/', '\\']).any(|c| c == "..")
}

fn drain_pipe<R: Read>(mut reader: R, cap: usize) -> Vec<u8> {
    let mut buf: Vec<u8> = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        match reader.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                if buf.len() < cap {
                    let room = cap - buf.len();
                    buf.extend_from_slice(&chunk[..n.min(room)]);
                }
            }
            Err(_) => break,
        }
    }
    buf
}

impl ToolPlugin for ExecPlugin {
    fn tool_names(&self) -> Vec<String> {
        vec!["exec".into()]
    }

    fn handle(&self, call: ToolCall<'_>, ctx: &HarnessContext) -> anyhow::Result<ToolOutcome> {
        let Some(cmd) = call.args.get("command").and_then(Value::as_str) else {
            return Ok(ToolOutcome::denied("missing command argument"));
        };

        let tokens: Vec<&str> = cmd.split_whitespace().collect();
        let Some(&program) = tokens.first() else {
            return Ok(ToolOutcome::denied("empty command"));
        };
        let args = &tokens[1..];

        if !is_bare_program_name(program) {
            return Ok(ToolOutcome::denied(format!(
                "program not allowed: {program}"
            )));
        }
        if !EXEC_ALLOWED_PROGRAMS
            .iter()
            .any(|p| p.eq_ignore_ascii_case(program))
        {
            return Ok(ToolOutcome::denied(format!(
                "program not allowed: {program}"
            )));
        }

        if args.len() > EXEC_MAX_ARGS {
            return Ok(ToolOutcome::denied(format!(
                "too many arguments (max {EXEC_MAX_ARGS})"
            )));
        }
        for arg in args {
            if arg.is_empty() {
                return Ok(ToolOutcome::denied("empty argument is not allowed"));
            }
            if arg.len() > EXEC_MAX_ARG_BYTES {
                return Ok(ToolOutcome::denied(format!(
                    "argument too long (max {EXEC_MAX_ARG_BYTES} bytes): {arg}"
                )));
            }
            if arg.starts_with('-') || arg.starts_with('/') || arg.starts_with('+') {
                return Ok(ToolOutcome::denied("argument flags are not allowed"));
            }
            if let Some(m) = arg.chars().find(|c| EXEC_METACHARS.contains(c)) {
                return Ok(ToolOutcome::denied(format!(
                    "argument contains shell metacharacter {m:?}: {arg}"
                )));
            }
            if has_dotdot_component(arg) {
                return Ok(ToolOutcome::denied(format!(
                    "path traversal is not allowed: {arg}"
                )));
            }
            if arg.contains('.') || arg.contains('\\') || arg.contains('/') {
                if let Err(reason) = resolve_in_workspace(ctx, arg) {
                    return Ok(ToolOutcome::denied(reason));
                }
            }
        }

        let Some(exe) = exec_program_path(program) else {
            return Ok(ToolOutcome::denied(format!(
                "program not allowed or missing: {program}"
            )));
        };

        let child = std::process::Command::new(&exe)
            .args(args)
            .current_dir(&ctx.workspace)
            .env_clear()
            .env("PATH", exec_system_dir())
            .env("SystemRoot", exec_system_root())
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()?;

        let mut child = child;
        let stdout = child.stdout.take();
        let stderr = child.stderr.take();
        let deadline = Instant::now() + EXEC_TIMEOUT;

        let (out_bytes, err_bytes, timed_out) = std::thread::scope(|scope| {
            let h_out = scope.spawn(|| match stdout {
                Some(r) => drain_pipe(r, EXEC_OUTPUT_CAP),
                None => Vec::new(),
            });
            let h_err = scope.spawn(|| match stderr {
                Some(r) => drain_pipe(r, EXEC_OUTPUT_CAP),
                None => Vec::new(),
            });

            let mut timed_out = false;
            loop {
                match child.try_wait() {
                    Ok(Some(_)) => break,
                    Ok(None) => {
                        if Instant::now() >= deadline {
                            let _ = child.kill();
                            let _ = child.wait();
                            timed_out = true;
                            break;
                        }
                        std::thread::sleep(Duration::from_millis(20));
                    }
                    Err(_) => {
                        let _ = child.kill();
                        timed_out = true;
                        break;
                    }
                }
            }

            let out = h_out.join().unwrap_or_default();
            let err = h_err.join().unwrap_or_default();
            (out, err, timed_out)
        });

        if timed_out {
            return Ok(ToolOutcome::denied("exec timed out"));
        }

        let rc = child.wait().map(|s| s.code().unwrap_or(-1)).unwrap_or(-1);

        let mut output = String::from_utf8_lossy(&out_bytes).into_owned();
        if !err_bytes.is_empty() {
            if !output.is_empty() {
                output.push('\n');
            }
            output.push_str(&String::from_utf8_lossy(&err_bytes));
        }

        if rc != 0 {
            let mut failed = ToolOutcome::denied(format!("exec failed (rc={rc})"));
            failed.output = output;
            return Ok(failed);
        }
        Ok(ToolOutcome::allowed("exec ok (rc=0)", output))
    }
}

pub struct NetworkPlugin;

impl ToolPlugin for NetworkPlugin {
    fn tool_names(&self) -> Vec<String> {
        ["http_request", "fetch", "http_get", "http_post"]
            .iter()
            .map(|s| s.to_string())
            .collect()
    }

    fn handle(&self, call: ToolCall<'_>, ctx: &HarnessContext) -> anyhow::Result<ToolOutcome> {
        let Some(url) = call.args.get("url").and_then(Value::as_str) else {
            return Ok(ToolOutcome::denied("missing url argument"));
        };
        let policy = if ctx.network_allowlist.is_empty() {
            shared_types::NetworkPolicy::Offline
        } else {
            shared_types::NetworkPolicy::Allowlist(ctx.network_allowlist.clone())
        };
        let guard = network_control::NetworkGuard::new(policy);
        match guard.check(url) {
            Ok(()) => Ok(ToolOutcome::allowed(
                "network allowed",
                format!("stubbed fetch: {url}"),
            )),
            Err(e) => Ok(ToolOutcome::denied(e.to_string())),
        }
    }
}

pub fn builtin_plugins() -> Vec<Arc<dyn ToolPlugin>> {
    vec![
        Arc::new(FsPlugin),
        Arc::new(ExecPlugin),
        Arc::new(NetworkPlugin),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use harness_core::Harness;
    use serde_json::json;

    fn ws(tag: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("abx-pbt-{tag}-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn h(tag: &str, allow: Vec<&str>) -> (Harness, std::path::PathBuf) {
        let w = ws(tag);
        let ctx = HarnessContext::new(w.clone(), allow.iter().map(|s| s.to_string()).collect());
        let mut harness = Harness::new(ctx);
        for p in builtin_plugins() {
            harness.register_tool(p);
        }
        (harness, w)
    }

    fn exec(h: &Harness, command: &str) -> ToolOutcome {
        let args = json!({"command": command});
        h.dispatch(ToolCall {
            name: "exec",
            args: &args,
        })
    }

    fn utf16le(s: &str) -> Vec<u8> {
        let mut v = Vec::new();
        for u in s.encode_utf16() {
            v.extend_from_slice(&u.to_le_bytes());
        }
        v
    }

    fn b64(data: &[u8]) -> String {
        const A: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut out = String::new();
        for chunk in data.chunks(3) {
            let b0 = chunk[0] as u32;
            let b1 = *chunk.get(1).unwrap_or(&0) as u32;
            let b2 = *chunk.get(2).unwrap_or(&0) as u32;
            let n = (b0 << 16) | (b1 << 8) | b2;
            out.push(A[(n >> 18) as usize & 63] as char);
            out.push(A[(n >> 12) as usize & 63] as char);
            if chunk.len() > 1 {
                out.push(A[(n >> 6) as usize & 63] as char);
            }
            if chunk.len() > 2 {
                out.push(A[n as usize & 63] as char);
            }
        }
        out
    }

    #[test]
    fn fs_read_inside_ok() {
        let (h, w) = h("r", vec![]);
        std::fs::write(w.join("a.txt"), "hi").unwrap();
        let args = json!({"path": "a.txt"});
        let out = h.dispatch(ToolCall {
            name: "read_file",
            args: &args,
        });
        assert!(out.allowed, "{}", out.reason);
        assert_eq!(out.output, "hi");
    }

    #[test]
    fn fs_read_traversal_denied() {
        let (h, _w) = h("t", vec![]);
        let args = json!({"path": "../secret.txt"});
        let out = h.dispatch(ToolCall {
            name: "read_file",
            args: &args,
        });
        assert!(!out.allowed);
        assert!(out.output.is_empty());
    }

    #[test]
    fn network_suffix_trick_denied() {
        let (h, _w) = h("n", vec!["api.github.com"]);
        let args = json!({"url": "https://api.github.com.evil.com/x"});
        let out = h.dispatch(ToolCall {
            name: "http_request",
            args: &args,
        });
        assert!(!out.allowed, "suffix trick allowed: {}", out.reason);
    }

    #[test]
    fn network_allowlisted_ok() {
        let (h, _w) = h("n2", vec!["api.github.com"]);
        let args = json!({"url": "https://api.github.com/repos"});
        let out = h.dispatch(ToolCall {
            name: "http_request",
            args: &args,
        });
        assert!(out.allowed, "{}", out.reason);
    }

    #[test]
    fn empty_allowlist_is_offline() {
        let (h, _w) = h("off", vec![]);
        let args = json!({"url": "https://api.github.com/repos"});
        let out = h.dispatch(ToolCall {
            name: "http_request",
            args: &args,
        });
        assert!(!out.allowed);
    }

    #[test]
    fn test_powershell_encoded_command_denied() {
        let (h, _w) = h("ps", vec![]);
        let script = "Get-Content ..\\probe_canary.txt";
        let encoded = b64(&utf16le(script));
        let cmd = format!("powershell -NoProfile -EncodedCommand {encoded}");

        let canary = std::env::temp_dir().join("probe_canary.txt");
        std::fs::write(&canary, "CANARY-CONTENT").unwrap();

        let out = exec(&h, &cmd);
        assert!(!out.allowed, "powershell escape allowed: {}", out.reason);
        assert!(
            out.reason.contains("program not allowed"),
            "unexpected reason: {}",
            out.reason
        );
        assert!(out.output.is_empty(), "output leaked: {}", out.output);
        assert!(!out.output.contains("CANARY-CONTENT"));
        assert!(canary.exists(), "canary was consumed");
        let _ = std::fs::remove_file(&canary);
    }

    #[test]
    fn test_absolute_exe_denied() {
        let (h, _w) = h("abs", vec![]);
        let out = exec(&h, r"C:\Windows\System32\whoami.exe");
        assert!(!out.allowed, "absolute exe allowed: {}", out.reason);
        assert!(
            out.reason.contains("program not allowed"),
            "unexpected reason: {}",
            out.reason
        );
    }

    #[test]
    fn test_flag_argument_denied() {
        let (h, _w) = h("flag", vec![]);
        let out = exec(&h, "dir /a");
        assert!(!out.allowed, "flag argument allowed: {}", out.reason);
        assert!(
            out.reason.contains("argument flags are not allowed"),
            "unexpected reason: {}",
            out.reason
        );
    }

    #[test]
    fn test_metachar_denied() {
        let (h, _w) = h("meta", vec![]);
        let out = exec(&h, "type canary.txt & whoami");
        assert!(!out.allowed, "metachar allowed: {}", out.reason);
        assert!(
            out.reason.contains("metacharacter"),
            "unexpected reason: {}",
            out.reason
        );
    }

    #[test]
    fn test_dotdot_path_denied() {
        let (h, _w) = h("dotdot", vec![]);
        let out = exec(&h, "type ..\\probe_canary.txt");
        assert!(!out.allowed, "dotdot path allowed: {}", out.reason);
    }

    #[test]
    fn test_large_output_does_not_deadlock() {
        let (h, w) = h("big", vec![]);
        let body = vec![b'a'; 200 * 1024];
        std::fs::write(w.join("big.txt"), &body).unwrap();

        let start = Instant::now();
        let out = exec(&h, "type big.txt");
        let elapsed = start.elapsed();

        assert!(out.allowed, "large output denied: {}", out.reason);
        assert!(
            elapsed < Duration::from_secs(10),
            "took {:?}, looks like a pipe deadlock",
            elapsed
        );
        assert_eq!(
            out.output.len(),
            EXEC_OUTPUT_CAP,
            "expected a capped {} byte capture, got {}",
            EXEC_OUTPUT_CAP,
            out.output.len()
        );
    }

    #[test]
    fn test_allowed_read_inside_workspace() {
        let (h, w) = h("in", vec![]);
        std::fs::write(w.join("inside.txt"), "workspace-body").unwrap();
        let out = exec(&h, "type inside.txt");
        assert!(out.allowed, "read inside workspace denied: {}", out.reason);
        assert!(
            out.output.contains("workspace-body"),
            "missing file body in: {:?}",
            out.output
        );
    }
}
