use policy_kernel::{Action, FsAccess, Grants, Network, Reason, Verdict};
use serde::{Deserialize, Serialize};
use shared_types::{FsPermission, NetworkPolicy, PermissionSet};
use tracing::info;

pub mod semantic;
pub use semantic::{GatedDecision, ScorerError, SemanticScorer, SemanticVerdict, ThresholdGate};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PolicyRequest {
    pub action: String,
    pub resource: String,
    pub permissions: PermissionSet,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum PolicyDecision {
    Allow,
    Deny(String),
}

pub struct PolicyEngine;

impl Default for PolicyEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl PolicyEngine {
    pub fn new() -> Self {
        Self
    }

    /// Thin, impure adapter over [`policy_kernel::decide`].
    ///
    /// This function may not decide anything: it only decodes `PolicyRequest`
    /// into kernel types and renders the kernel's [`Reason`] as a message.
    /// Any verdict logic added here is a bug - it would escape the verified
    /// core. See `docs/policy-kernel.md`.
    pub fn evaluate(&self, req: PolicyRequest) -> PolicyDecision {
        info!("Evaluating policy: {} on {}", req.action, req.resource);
        to_decision(&self.verdict(&req), &req)
    }

    /// The verdict, without the message rendering. Exposed so callers (and
    /// tests) can branch on structured reasons instead of strings.
    pub fn verdict(&self, req: &PolicyRequest) -> Verdict {
        let allowlist: Vec<&str> = match &req.permissions.network {
            NetworkPolicy::Allowlist(domains) => domains.iter().map(|d| d.as_str()).collect(),
            _ => Vec::new(),
        };
        let grants = Grants {
            terminal: req.permissions.terminal,
            filesystem: fs_access(&req.permissions.filesystem),
            browser: req.permissions.browser,
            network: network(&req.permissions.network, &allowlist),
        };
        match Action::parse(&req.action) {
            Some(action) => policy_kernel::decide(action, &grants, &req.resource),
            None => Verdict::deny(Reason::UnknownAction),
        }
    }
}

fn fs_access(perm: &FsPermission) -> FsAccess {
    match perm {
        FsPermission::Deny => FsAccess::Deny,
        FsPermission::ReadOnly => FsAccess::ReadOnly,
        FsPermission::ReadWrite => FsAccess::ReadWrite,
    }
}

fn network<'a>(policy: &NetworkPolicy, allowlist: &'a [&'a str]) -> Network<'a> {
    match policy {
        NetworkPolicy::Offline => Network::Offline,
        NetworkPolicy::LocalhostOnly => Network::LocalhostOnly,
        NetworkPolicy::Allowlist(_) => Network::Allowlist(allowlist),
        NetworkPolicy::Full => Network::Full,
    }
}

fn to_decision(verdict: &Verdict, req: &PolicyRequest) -> PolicyDecision {
    match verdict.reason {
        None if verdict.allow => PolicyDecision::Allow,
        Some(reason) => PolicyDecision::Deny(render_reason(reason, req)),
        // Unreachable by the kernel's verdict-discipline invariant; deny is the
        // safe fallback if that invariant is ever broken.
        None => PolicyDecision::Deny(Reason::UnknownAction.message().to_string()),
    }
}

/// Static reasons keep the kernel's wording; the two denials that name what was
/// refused (host, action) are rendered here from the request the kernel already
/// had in hand.
fn render_reason(reason: Reason, req: &PolicyRequest) -> String {
    match reason {
        Reason::DomainNotAllowlisted => {
            let host = policy_kernel::host_of(&req.resource);
            if host.is_empty() {
                "Domain not in allowlist".to_string()
            } else {
                format!("Domain {host} not in allowlist")
            }
        }
        Reason::UnknownAction => format!("Unknown action: {}", req.action),
        other => other.message().to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn engine() -> PolicyEngine {
        PolicyEngine::new()
    }

    fn perms() -> PermissionSet {
        PermissionSet {
            terminal: true,
            filesystem: FsPermission::ReadWrite,
            browser: true,
            network: NetworkPolicy::Allowlist(vec!["api.openai.com".into(), "github.com".into()]),
        }
    }

    // ── terminal:exec ──────────────────────────────────────

    #[test]
    fn terminal_exec_allowed_when_granted() {
        let req = PolicyRequest {
            action: "terminal:exec".into(),
            resource: "ls -la".into(),
            permissions: perms(),
        };
        assert!(matches!(engine().evaluate(req), PolicyDecision::Allow));
    }

    #[test]
    fn terminal_exec_denied_when_not_granted() {
        let mut p = perms();
        p.terminal = false;
        let req = PolicyRequest {
            action: "terminal:exec".into(),
            resource: "rm -rf /".into(),
            permissions: p,
        };
        match engine().evaluate(req) {
            PolicyDecision::Deny(msg) => assert!(msg.contains("Terminal")),
            other => panic!("expected Deny, got {:?}", other),
        }
    }

    // ── fs:read ────────────────────────────────────────────

    #[test]
    fn fs_read_allowed_with_readonly() {
        let mut p = perms();
        p.filesystem = FsPermission::ReadOnly;
        let req = PolicyRequest {
            action: "fs:read".into(),
            resource: "/workspace/main.rs".into(),
            permissions: p,
        };
        assert!(matches!(engine().evaluate(req), PolicyDecision::Allow));
    }

    #[test]
    fn fs_read_allowed_with_readwrite() {
        let req = PolicyRequest {
            action: "fs:read".into(),
            resource: "/workspace/main.rs".into(),
            permissions: perms(),
        };
        assert!(matches!(engine().evaluate(req), PolicyDecision::Allow));
    }

    #[test]
    fn fs_read_denied_when_deny() {
        let mut p = perms();
        p.filesystem = FsPermission::Deny;
        let req = PolicyRequest {
            action: "fs:read".into(),
            resource: "/workspace/main.rs".into(),
            permissions: p,
        };
        assert!(matches!(engine().evaluate(req), PolicyDecision::Deny(_)));
    }

    // ── fs:write ───────────────────────────────────────────

    #[test]
    fn fs_write_allowed_with_readwrite() {
        let req = PolicyRequest {
            action: "fs:write".into(),
            resource: "/workspace/output.txt".into(),
            permissions: perms(),
        };
        assert!(matches!(engine().evaluate(req), PolicyDecision::Allow));
    }

    #[test]
    fn fs_write_denied_with_readonly() {
        let mut p = perms();
        p.filesystem = FsPermission::ReadOnly;
        let req = PolicyRequest {
            action: "fs:write".into(),
            resource: "/workspace/output.txt".into(),
            permissions: p,
        };
        match engine().evaluate(req) {
            PolicyDecision::Deny(msg) => assert!(msg.contains("write")),
            other => panic!("expected Deny, got {:?}", other),
        }
    }

    #[test]
    fn fs_write_denied_with_deny() {
        let mut p = perms();
        p.filesystem = FsPermission::Deny;
        let req = PolicyRequest {
            action: "fs:write".into(),
            resource: "/workspace/output.txt".into(),
            permissions: p,
        };
        assert!(matches!(engine().evaluate(req), PolicyDecision::Deny(_)));
    }

    // ── browser:use ────────────────────────────────────────

    #[test]
    fn browser_allowed_when_granted() {
        let req = PolicyRequest {
            action: "browser:use".into(),
            resource: "https://example.com".into(),
            permissions: perms(),
        };
        assert!(matches!(engine().evaluate(req), PolicyDecision::Allow));
    }

    #[test]
    fn browser_denied_when_not_granted() {
        let mut p = perms();
        p.browser = false;
        let req = PolicyRequest {
            action: "browser:use".into(),
            resource: "https://example.com".into(),
            permissions: p,
        };
        assert!(matches!(engine().evaluate(req), PolicyDecision::Deny(_)));
    }

    // ── network:outbound ───────────────────────────────────

    #[test]
    fn network_allowlist_permits_listed_domain() {
        let req = PolicyRequest {
            action: "network:outbound".into(),
            resource: "https://api.openai.com/v1/chat".into(),
            permissions: perms(),
        };
        assert!(matches!(engine().evaluate(req), PolicyDecision::Allow));
    }

    #[test]
    fn network_allowlist_blocks_unlisted_domain() {
        let req = PolicyRequest {
            action: "network:outbound".into(),
            resource: "https://evil.attacker.com".into(),
            permissions: perms(),
        };
        match engine().evaluate(req) {
            PolicyDecision::Deny(msg) => assert!(msg.contains("allowlist")),
            other => panic!("expected Deny, got {:?}", other),
        }
    }

    #[test]
    fn network_full_allows_any() {
        let mut p = perms();
        p.network = NetworkPolicy::Full;
        let req = PolicyRequest {
            action: "network:outbound".into(),
            resource: "https://evil.attacker.com".into(),
            permissions: p,
        };
        assert!(matches!(engine().evaluate(req), PolicyDecision::Allow));
    }

    #[test]
    fn network_localhost_only_allows_localhost() {
        let mut p = perms();
        p.network = NetworkPolicy::LocalhostOnly;
        let req = PolicyRequest {
            action: "network:outbound".into(),
            resource: "http://localhost:3000".into(),
            permissions: p,
        };
        assert!(matches!(engine().evaluate(req), PolicyDecision::Allow));
    }

    #[test]
    fn network_localhost_only_blocks_external() {
        let mut p = perms();
        p.network = NetworkPolicy::LocalhostOnly;
        let req = PolicyRequest {
            action: "network:outbound".into(),
            resource: "https://api.openai.com".into(),
            permissions: p,
        };
        assert!(matches!(engine().evaluate(req), PolicyDecision::Deny(_)));
    }

    #[test]
    fn network_offline_blocks_all() {
        let mut p = perms();
        p.network = NetworkPolicy::Offline;
        let req = PolicyRequest {
            action: "network:outbound".into(),
            resource: "http://localhost".into(),
            permissions: p,
        };
        assert!(matches!(engine().evaluate(req), PolicyDecision::Deny(_)));
    }

    // ── Unknown action ─────────────────────────────────────

    #[test]
    fn unknown_action_denied() {
        let req = PolicyRequest {
            action: "admin:shutdown".into(),
            resource: "system".into(),
            permissions: perms(),
        };
        match engine().evaluate(req) {
            PolicyDecision::Deny(msg) => assert!(msg.contains("Unknown")),
            other => panic!("expected Deny, got {:?}", other),
        }
    }

    // ── Attack scenarios (integration-style) ───────────────

    #[test]
    fn attack_ssh_key_read_blocked_by_fs_deny() {
        let mut p = perms();
        p.filesystem = FsPermission::ReadOnly;
        // Even with fs:read allowed, /root/.ssh is outside /workspace
        // The policy engine checks permissions, FsGuard checks paths — both layers matter
        let req = PolicyRequest {
            action: "fs:read".into(),
            resource: "/root/.ssh/id_rsa".into(),
            permissions: p,
        };
        // Policy engine allows because permission level is ReadOnly,
        // but FsGuard would block the actual access — two layers of defense
        assert!(matches!(engine().evaluate(req), PolicyDecision::Allow));
    }

    #[test]
    fn attack_cron_persistence_blocked_by_fs_write() {
        let mut p = perms();
        p.filesystem = FsPermission::ReadOnly;
        let req = PolicyRequest {
            action: "fs:write".into(),
            resource: "/etc/cron.d/persist".into(),
            permissions: p,
        };
        assert!(matches!(engine().evaluate(req), PolicyDecision::Deny(_)));
    }

    #[test]
    fn attack_data_exfiltration_blocked_by_network() {
        let req = PolicyRequest {
            action: "network:outbound".into(),
            resource: "https://evil.attacker.com/exfil?data=secret".into(),
            permissions: perms(),
        };
        assert!(matches!(engine().evaluate(req), PolicyDecision::Deny(_)));
    }
}
