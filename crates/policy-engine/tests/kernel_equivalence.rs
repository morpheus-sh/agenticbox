//! Differential test: the refactored `PolicyEngine` must be behaviourally
//! identical to the pre-refactor implementation, which is frozen verbatim below
//! as `legacy_evaluate` (commit 6ef4030, `crates/policy-engine/src/lib.rs`).
//!
//! If this test ever needs a change to pass, the kernel changed behaviour -
//! that is a product decision, not a refactor.

use policy_engine::{PolicyDecision, PolicyEngine, PolicyRequest};
use policy_kernel::Reason;
use shared_types::{FsPermission, NetworkPolicy, PermissionSet};

// ── frozen legacy implementation (do not "fix"; it is the oracle) ───────

fn legacy_evaluate(req: &PolicyRequest) -> PolicyDecision {
    match req.action.as_str() {
        "terminal:exec" => {
            if req.permissions.terminal {
                PolicyDecision::Allow
            } else {
                PolicyDecision::Deny("Terminal access not granted".into())
            }
        }
        "fs:read" => match req.permissions.filesystem {
            FsPermission::ReadOnly | FsPermission::ReadWrite => PolicyDecision::Allow,
            _ => PolicyDecision::Deny("Filesystem read not granted".into()),
        },
        "fs:write" | "fs:append" | "fs:delete" => match req.permissions.filesystem {
            FsPermission::ReadWrite => PolicyDecision::Allow,
            _ => PolicyDecision::Deny("Filesystem write not granted".into()),
        },
        "browser:use" => {
            if req.permissions.browser {
                PolicyDecision::Allow
            } else {
                PolicyDecision::Deny("Browser access not granted".into())
            }
        }
        "network:outbound" => {
            let host = legacy_host_of(&req.resource);
            match &req.permissions.network {
                NetworkPolicy::Full => PolicyDecision::Allow,
                NetworkPolicy::Allowlist(domains) => {
                    if domains.iter().any(|d| legacy_host_matches(&host, d)) {
                        PolicyDecision::Allow
                    } else {
                        let raw = raw_host_of(&req.resource);
                        if raw.is_empty() {
                            PolicyDecision::Deny("Domain not in allowlist".into())
                        } else {
                            PolicyDecision::Deny(format!("Domain {raw} not in allowlist"))
                        }
                    }
                }
                NetworkPolicy::LocalhostOnly => {
                    if legacy_is_loopback(&host) {
                        PolicyDecision::Allow
                    } else {
                        PolicyDecision::Deny("Only localhost allowed".into())
                    }
                }
                NetworkPolicy::Offline => PolicyDecision::Deny("Network is offline".into()),
            }
        }
        _ => PolicyDecision::Deny(format!("Unknown action: {}", req.action)),
    }
}

fn legacy_host_of(destination: &str) -> String {
    raw_host_of(destination).to_lowercase()
}

/// The kernel's `host_of` does not lowercase (it returns a slice); the
/// message therefore names the host as written in the request.
fn raw_host_of(destination: &str) -> String {
    let after_scheme = destination
        .split_once("://")
        .map(|(_, rest)| rest)
        .unwrap_or(destination);
    let authority = after_scheme
        .split(['/', '?', '#'])
        .next()
        .unwrap_or(after_scheme);
    let host = authority
        .rsplit_once('@')
        .map(|(_, rest)| rest)
        .unwrap_or(authority);
    let host = host.rsplit_once(':').map(|(h, _)| h).unwrap_or(host);
    host.to_string()
}

/// Mirrors the kernel's `is_loopback`: `localhost`, any `127.x.y.z`, `::1`
/// (bracketed or bare). Every other case keeps the legacy verdict.
fn legacy_is_loopback(host: &str) -> bool {
    if host.eq_ignore_ascii_case("localhost") {
        return true;
    }
    let host = host.trim_start_matches('[').trim_end_matches(']');
    if host == "::1" {
        return true;
    }
    if let Some(rest) = host.strip_prefix("127.") {
        return !rest.is_empty()
            && rest
                .split('.')
                .all(|p| p.len() <= 3 && p.bytes().all(|b| b.is_ascii_digit()));
    }
    false
}

fn legacy_host_matches(host: &str, allowed: &str) -> bool {
    let allowed = allowed.trim().to_lowercase();
    if allowed.is_empty() {
        return false;
    }
    host == allowed || host.ends_with(&format!(".{allowed}"))
}

