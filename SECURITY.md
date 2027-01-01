# Security Policy

AgenticBox is a governance layer for autonomous agents: scoped permissions,
bounded execution, and a tamper-evident audit trail. We treat reports about
the enforcement layer with priority.

## Reporting a vulnerability

- **Email:** security@agenticbox.co
- **GitHub:** open a private security advisory at
  <https://github.com/morpheus-sh/agenticbox/security/advisories/new>
- Please do not open a public issue for exploitable findings.

We aim to acknowledge within 72 hours and to agree on a disclosure timeline
within 7 days. We credit reporters in the advisory unless you prefer otherwise.

## Security model

Enforcement happens in Rust, before a syscall is issued. A policy rule is
evaluated first; only an ALLOWED decision reaches the operating system.

- **Filesystem (FsGuard):** every path is canonicalised and resolved against
  the policy's allowed roots; symlinks and `..` traversal are resolved before
  the check. Read-only and read-write roots are separate.
- **Network (NetworkGuard):** outbound destinations must match the policy
  allowlist; unlisted hosts are blocked before connect.
- **Policy (PolicyEngine):** rules are declared in TOML and can be dry-run
  with `--dry-run` to preview the decision without executing.
- **Audit log:** every decision is appended with a SHA-256 hash chain that
  includes the previous entry's digest. `agenticbox audit verify` re-walks the
  chain and reports the first broken link. Rotated files are verified in order.
  The chain is tamper-*evident* (any edit, truncation, or reordering of an
  earlier entry breaks verification), not tamper-*proof*: it does not prevent a
  privileged attacker from rewriting the whole log and recomputing the chain.
  Ship logs off-box if you need protection against that.
- **Sandbox (container mode):** agents run in a container with the policy's
  directories mounted. The container is a boundary for the agent process, not
  a hardened multi-tenant sandbox.

## What this does not protect against (yet)

- Kernel exploits or container-escape primitives in the container runtime.
- A privileged local attacker who can read or rewrite the audit log and its
  hash chain wholesale.
- Agents that are allowed to run arbitrary code inside an allowed root — the
  policy grants the root, not the code.
- Network enforcement at the DNS/transport layer beyond the allowlist check
  (e.g. an allowed host acting as an open proxy).
- Secrets that are explicitly placed inside an allowed root, or passed via
  environment variables to the agent.
- Denial of service from a runaway agent inside its own resource limits.

If your threat model needs one of these covered, tell us: it is a good bug or
a good feature request.

## Supported versions

Security fixes land on `main` and the latest tagged release. There are no
backports to older tags.
