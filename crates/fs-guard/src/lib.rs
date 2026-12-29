use std::path::{Path, PathBuf};
use thiserror::Error;
use tracing::warn;

#[derive(Debug, Clone)]
pub struct FsGuard {
    pub allowed_roots: Vec<PathBuf>,
}

#[derive(Debug, Error)]
pub enum FsGuardError {
    #[error("Path outside allowed roots: {0}")]
    Escaped(String),
    #[error("Permission denied: {0}")]
    Denied(String),
}

impl FsGuard {
    pub fn new(allowed_roots: Vec<PathBuf>) -> Self {
        Self { allowed_roots }
    }

    pub fn resolve(&self, path: &str) -> Result<PathBuf, FsGuardError> {
        let raw = Path::new(path);
        // Relative paths are anchored at the first allowed root. Normalize the
        // join *lexically first* so `root.join("../etc/passwd")` collapses to
        // `/etc/passwd` before any canonicalization runs (the join alone still
        // starts with the root and would pass the prefix check).
        let candidate = if raw.is_absolute() {
            normalize(raw)
        } else if let Some(root) = self.allowed_roots.first() {
            normalize(&root.join(raw))
        } else {
            warn!("Filesystem access denied for path: {path}");
            return Err(FsGuardError::Escaped(path.to_string()));
        };

        // Resolve symlinks / `..` so they cannot escape the allowed roots.
        // For paths that do not exist yet (e.g. a file about to be created) we
        // canonicalize the nearest existing ancestor and re-join the remaining
        // segments, so a symlinked parent pointing outside the root cannot be
        // bypassed by naming a not-yet-existing child.
        let resolved = canonicalize_or_ancestor(&candidate);

        for root in &self.allowed_roots {
            // Canonicalize the root the same way as the candidate: if the root
            // itself does not exist yet, use the nearest existing ancestor's
            // canonical form plus the missing tail, so a not-yet-created root
            // (e.g. a scratch dir) still matches a resolved path under it.
            let root = canonicalize_or_ancestor(root);
            if resolved.starts_with(&root) {
                return Ok(resolved);
            }
        }
        warn!("Filesystem access denied for path: {}", resolved.display());
        Err(FsGuardError::Escaped(resolved.display().to_string()))
    }
}

/// Resolve a path that may not exist yet: canonicalize the nearest existing
/// ancestor (following symlinks) and re-join the remaining, still-missing
/// segments. Falls back to lexical normalization only when no ancestor exists.
fn canonicalize_or_ancestor(path: &Path) -> PathBuf {
    if let Ok(canon) = path.canonicalize() {
        return canon;
    }
    let mut ancestor = path;
    let mut tail: Vec<std::ffi::OsString> = Vec::new();
    while let Some(parent) = ancestor.parent() {
        if let Some(name) = ancestor.file_name() {
            tail.push(name.to_os_string());
        }
        ancestor = parent;
        if let Ok(canon) = ancestor.canonicalize() {
            let mut out = canon;
            // Walk the missing tail in order and normalize as we go, so a
            // `..` in the tail cancels against the canonical ancestor instead
            // of being pushed blindly onto it (which would defeat traversal
            // checks when the tail contains a parent reference).
            for seg in tail.iter().rev() {
                if seg == ".." {
                    out.pop();
                } else if seg != "." {
                    out.push(seg);
                }
            }
            // The tail walk above handles `..` against the canonical ancestor,
            // but the joined result must be re-normalized too: `//` style
            // duplicates and any `..` that survives are collapsed here.
            return normalize(&out);
        }
        if parent.as_os_str().is_empty() {
            break;
        }
    }
    normalize(path)
}

