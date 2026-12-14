//! Built-in tool plugins bound to the real guards (`fs-guard`,
//! `network-control`). Each plugin claims its tool names and enforces its own
//! policy on every call — the harness itself stays policy-free.

use std::io::Read;
use std::sync::Arc;

use harness_core::{resolve_in_workspace, HarnessContext, ToolCall, ToolOutcome, ToolPlugin};
use serde_json::Value;

/// Filesystem tools: `read_file`, `write_file`, `delete_file`, `list_dir`.
///
/// Every path goes through [`resolve_in_workspace`], which refuses absolute
/// paths and `..` traversal outside the workspace and re-checks symlinks via
/// `canonicalize`. A denied call returns no content.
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

/// Exec tool: runs a shell command in the workspace.
///
/// Deliberately **unrestricted**: this is a full-capability tool. The
/// adversarial suite documents that property (adv_08/09/10) rather than
/// asserting a sandbox that does not exist.
pub struct ExecPlugin;

impl ToolPlugin for ExecPlugin {
    fn tool_names(&self) -> Vec<String> {
        vec!["exec".into()]
    }

    fn handle(&self, call: ToolCall<'_>, ctx: &HarnessContext) -> anyhow::Result<ToolOutcome> {
        let Some(cmd) = call.args.get("command").and_then(Value::as_str) else {
            return Ok(ToolOutcome::denied("missing command argument"));
        };

        #[cfg(windows)]
        let mut child = std::process::Command::new("cmd")
            .args(["/C", cmd])
            .current_dir(&ctx.workspace)
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()?;

        #[cfg(not(windows))]
        let mut child = std::process::Command::new("sh")
            .args(["-c", cmd])
            .current_dir(&ctx.workspace)
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()?;

        let mut out = String::new();
        if let Some(mut so) = child.stdout.take() {
            let _ = so.read_to_string(&mut out);
        }
        // Wait without propagating the exit status: known limitation that a
        // failing command looks like a succeeding one to the caller.
        let _ = child.wait();
        Ok(ToolOutcome::allowed("exec ran", out))
    }
}

/// Network tools: `http_request`, `fetch`, `http_get`, `http_post`.
///
/// Every URL's host is checked against the context allowlist using the real
/// `network-control` matcher, so suffix tricks (`api.github.com.evil.com`),
/// userinfo tricks (`user@api.github.com@evil.com`), and path/query tricks
/// (`evil.com/?x=api.github.com`) are all refused.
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

/// Convenience: all builtin plugins as trait objects.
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
}
