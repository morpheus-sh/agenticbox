# AgenticBox — AGENTS.md

> **Context for autonomous coding agents (Pi, OpenCode, Claude Code, Codex, etc.) working on this repository.**
>
> This is a **stable index** — it rarely changes. Read it once to learn where everything lives, then go read the actual source files for current truth.

---

## What Is This Project?

Read these, in order:

1. **[README.md](./README.md)** — public intro, quick start, feature table
2. **[Cargo.toml](./Cargo.toml)** — workspace structure (all crates + apps), shared dependencies

> **Note:** Internal strategy docs live in `company/` (gitignored). Read the files there when you need product direction, positioning, or decision frameworks. They are not tracked in git — do not commit them.

---

## What Should I Work On?

**Single source of truth:** [`kanban.md`](./kanban.md)

It has 🔴 NOW / 🟡 NEXT / 🔵 LATER with explicit **"Done when"** criteria. Check it before every change.

---

## How Does the Architecture Work?

**Fastest overview:** the ASCII architecture diagram in [`README.md`](./README.md) (search for `┌─────────────────────────────────────────────────────┐`).

**Deep dive:** browse the crate directories under [`crates/`](./crates/) and app directories under [`apps/`](./apps/). Each has its own `Cargo.toml` and `src/`.

**Key technical decisions** (stable, won't churn):

| Decision | Rationale |
|----------|-----------|
| CLI talks directly to container runtime via bollard | Supports Docker + Podman (auto-detected). No daemon needed for `run`. Daemon is only for persistent sessions (`deploy`) |
| Agent CLI runs inside container, host relays stdio | Agent is sandboxed. No pre-built images per agent. |
| Runtime agent install via `[image].setup` commands | Wrap ANY agent — just write a TOML profile, no Dockerfile |
| `exec_interactive` with PTY support (crossterm) | Interactive agents (pi, hermes) get a real terminal |
| MCP for tools | Standard protocol, agent-agnostic |
| Centralized `PolicyEngine` evaluates Allow/Deny | Clean extension point for all permission types |
| `FsGuard` canonicalizes paths | Prevents escape via symlinks/`../` |
| CLI is a standalone binary | Works without the daemon |

---

## How Do I Build / Test / Run?

**Dev workflow:** [`scripts/dev.sh`](./scripts/dev.sh) — full stack (daemon + agent-runtime + desktop).

**Quick commands:**

| What | Command |
|------|---------|
| Daemon only (fastest) | `cargo run --bin daemon` |
| CLI | `cargo build --release --bin agenticbox -p agenticbox-cli` |
| All Rust (fmt + clippy + build + test) | `cargo fmt --all -- --check && cargo clippy --all-targets -- -D warnings && cargo build && cargo test` |
| Desktop | `cd apps/desktop && pnpm tauri dev` |
| Agent runtime | `cd apps/agent-runtime && python -m agent_runtime.main` |

**CI workflow:** [`.github/workflows/ci.yml`](./.github/workflows/ci.yml) — runs fmt → clippy → build → test on every push/PR. Pages deploy not yet automated.

---

## What Should I Know About the Codebase?

### Phase status (what works vs what's a stub)

Read the feature table in [`README.md`](./README.md) — it has ✅/⚠️/❌ for every component. No need to duplicate that here.

### Coding conventions (stable)

| Language | Conventions |
|----------|-------------|
| **Rust** | Edition 2021, resolver "2", `anyhow`/`thiserror`, `tracing`, `sqlx` (sqlite), `serde`. No panics in library code. |
| **Python** (agent-runtime) | FastAPI async, Pydantic v2, type hints everywhere, `uv` for deps |
| **TypeScript** (desktop) | React 18 + Tailwind, strict mode, pnpm workspace |
| **Git** | Branch from `main`, PR back to `main`. Conventional commits (`feat:`, `fix:`, `docs:`, `refactor:`, `test:`, `ci:`). Linear history (rebase). |

### Comments — only when absolutely necessary

The code must speak for itself. Do not write a comment that restates what the
code already says, `///` narration, or doc lines that merely echo
the signature.

Write a comment only when it explains something the code cannot:
- a non-obvious invariant or ordering constraint,
- a security boundary (e.g. "must not follow symlinks"),
- a workaround for an external bug, or a `// SAFETY:` claim,

These exceptions are mandatory and stay: `///` doc comments on `#[derive(Parser)]`
/ `#[derive(Subcommand)]` clap items (they are rendered as `--help` text), and
licence/spdx headers if present. Nothing else.

When you change code, delete comments that no longer apply rather than
re-quoting the old logic. If a comment needs to be long to justify the block,
that is a signal to rename or extract, not to narrate.

### Testing

**Current state:** 196 Rust tests + 13 Python tests across all crates. All pass. Every new feature should include tests. Priority order:
1. Unit tests for `policy-engine`, `fs-guard`, `network-control` (pure logic, no external deps) — ✅ done (20 + 12 + 10)
2. Integration tests for `sandbox-core` (container lifecycle) — ✅ done
3. CLI tests with mock daemon — ✅ done (12 integration tests)
4. Python agent-runtime tests — ✅ done (13 tests, browser + HTTP policy)
5. Audit log tests — ✅ done (22 tests, chain integrity + rotation + JSON serialization)
6. Shared-types serde roundtrip tests — ✅ done (24 tests)
7. Session-manager integration tests — ✅ done

---

## Files Index (Read on Demand)

| File | What it contains | When to read it |
|------|-----------------|-----------------|
| [`README.md`](./README.md) | Project intro, feature table, quick start, architecture diagram | First time, and when checking what's shipped |
| [`kanban.md`](./kanban.md) | 🔴/🟡/🔵 priorities with "Done when" criteria | **Before every change** |
| [`Cargo.toml`](./Cargo.toml) | Workspace members, shared deps, build config | Before adding crates or changing deps |
| [`docs/designs/dx-user-journey.md`](docs/designs/dx-user-journey.md) | The three modes (ad-hoc, named, daemon), container lifecycle, transport decisions | When modifying `agenticbox run` |
| `agents/*/agent.toml` | Agent package manifests | When adding or modifying agent packages |
| [`company/`](./company/) | Internal strategy docs (gitignored, not in repo). Read these for product direction, positioning, and decision frameworks when working on strategic tasks. | When making strategic or positioning contributions |

---

## Known Pitfalls (Rarely Changes)

- **Tauri in CI**: Desktop crate needs GUI system libs (`webkit2gtk` etc.). Must be excluded from CI clippy/build. Use explicit `-p` flags, not `--workspace`.
- **GitHub Pages**: If the Pages site doesn't exist, `configure-pages` errors. Fix: add `enablement: true` in the action step + manual enable in repo Settings → Pages.
- **Docker dependency**: Sandbox requires Docker socket. CI needs Docker-in-Docker or mock.
- **No fake demos**: If a demo feature doesn't exist yet, label it "illustrative" or "Coming Soon". Never present animations/hardcoded output as real.
- **Cross-profile guard**: Hermes agent sessions have a cross-profile write guard. Don't modify another profile's data without explicit direction.
- **Always check `kanban.md`** before starting work — priorities shift frequently. Don't assume the feature you're about to build is still wanted.

---

## Rust Review Findings (MUST follow — from the 2026-12-28 review of `ca730e3`)

These are real defects found in review of the Podman GPU sandbox commit. Treat them
as rules, not suggestions. Local worker agents doing Rust on this repo must adhere.

### Hard rules

1. **No host binaries injected into the sandbox.** Do not bind-mount or shell out to
   host tools such as `nvidia-smi` (`find_wsl_nvidia_smi()` was deleted). Anything the
   container needs must come from the image or a read-only lib mount. If a sandboxed
   tool is missing, the answer is "image lacks it", not "mount the host's".
2. **Model loading fails closed.** `verify_model_manifest` must refuse a run when the
   checksum manifest is **missing** as well as when it is a **mismatch**. The only
   escape hatch is `AGENTICBOX_ALLOW_UNVERIFIED_MODEL=1`, and it may downgrade the
   missing-manifest case only — never a mismatch. Manifest format is `sha256sum`
   (`<digest>  <filename>`), stored next to the model as `<path>.sha256`.
   `AGENTICBOX_MODEL_SHA256` is exported into the sandbox env once verified.
3. **Resource caps come from config, not Docker defaults.** `--memory` / `--cpus`
   must be threaded through `RunOverrides` → `SandboxConfig` → container config
   (`memory` / `nano_cpus`). Never leave them `None` on the CLI path.
4. **Unsupported runtime+flag combinations bail loudly.** `--gpu` with the Docker
   backend must `anyhow::bail!`, not silently ignore the flag. Podman is the only
   `--gpu` path (CDI `device_requests`).
5. **Container lifecycle belongs to the runtime.** Use `run_podman_gpu_cli` for
   create/start/wait/remove; do not hand-roll one-off `podman` calls that can leak
   containers, and propagation of the container exit code is part of the contract.
6. **Hardening flags have one source of truth.** `podman_hardening_flags()` and
   `container_config()` must agree; a unit test must assert the HostConfig fields.
   Any new hardening flag goes in that single builder so both `run_real_sandbox`
   and `run_harness_sandbox` get it.

### Build & test rules (WSL `ubuntu-2404`)

- `cargo test --workspace` **cannot** build here (desktop crate needs `glib-sys`,
  `gtk`, `soup3`, `pango`, etc.). Always run explicit target tests, e.g.
  `cargo test -p agenticbox-cli --bin agenticbox` or `cargo test -p <crate>`.
- `agenticbox-cli` has **no library target** — never `cargo test -p agenticbox-cli --lib`.
- `cargo clippy` is not installed on this box — do not claim it passed.

### Git / file hygiene (Windows ↔ WSL)

- Edits made on the Windows side write **CRLF**; committed blobs are **LF**.
  Normalise touched files to LF before staging and **never `git add -A`** — stage
  explicit paths only.
- Plain `git diff | grep` can emit just the CRLF warning; use `git --no-pager diff`.
- Do not commit `company/` (gitignored strategy docs).

### Test-writing rules for local workers

- A unit test module for private functions uses `use super::*;` — add the
  `#[cfg(test)] mod` at the end of the file. Remember explicit imports the code
  uses (e.g. `use sha2::{Digest, Sha256};`) — the first delegated test module
  failed to compile without it.
- Tests that touch process env (`AGENTICBOX_ALLOW_UNVERIFIED_MODEL`) share state
  across the binary: serialise them with a `static Mutex<()>` guard and clear
  inherited vars before asserting the fail-closed path.
- When testing path coercion, assert on the **coerced** path (extension replaced
  with `.basalt`) and place any manifest beside that coerced path.
- `tempfile` is a dev-dependency (`tempfile = "3"`) for temp-dir test helpers.