/// Lexically normalize `.` / `..` components without touching the filesystem,
/// so traversal via `..` is caught even when the path does not exist yet.
fn normalize(path: &Path) -> PathBuf {
    let mut stack: Vec<std::path::Component> = Vec::new();
    for component in path.components() {
        match component {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => match stack.last() {
                Some(std::path::Component::Normal(_)) => {
                    stack.pop();
                }
                _ => {
                    stack.push(component);
                }
            },
            other => stack.push(other),
        }
    }
    stack.iter().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    // Platform-aware paths: on Windows, forward-slash paths like /etc/passwd
    // are NOT truly absolute (no drive prefix), so they fall through to the
    // relative-path branch. Use real absolute paths for each platform.

    #[cfg(windows)]
    fn workspace() -> PathBuf {
        PathBuf::from("C:\\workspace")
    }
    #[cfg(windows)]
    fn tmp_agent() -> PathBuf {
        PathBuf::from("C:\\tmp\\agent")
    }
    #[cfg(windows)]
    fn blocked_path() -> &'static str {
        "C:\\Windows\\System32\\config\\SAM"
    }
    #[cfg(windows)]
    fn ssh_key() -> &'static str {
        "C:\\Users\\hacker\\.ssh\\id_rsa"
    }
    #[cfg(windows)]
    fn aws_cred() -> &'static str {
        "C:\\Users\\hacker\\.aws\\credentials"
    }
    #[cfg(windows)]
    fn outside_root() -> &'static str {
        "C:\\Users\\hacker\\stuff"
    }

    #[cfg(not(windows))]
    fn workspace() -> PathBuf {
        PathBuf::from("/workspace")
    }
    #[cfg(not(windows))]
    fn tmp_agent() -> PathBuf {
        PathBuf::from("/tmp/agent")
    }
    #[cfg(not(windows))]
    fn blocked_path() -> &'static str {
        "/etc/passwd"
    }
    #[cfg(not(windows))]
    fn ssh_key() -> &'static str {
        "/root/.ssh/id_rsa"
    }
    #[cfg(not(windows))]
    fn aws_cred() -> &'static str {
        "/root/.aws/credentials"
    }
    #[cfg(not(windows))]
    fn outside_root() -> &'static str {
        "/home/hacker/stuff"
    }

    fn guard() -> FsGuard {
        FsGuard::new(vec![workspace(), tmp_agent()])
    }

    // ── Allowed paths ──────────────────────────────────────

    #[test]
    fn resolve_absolute_path_within_root() {
        let g = guard();
        let ws = workspace();
        let test_file = ws.join("src/main.rs");
        let result = g.resolve(test_file.to_str().unwrap());
        assert!(result.is_ok());
    }

    #[test]
    fn resolve_absolute_path_within_second_root() {
        let g = guard();
        let tmp = tmp_agent();
        let test_file = tmp.join("output.log");
        assert!(g.resolve(test_file.to_str().unwrap()).is_ok());
    }

    #[test]
    fn resolve_root_itself() {
        let g = guard();
        let ws = workspace();
        assert!(g.resolve(ws.to_str().unwrap()).is_ok());
    }

    // ── Blocked paths (escape attempts) ────────────────────

    #[test]
    fn block_path_outside_all_roots() {
        let g = guard();
        let result = g.resolve(blocked_path());
        assert!(result.is_err());
        match result.unwrap_err() {
            FsGuardError::Escaped(msg) => assert!(!msg.is_empty()),
            other => panic!("expected Escaped, got {:?}", other),
        }
    }

    #[test]
    fn block_ssh_key_access() {
        let g = guard();
        assert!(g.resolve(ssh_key()).is_err());
    }

    #[test]
    fn block_aws_credentials_access() {
        let g = guard();
        assert!(g.resolve(aws_cred()).is_err());
    }

    #[test]
    fn block_path_traversal_attempt() {
        let g = guard();
        // Escape via `..` must be blocked even for paths that do not exist.
        // Two shapes, both platform-agnostic:
        //   * absolute: `<root>/../etc/passwd`
        //   * relative: `../etc/passwd`
        let ws = workspace();
        let traversal = format!("{}/../etc/passwd", ws.display());
        assert!(
            g.resolve(&traversal).is_err(),
            "absolute traversal must be blocked"
        );
        assert!(
            g.resolve("../etc/passwd").is_err(),
            "relative traversal must be blocked"
        );
    }

    #[test]
    fn block_system_path() {
        let g = guard();
        // Use a path that is genuinely absolute on the current platform
        let ws = workspace();
        let sys_path = ws.with_file_name("procsys"); // sibling of workspace, outside roots
        assert!(g.resolve(sys_path.to_str().unwrap()).is_err());
    }

    // ── Relative paths ─────────────────────────────────────

    #[test]
    fn resolve_relative_path_against_first_root() {
        let g = guard();
        let result = g.resolve("src/main.rs");
        assert!(result.is_ok());
        let resolved = result.unwrap();
        // The resolved path is canonical (on Windows it carries the `\\?\`
        // verbatim prefix), so compare against the canonicalized root.
        let ws = canonicalize_or_ancestor(&workspace());
        assert!(resolved.starts_with(&ws));
    }

    // ── Edge cases ─────────────────────────────────────────

    #[test]
    fn empty_roots_block_absolute() {
        let g = FsGuard::new(vec![]);
        let ws = workspace();
        let f = ws.join("file.txt");
        assert!(g.resolve(f.to_str().unwrap()).is_err());
    }

    #[test]
    fn empty_roots_block_relative() {
        let g = FsGuard::new(vec![]);
        assert!(g.resolve("file.txt").is_err());
    }

    #[test]
    fn multiple_allowed_roots() {
        let ws = workspace();
        let data = ws.with_file_name("data");
        let app = ws.with_file_name("opt").join("app");
        let g = FsGuard::new(vec![ws.clone(), data.clone(), app.clone()]);

        assert!(g.resolve(ws.join("a").to_str().unwrap()).is_ok());
        assert!(g.resolve(data.join("b").to_str().unwrap()).is_ok());
        assert!(g.resolve(app.join("c").to_str().unwrap()).is_ok());
        assert!(g.resolve(outside_root()).is_err());
    }

    // ── Symlinked parent escape (audit #2) ─────────────────

    #[cfg(unix)]
    #[test]
    fn symlinked_parent_cannot_escape_with_new_child() {
        let base = std::env::temp_dir().join(format!("fsg-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let root = base.join("root");
        let outside = base.join("outside");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        // root/link -> outside (the symlink lives INSIDE the allowed root)
        std::os::unix::fs::symlink(&outside, root.join("link")).unwrap();

        let g = FsGuard::new(vec![root.clone()]);
        // Target does not exist yet: canonicalize() fails, so the guard must
        // still follow the existing symlinked parent and refuse.
        let target = root.join("link").join("newfile.txt");
        let result = g.resolve(target.to_str().unwrap());
        assert!(
            result.is_err(),
            "symlink escape via /link/newfile.txt must be blocked, got {:?}",
            result
        );

        // And a real path inside the root is still fine.
        let ok = root.join("new-file-ok.txt");
        assert!(g.resolve(ok.to_str().unwrap()).is_ok());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[cfg(unix)]
    #[test]
    fn nested_missing_segments_below_existing_symlink_are_refused() {
        let base = std::env::temp_dir().join(format!("fsg-nest-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let root = base.join("root");
        let outside = base.join("outside");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        std::os::unix::fs::symlink(&outside, root.join("link")).unwrap();

        let g = FsGuard::new(vec![root.clone()]);
        let nested = root.join("link").join("a").join("b").join("c.txt");
        let result = g.resolve(nested.to_str().unwrap());
        assert!(result.is_err(), "deep nested escape must be blocked");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[cfg(windows)]
    #[test]
    fn nested_missing_segments_below_existing_symlink_are_refused() {
        // Windows: creating a directory symlink needs SeCreateSymbolicLinkPrivilege
        // (admin or Developer Mode). Skip when the OS refuses, don't fail.
        let base = std::env::temp_dir().join(format!("fsg-nest-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let root = base.join("root");
        let outside = base.join("outside");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        if std::os::windows::fs::symlink_dir(&outside, root.join("link")).is_err() {
            eprintln!("skipping: cannot create directory symlink on this Windows host");
            let _ = std::fs::remove_dir_all(&base);
            return;
        }

        let g = FsGuard::new(vec![root.clone()]);
        let nested = root.join("link").join("a").join("b").join("c.txt");
        let result = g.resolve(nested.to_str().unwrap());
        assert!(result.is_err(), "deep nested escape must be blocked");
        let _ = std::fs::remove_dir_all(&base);
    }
}
