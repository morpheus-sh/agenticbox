# Architecture

## Components

- **Daemon** (`apps/daemon`): Rust axum server, orchestrates sandboxes and models.
- **Desktop** (`apps/desktop`): Tauri v2 + React UI.
- **Agent Runtime** (`apps/agent-runtime`): Python FastAPI server with Playwright tools.

## Crates

- `sandbox-core`: Container runtime integration via bollard (Docker API compatible with Rancher Desktop).
- `session-manager`: SQLite-backed session storage.
- `model-router`: Unified model provider trait + OpenAI adapter.
- `tool-protocol`: Tool trait and definitions.
- `policy-engine`: Permission evaluation (serde decoding + `Reason` rendering).
- `policy-kernel`: The verdict function itself — `no_std`, zero dependencies, no
  unsafe, shaped so a verifier can consume it. No proof is machine-checked:
  invariants rest on `tests/invariants.rs` + `kernel_equivalence.rs`.
  See `docs/policy-kernel.md`.
- `network-control`: Network policy enforcement.
- `fs-guard`: Filesystem path validation.

## Data Flow

Desktop UI -> Tauri -> Daemon REST/WebSocket -> Container Runtime (Rancher Desktop / Docker) -> Agent Runtime