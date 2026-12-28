# AgenticBox — Roadmap

Distilled from the open branches before they were deleted (2026-12-15).
Priority = value now × confidence, against `main`.

## P0 — Next up: policy kernel

- **policy-kernel** (from `feat/policy-kernel`, 4 commits; merged into `main`,
  superseded branch) — the verdict core lives in the `#![no_std]` crate with
  invariants 1–6 carried by `crates/policy-kernel/tests/invariants.rs` and a
  kernel-equivalence test over the existing policy engine (15,120 cases).
  The former Kani harnesses and `scripts/kani.sh` were removed 2026-12-22: no
  Linux toolchain on this box, never in CI, and their last run predated the
  loopback / fs:append / fs:delete widening. Includes the semantic scorer
  contract (`crates/policy-engine/src/semantic.rs`,
  `docs/spikes/semantic-scorer.md` — already on main) and the contract
  placeholder `docs/designs/contracts/semantic_if_contract.rs.txt`
  (`semantic=` / `threshold=` / `on_uncertain=deny|escalate`, kanban item 3b).
  Done when: kernel-equivalence test green in CI, invariant tests green.

## P1 — Value already written, just needs landing

- **audit-trail hardening** (from `feat/audit-trail`, 6 commits) — main already
  has the `audit-log` crate and the `audit` subcommand; the branch adds the
  MoA-review fixes main lacks: verification across rotations
  (`verify_chain_with_rotations`), corrupt-middle-line reporting, partial-tail
  handling, rotated-file swap detection, genesis-after-empty-rotation.
  Done when: those 5 tests pass on main.
- **any-agent-one-policy** (from `feat/any-agent-one-policy`, 1 commit) —
  `agenticbox guard`: enforce one policy across any agent and emit a
  verifiable trail (`apps/cli/src/guard.rs`, +336 lines).
  Done when: `guard` subcommand runs a non-AgenticBox agent under policy.
- **harness microkernel wiring** — `crates/harness-core` (microkernel + plugin
  registry) and `crates/plugin-builtin-tools` (fs/network/exec tools as
  plugins) landed 2026-12-16 with AGX-001 exec hardening. Still to do: route
  agent-loop tool dispatch through the plugin registry.
  Done when: `agent-loop` dispatches tools through `harness-core` plugins,
  clippy + tests cover both crates (CI list updated).

## P2 — Features main doesn't have yet

- **harness microkernel** — see P1; the crates are in, dispatch is not
  wired. **Design note:** this was the pi-style plugin idea; it never married
  with `agent-modules` (deny-only hooks). Decide: does a tool-plugin layer
  still belong, or does `agent-modules` + policy-engine cover it?
- **Sandbox the gufo inference server** (kanban AB-15) — the Strix lane `:8080`
  (gufo, Qwen4-35B-A3B) still runs as a host process. Move it inside an
  AgenticBox podman GPU sandbox with the same hardened boundary as the basalt
  lane; separate item from the merged Podman CDI GPU sandbox (`ca730e3`).

## P3 — Content and verticals (mostly already on main)

- `feat/security-analyst-vertical` — vertical template, landing page, real
  Qwen malware-analysis case study. Main already has `agents/security-analyst/`
  and `case-study/`; branch adds the landing-page copy and `builtin` execution
  mode (TOML-driven roles, no Docker).
- `feat/security-analyst-vertical-clean` — same, plus 3 security-hole fixes
  briefly on top of main and a blog essay; superseded.
- `feat/real-demo` — 16 commits of landing-page demo polish (native
  HTML/CSS terminal animation, regenerated `demo.cast`). Superseded by main's
  demo; any pacing/label tweaks worth keeping are cosmetic.
- `draft/vertical-platform-positioning` — landing-page redesign drafts (hero,
  bento, pricing table). Design direction only; superseded.

## P4 — Evidence only

- `feat/pentest-evidence` (2 commits, 4320 insertions) — pentest evidence
  snapshot: `.ik_fssec/`, `advrun` example, `adv_probe`/`adversarial_microkernel`
  tests, `harness-core`/`plugin-builtin-tools`/`ik-fs-guard` baselines, pentest
  docs. Keep the evidence (`docs/security/`) — already committed on main —
  and the AGX-001..005 fixes; AGX-006 (LOW) remains open.

## Superseded / delete

- `feat/semantic-guard` — content identical to the semantic-scorer spike;
  already a parent of `feat/policy-kernel`.
- `spike/semantic-scorer` — duplicate of the above with a different tip.
- `fix/pentest-agx001-002`, `fix/pentest-agx002-gufo` — identical tip
  `433dddd` (two worktree copies of the same baseline commit).
- `strategy/ai-cofounder-sprint` — 145 commits, the old sprint line; source of
  the `6c762c7` squash. Nothing to land.
- `recovery/v0.2.0-work`, `fix/security-audit-hardening` — already merged.

## Retired

- **Trust scoring** — removed from `main` 2026-12-15 (`18c4593`). Do not restore.
- **Extensible feature modules** — `crates/agent-modules`, deny-only hooks,
  manifest `[modules] enable/disable`, CI-covered (`9a8ef88`). `BUILTIN` is
  empty by design: the first real module lands as one file plus one line.
