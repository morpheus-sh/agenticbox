# Changelog

All notable changes to AgenticBox are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added

- **Hardened sandbox runtime (Podman + CDI GPU)** — every `agenticbox run` sandbox is read-only with `--cap-drop=ALL`, `no-new-privileges`, user `65532:65532`, and a pids limit. New `--memory <MiB>` / `--cpus <n>` flags override the 1 GiB / 2 CPU defaults; `--gpu <cdi-name>` (e.g. `nvidia.com/gpu=all`) passes the GPU through the Podman CLI via CDI and requires Podman (the Docker API path refuses with a clear error). New `--image`, `--mount src:tgt[:ro]`. GPU runs are launched with `-d`, their container id is written to the audit log, and the container is removed on exit or mid-run failure. On WSL2 the driver dir and CUDA toolkit are bind-mounted read-only; no `nvidia-smi` host-file bind.
- **Model checksum gate** — `agenticbox run --model <path>` verifies the weights against `<path>.sha256` before the sandbox starts and fails closed on a mismatch or missing manifest (`AGENTICBOX_ALLOW_UNVERIFIED_MODEL=1` downgrades a missing manifest to a warning).

### Changed

- **Policy kernel guardrail widening** — `fs:append` and `fs:delete` now mirror `fs:write`; `LocalhostOnly` allows all of loopback (`127.x.y.z`, `::1`, bracketed or bare); `host_of` keeps bracketed IPv6 literals; `host_matches` supports `*.` entries for apex + subdomains. `network-control` applies the same rules, and `policy-engine` renders the refused host / action into deny messages.
- **Docs** — `docs/policy-kernel.md` split into the kernel spec plus a "Verification status" section; README, ARCHITECTURE and kanban AB-1 aligned.

### Removed

- **Kani harnesses** (`crates/policy-kernel/src/kani_proofs.rs`, `scripts/kani.sh`) — needed a Linux/WSL toolchain absent on the dev box, never wired into CI, and their last run predated the loopback / fs:append / fs:delete widening. Invariants 1–6 remain covered by `crates/policy-kernel/tests/invariants.rs` and the `kernel_equivalence.rs` differential matrix.

## [0.2.0] — 2026-07-13

### Added

- **Tamper-evident audit log** — JSONL append-only format with SHA-256 chain hashing. Each entry links to the previous entry's hash, so any modification is immediately detectable. `agenticbox audit` for querying, `--verify` for chain integrity, `--summary` for counts, `--json` for SIEM integration, `--rotate` for manual rotation. Automatic rotation by size (default 10 MB) or age (default 30 days), keeping N recent files (default 5). File locking for concurrent safety.
- **Agent Identity** — persistent agent identities with lifecycle management (active → monitored → suspended → revoked). `agenticbox identity create/list/status/revoke`. Encrypted credential storage with `agenticbox credentials set/list/rotate/revoke`. AES-256-GCM encryption at rest.
- **`agenticbox run --identity <name>`** — wire identities into agent sessions. Resolve identity, inject credentials as environment variables, attribute audit entries to the identity.
- **Web dashboard** — `agenticbox dashboard` launches a local axum HTTP server with REST API endpoints for viewing audit entries, stats, sessions, and chain verification.
- **Audit log rotation** — automatic by size (default 10 MB) or age (default 30 days), keeping N recent files (default 5). Manual via `agenticbox audit --rotate`.
- **`agenticbox audit --json`** — machine-parseable JSON output for SIEM integration.
- **Auto-fetch package registry** — `agenticbox run <name>` auto-fetches from GitHub registry if not installed locally.
- **Dry-run mode** — `agenticbox run <name> --dry-run` previews permissions without executing.
- **Vertical templates** — 3 shipped: security analyst, support agent, ops/SRE.
- **Security hardening** — subdomain spoofing protection in Python agent-runtime network policy (domain boundary matching), fs-guard path traversal fix, network-control prefix spoofing fix, daemon loopback bind.
- **Warning-free build** — all compiler warnings eliminated across the workspace.
- **Launch assets** — HN post, X thread, 30-second demo script, launch checklist with pre-launch verification and coordinated release sequence.
- **Blog posts** — "The Agent Workplace Manifesto" (category creation), "The Agent Governance Gap" (competitive positioning), "Your SRE Agent Tried to Read Production Secrets" (ops/SRE vertical demo).
- **Case study** — AI-powered malware analysis with Qwen 3.6 35B, demonstrating real FsGuard + NetworkGuard enforcement.
- **Design docs** — Agent Identity RFC, web dashboard design, package ecosystem design, vertical template strategy, pricing recommendation, enterprise readiness audit, competitive analysis, onboarding audit, landing page audit, launch assets.

### Changed
- **README rewrite** — restructured around the permission-log demo as the viral moment, new tagline ("The Agent Governance Platform"), comparison table, before/after table, four pillars restructured.
- **Landing pages synced** — both `public/index.html` (dev dark) and `public/start/index.html` (business light) updated to "Agent Governance Platform" category positioning. Pricing table removed in favor of OSS-first messaging.
- **Demo scenario** — refactored from SQL injection fix to neutral deployment task (no security expertise required to understand the demo).
- **AGENTS.md** — corrected stale "zero tests" claim (137+ Rust + 13 Python tests exist), fixed incorrect CI description.

### Security
- Filesystem guard canonicalizes all paths to prevent sandbox escapes
- Protected paths block access to SSH keys, AWS credentials, and other sensitive files
- Network allowlist enforced at the container level
- Subdomain spoofing protection in Python agent-runtime network policy (domain boundary matching)
- fs-guard path traversal fix, network-control prefix spoofing fix, daemon loopback bind
- AES-256-GCM encryption for credential storage at rest
- Tamper-evident audit log with SHA-256 chain hashing — any modification is immediately detectable

### Known Limitations
- Daemon does not create containers yet (only `run` is fully functional)
- Desktop console needs integration with the container runtime
- ACP permission interception not yet implemented
- Browser automation is planned for a future release
- Managed cloud (SSO, RBAC, VPC) is in development

---

[0.1.0]: https://github.com/morpheus-sh/agenticbox/releases/tag/v0.1.0
[0.2.0]: https://github.com/morpheus-sh/agenticbox/releases/tag/v0.2.0