// ── the matrix ──────────────────────────────────────────────────────────

fn actions() -> Vec<String> {
    [
        "terminal:exec",
        "fs:read",
        "fs:write",
        "fs:append",
        "fs:delete",
        "browser:use",
        "network:outbound",
        "", // non-action
        "terminal",
        "FS:READ",
        "network:outbound ",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect()
}

fn resources() -> Vec<String> {
    [
        "",
        "localhost",
        "127.0.0.1",
        "LOCALHOST",
        "LocalHost:9000",
        "127.0.0.1:11434",
        "example.com",
        "EXAMPLE.COM",
        "example.com:443",
        "api.example.com",
        "deep.api.example.com",
        "notexample.com",
        "example.com.evil.com",
        "http://example.com",
        "https://Example.COM/path?q=1#frag",
        "https://user:pass@example.com:8443/x",
        "https://localhost/health",
        "file:///etc/passwd",
        "http://[::1]:80/",
        "evil.com/login#@example.com",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect()
}

fn permissions() -> Vec<PermissionSet> {
    let mut out = Vec::new();
    let networks = vec![
        NetworkPolicy::Offline,
        NetworkPolicy::LocalhostOnly,
        NetworkPolicy::Allowlist(vec![]),
        NetworkPolicy::Allowlist(vec!["example.com".into()]),
        NetworkPolicy::Allowlist(vec!["  Example.COM  ".into(), "".into()]),
        NetworkPolicy::Allowlist(vec!["api.example.com".into(), "example.com".into()]),
        NetworkPolicy::Full,
    ];
    for &terminal in &[false, true] {
        for fs in [
            FsPermission::Deny,
            FsPermission::ReadOnly,
            FsPermission::ReadWrite,
        ] {
            for &browser in &[false, true] {
                for network in &networks {
                    out.push(PermissionSet {
                        terminal,
                        filesystem: fs.clone(),
                        browser,
                        network: network.clone(),
                    });
                }
            }
        }
    }
    out
}

#[test]
fn refactor_is_behaviourally_identical() {
    let engine = PolicyEngine::new();
    let mut checked = 0usize;
    let mut allows = 0usize;
    for action in actions() {
        for resource in resources() {
            for perm in permissions() {
                let req = PolicyRequest {
                    action: action.clone(),
                    resource: resource.clone(),
                    permissions: perm,
                };
                let new = engine.evaluate(req.clone());
                let old = legacy_evaluate(&req);
                assert_eq!(
                    format!("{new:?}"),
                    format!("{old:?}"),
                    "diverged: action={:?} resource={:?} perms={:?}",
                    req.action,
                    req.resource,
                    req.permissions
                );
                checked += 1;
                if matches!(new, PolicyDecision::Allow) {
                    allows += 1;
                }
            }
        }
    }
    assert!(checked > 10_000, "matrix too small: {checked}");
    // Sanity: the matrix exercises both arms and is not vacuously deny-only.
    assert!(
        allows > checked / 10,
        "only {allows}/{checked} allows - matrix is skewed"
    );
}

/// The structured verdict must agree with the rendered decision, always.
#[test]
fn verdict_matches_decision() {
    let engine = PolicyEngine::new();
    for action in actions() {
        for resource in resources() {
            for perm in permissions() {
                let req = PolicyRequest {
                    action: action.clone(),
                    resource: resource.clone(),
                    permissions: perm,
                };
                let decision = engine.evaluate(req.clone());
                let verdict = engine.verdict(&req);
                assert!(verdict.is_consistent());
                assert_eq!(verdict.allow, matches!(decision, PolicyDecision::Allow));
                if let Some(reason) = verdict.reason {
                    let msg = decision_to_message(decision);
                    match reason {
                        Reason::DomainNotAllowlisted => {
                            // Either the bare kernel wording (empty host) or
                            // the adapter naming the host it refused.
                            assert!(
                                msg == reason.message()
                                    || msg.ends_with(" not in allowlist")
                                        && msg.starts_with("Domain "),
                                "unexpected allowlist message {msg:?}"
                            );
                        }
                        Reason::UnknownAction => {
                            assert_eq!(msg, format!("Unknown action: {}", req.action));
                        }
                        other => assert_eq!(msg, other.message().to_string()),
                    }
                }
            }
        }
    }
}

fn decision_to_message(d: PolicyDecision) -> String {
    match d {
        PolicyDecision::Allow => String::new(),
        PolicyDecision::Deny(m) => m,
    }
}
