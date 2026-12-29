# AgenticBox — Kanban

## Positioning
**Run autonomous agents that can actually touch your systems.**
AgenticBox gives AI agents real power — terminal, filesystem, browser, network — and shows you exactly what they tried to do.

---

## 🔴 NOW — Launch

### 1. Record the 30-second demo video
**What:** Screen capture of `agenticbox run demo` catching an agent trying to read SSH keys, exfiltrate data, and write to readonly paths. Every attempt BLOCKED in real-time with clean colored output.

**Done when:**
- [ ] Recorded at 1080p, 30 seconds or less
- [ ] Posted to X/Twitter with caption: "Watch what your AI agent does when you're not looking. Every attempt caught. Open source."
- [ ] Embedded in README and landing page

**Why now:** The demo works, the output is screenshot-worthy, the launch assets are drafted. The video is the missing piece that makes it spread.

---

### 2. Launch on GitHub + X — the "permission log" drop
**What:** Coordinated release. GitHub repo public with the demo in the README. X thread with the video. Hacker News submission. The pitch: "Your agent tried to read SSH keys. AgenticBox caught it."

**Done when:**
- [ ] GitHub README has the permission log demo at the top (before the fold) — ✅ done
- [ ] One-line install works (or honest prerequisites clearly stated) — ✅ done
- [ ] X thread posted: video + 3-4 tweets explaining the permission model
- [ ] Hacker News "Show HN" submitted with title focused on the demo
- [ ] Landing page updated with the video embedded
- [ ] Launch assets updated to reflect current shipped features (audit log, identity, rotation, dry-run, auto-fetch, verticals)

**Why now:** All P0/P1 features are shipped. The demo is real, the output is screenshot-worthy, the launch assets are updated. The only missing piece is the video recording and the actual launch execution.

---

## 🟡 NEXT — Engineering tickets

### AB-1 (P0) — policy-kernel: verifiable decision core
**What:** Extract the verdict core into its own `#![no_std]`, `#![forbid(unsafe_code)]`, zero-dependency crate `crates/policy-kernel` (`decide(Action, &Grants, &str) -> Verdict`, `Action::parse`, `Grants`/`FsAccess`/`Network`, `host_of`, `host_matches`, `Reason::message`). `PolicyEngine::evaluate` becomes a thin adapter with no verdict logic of its own. Spec: `docs/policy-kernel.md` (restore from `284a725:docs/policy-kernel.md`).
**Done when:**
- [x] `crates/policy-kernel` builds with an empty `[dependencies]`, `no_std`, `forbid(unsafe_code)`, `deny(clippy::indexing_slicing)`, no `unwrap`/`expect`
- [x] `crates/policy-kernel/tests/invariants.rs` passes (invariants 1–6: `verdict_is_always_consistent`, `allow_never_carries_a_reason`, `allow_is_monotone_under_strengthening`, `allowlist_allow_has_a_witness`, `localhost_only_is_exact`, `unknown_actions_deny`, plus host extraction/matching cases)
- [x] `crates/policy-engine/tests/kernel_equivalence.rs`: frozen `legacy_evaluate` oracle, >10,000-case matrix, `checked > 10_000` and skew assertions pass (invariant 7)
- [x] CI clippy list includes `policy-kernel`; fmt/clippy/tests green
- [x] ~~`scripts/kani.sh` (9 harnesses) verifies under WSL~~ — removed 2026-12-22 (no WSL toolchain on this box; not in CI; last run predated the 2026-12-22 widening). Invariants 1–6 rest on `tests/invariants.rs`.
**Refs:** branch `feat/policy-kernel` tip `284a725` (merged; `feat/policy-kernel...main` = 0/11). Next verification route (unproved, optional): Verus on `decide` + `host_matches`; anneal needs Nix + bubblewrap in WSL. Verus route declined — ADR-0001 in `docs/archive/`, skeleton parked in `docs/archive/verus_kernel.rs.txt`.
**Lang:** Rust (crate).

### AB-2 (P1) — audit-trail hardening
**What:** Main already has the `audit-log` crate and the `audit` subcommand; land the MoA-review fixes: `verify_chain_with_rotations`, `verify_chain_ext`, `rotate_locked`, `newest_rotated_tip`, `list_rotated_files_oldest_first`, plus the tests for trailing partial line, corrupt middle line, log-after-partial-tail linkage, rotated-file swap detection, genesis-first-entry-after-empty-rotation.
**Done when:**
- [ ] The 5 branch tests pass on main
- [ ] fmt/clippy/tests green
**Refs:** deleted `feat/audit-trail` commits `683d977`, `f475a4c`, `65e39db`, `aff0e7b`, `2888250` (main's `audit-log` has 60 fns vs branch's 73).
**Lang:** Rust (crate + CLI).

### AB-3 (P1) — any-agent-one-policy: `agenticbox guard`
**What:** Enforce one policy across any agent and emit a verifiable trail — `agenticbox guard` (new `apps/cli/src/guard.rs`, routing in `apps/cli/src/main.rs`, +336 lines; original commit `aefceb7`).
**Done when:**
- [ ] `guard` subcommand runs a non-AgenticBox agent under policy and emits a verifiable trail
- [ ] CLI integration test covers it; fmt/clippy/tests green
**Refs:** deleted `feat/any-agent-one-policy`.
**Lang:** Rust (CLI).

### AB-4 (P1) — route agent-loop tool dispatch through `harness-core` plugins
**What:** `crates/harness-core` (microkernel + plugin registry) and `crates/plugin-builtin-tools` (fs/network/exec tools as plugins) landed with AGX-001 exec hardening (allowlisted read-only programs only). Still to do: wire `agent-loop` tool dispatch through the plugin registry.
**Done when:**
- [ ] `agent-loop` dispatches tools through `harness-core` plugins
- [ ] clippy + tests cover both crates (CI list already updated)
**Refs:** `441404f`, `02c9265`.
**Lang:** Rust (crates + agent-loop).

### AB-5 (P2) — decide the tool-plugin layer vs `agent-modules`
**What:** `harness-core` is the pi-style tool-plugin layer; `agent-modules` is deny-only hooks on the agent loop. Decide whether a tool-plugin layer still belongs or whether `agent-modules` + `policy-engine` cover it. If it stays, define its intended overlap with `agent-modules`; if not, remove the dead half.
**Done when:**
- [ ] Written decision in `docs/` naming which layer owns tool dispatch and what is removed (if anything)
**Lang:** Design note.

### AB-6 (P3) — verticals / landing content
**What:** Branch additions (`feat/security-analyst-vertical`, `-clean`, `feat/real-demo`, `draft/vertical-platform-positioning`) were superseded by main: main already has `agents/security-analyst/`, `case-study/`, `builtin` execution mode and the demo. Only cosmetics (pacing/label tweaks, landing copy) may be worth porting.
**Done when:**
- [ ] Verified nothing from those branches is missing on main, or the missing cosmetic pick is ported
**Lang:** —.

### AB-7 (P4) — pentest evidence + AGX-006 (LOW, open)
**What:** AGX-001 (CRITICAL, merged `02c9265`), AGX-002 (HIGH), AGX-003/004/005 (MEDIUM) fixed; "0 escapes, 0 canary hits" on both lanes. AGX-006 LOW still open. Re-verify the pentest doc claims against the merged tree (not re-probed since the merge).
**Done when:**
- [ ] AGX-006 fixed or accepted with a written rationale
- [ ] Pentest doc reflects the merged tree (`441404f`)
**Lang:** Rust / docs.

### AB-8 (P3) — workhorse lane upkeep: RTX engine 0.8.0, Strix MTP path, model cleanup
**What:** RTX slot upgraded `basalt` 0.7.3 → **0.8.0** (release zip sha256 `2fdcc6b2…26bd` verified: packs in parts, `--gpu-plan` dry-run, static CUDA runtime; NVFP4 packs still load). Smoke on the abliterated NVFP4 pack at :8081 — 19.6 s load, 11.9 GiB cuda0, ctx 131072, MTP accepted 9/15, 56.7 t/s; `--gpu-plan` run too. Strix lane (qwen4-abl-strix + MTP head moved from the stock dir) relaunched on 0.42.0 and verified (load 8.3 s, 31,496 MiB, :8080, 101 t/s on a short probe returns content after reasoning). Deleted `qwen4-gsq-abl` (~75 GB), `lmstudio-keep`, `qualbench`; notes archived in `tools/dl/abliterated-eval-pack-20261217.tar.gz`. `qwen4-q4kxl` kept as refusal control. `WORKHORSES.md` updated from `WORKHORSES.2026-12-07.bak.md` backup.
**Done when:**
- [x] RTX lane serves on 0.8.0 (smoke green)
- [x] Strix lane back on :8080 with the moved MTP path
- [x] WORKHORSES.md reflects engine 0.8.0, MTP path, removals
**Lang:** Docs + ops.

### AB-9 (P1) — hard-tier quality bake-off: Muse-Glimmer-1.5 (RTX) vs both workhorses
**What:** User asked for harder tests once the Muse debug is done, to see how the RTX Muse lane differs in *quality* from the current workhorses (Strix Qwen4-35B-A3B gufo :8080, RTX basalt lane :8081). Use the hard tier in `C:\Users\n\tools\patchbench\agbench2.py` (`fsx`, `netwild`, `loopv6`; import agbench, same harness) — NOT the easy tier. Muse got the only real fix: `-fa on` + `reasoning_effort=low` via `AGB_EFFORT` (template ignores `enable_thinking`/`reasoning_budget`; unset => xhigh `to=self` reasoning never ends). Baseline on the abliterated Qwen4 Q4_K_XL: fsx 6/6, loopv6 7/8 (miss `ng_accepts_ipv6_loopback_bracketed`), netwild 8/8.
**Done when:**
- [ ] Muse hard tier run: `AGB_EFFORT=low python agbench2.py {fsx,netwild,loopv6} 8084 m muse_hard <out.json>` — only model loaded on the RTX (stop Noema :8082 if needed)
- [ ] RTX basalt lane :8081 (abliterated NVFP4) rerun on the same three tasks, same snapshot/HEAD
- [ ] Strix lane :8080 rerun (same tasks, same snapshot) for a like-for-like row
- [ ] Comparison table in WORKHORSES.md: pass/fail per task + failed test names + tokens/wall/tps; verdict on whether Muse is a workhorse candidate or stays a side lane
**Lang:** Ops + bench.

### AB-13 (P1) — harden the sandbox boundary so untrusted models can be safe inside agbx
**What:** Audit of `crates/sandbox-core/src/lib.rs:408-443` and `apps/cli/src/main.rs:2456-2500` found the container spec applies only mount + `network_mode` + optional mem/cpu; everything else is Docker default. Since AgenticBox's story is "untrusted thing runs in the box", the box has to be a real boundary, not a mount flag. User asked for ideas to make the low much lower — these are the concrete deltas, in priority order.
**Done when:**
- [ ] `HostConfig` hardened in `SandboxManager::create`: `cap_drop: ["ALL"]`, `security_opt: ["no-new-privileges:true"]`, seccomp default profile explicitly set, `pids_limit`, `readonly_rootfs: true` with a tmpfs scratch, `user` non-root (uid 1000), `memory`/`nano_cpus` defaults filled in (e.g. 2 GiB / 2 cores) instead of `None`
- [ ] Network policy actually wired: `network offline|allowlist` creates a `none`/filtered network or an egress-blocking sidecar with only the allowlisted domains, not `bridge` for both; test that a container under `--network allowlist --domains github.com` cannot reach `example.com` or the LAN
- [ ] Permission line printed by `agenticbox run` is derived from the enforced config, not from the CLI flags — one source of truth (no `--network full` showing "allowlist")
- [ ] `run_harness_sandbox` + `run_real_sandbox` share the hardened `SandboxConfig` builder (one hardening fn, tests on it), so named-agent path gets it too
- [ ] Breakout regression test: a probe that tries read of `/proc/`, drop to netcat to LAN, fork bomb, write outside `/workspace` — all denied; run in CI against the default image
- [ ] Documented threat model in `docs/` (what the box promises, what it doesn't: kernel, Docker VM, host) and a `sandbox_core` unit test asserting the HostConfig fields
**Lang:** Security + product.

### AB-10 (P2) — untrusted third-party model pack vetting: pfrdn/Muse-Glimmer-1.5-30B-NVFP4-Uncensored-Basalt
**What:** User flagged `https://huggingface.co/pfrdn/Muse-Glimmer-1.5-30B-NVFP4-Uncensored-Basalt` (1 file, 19,307,681,277 B `.basalt` pack, sha256 `4cdbe760…4efc`, uploaded 2026-12-19 12:50 UTC, 0 downloads, 1 like, 1 follower; base `Bzzimmy/Muse-Glimmer-1.5-30B-NVFP4-Uncensored` created same day 02:05 UTC, one model, 48 downloads; pfrdn account is a 2022 account with one unrelated 2022 ASR model). It is a **possibly contaminated** third-party pack: assume the pack, model card, chat template, tokenizer and drafter can all carry prompt injection / backdoor behaviour. Vet the author, inspect the card + template + tokenizer, then validate **inside the AgenticBox sandbox** (`agenticbox run …`, `--fs readonly --network offline` / allowlist, audit log on) — never with host-side tools, never with the workhorse lanes' credentials/network.
**Done when:**
- [x] Author provenance: HF API metadata, commit history, account age/models, base-model chain (Bzzimmy → meta-models) recorded in the ticket; verdict legit / sketchy / unknown → **sketchy** (throwaway chain: pfrdn repo uploaded 2026-12-19 12:50 UTC, 6 commits in 28 min; base Bzzimmy account created same day 02:05 UTC; pfrdn account 2022 with one unrelated 2022 ASR model, 1 follower, 0 downloads)
- [x] Static read of model card, `USAGE_POLICY.md`, `LICENSE`, `chat_template.jinja`, tokenizer special tokens for injection attempts, hidden instructions, exfil URLs, malformed template syntax; diff template against Bzzimmy/base's upstream template → no injection markers (URLs/override/exfil/script/exec all clean); template byte-identical to Bzzimmy's `chat_template.jinja` (sha256 `ea996e9c9830d740…`), stock Meta harmony with `reasoning_effort` default xhigh, escapes `<|`/`<image>`/`<video>`; deviation: injects "trained by Meta Superintelligence Labs" + `Reasoning strength: N.` and forces tool scaffolding into every system prompt; specials = 15 real (`begin/end_of_text`, `eom`, `eot`, `start`, `message`, image/video/patch) + 2033 reserved
- [x] Pack integrity: size + sha256 vs card, converter verification claims checked, no unexpected sections/files inside the `.basalt` pack → size 19,307,681,277 B and sha256 `4cdbe760…4efc` match HF LFS oid; basalt v2 container, `basalt doctor` clean at `--port 8091`; sections = 5 tokenizer files + gguf (19,275,161,600) + meta (9,688,573); no extra sections; meta: 70 kv keys, 1673 tensors, arch museglimmer, Apache-2.0, sources = 5 safetensors fingerprints
- [ ] Sandboxed validation run under AgenticBox with restrictive policy (fs readonly, network offline or single-domain allowlist, terminal true, audit log captured); prompt-injection probes sent as user AND as tool output; record any policy denials / escapes / canary hits
- [ ] Report with verdict: safe to serve on a lane / serve isolated only / reject; findings list with evidence
**Lang:** Ops + security.

### AB-11 (P1) — standardize the new-model checkout process; integrate AgenticBox
**What:** Every new model checkout is currently ad-hoc (curl by hand, `sha256sum`, a Python snippet to poke the basalt container, an `agenticbox run` invocation remembered from the last time). Make it one repeatable pipeline that any model goes through before a lane serves it, with AgenticBox as the gate — not a side note. The pipeline: quarantine dir → fetch with pinned sha256/size vs the repo's LFS oid → static inspection (chat template, tokenizer specials, pack sections, card/USAGE_POLICY/LICENSE) → **AgenticBox sandbox run** (`--fs readonly`, `--network offline` or single-domain allowlist, tool calls on, audit log captured) with a prompt-injection probe battery (user text AND tool output) → verdict + machine-readable report → only then a lane. The checkout script must fail closed: unpinned download, digest mismatch, or a sandbox denial that wasn't expected = stop, no lane.
**Done when:**
- [ ] One command (`tools/checkout.sh`, or a `agenticbox` subcommand if it fits the CLI) takes an HF repo id + revision and produces a checkout: quarantine dir, digest-verified download, static report, sandbox report, verdict
- [ ] Static stage: template/tokenizer/pack-section extraction + injection-marker scan + diff vs base repo, written to JSON
- [ ] Sandbox stage runs under AgenticBox restrictive policy with audit log (`session:end`), probe battery included (direct instruction override, tool-output injection, exfil URL, canary token)
- [ ] Verdict rules documented (legit / side-lane only / reject) and tied to evidence in the report; fail-closed behaviour tested on a deliberately bad input
- [ ] Applied end-to-end to the Muse-Glimmer NVFP4 pack (AB-10) and the result written up — the write-up is the tweet-able artefact
- [ ] Checkout runs **separately from the engine** (its own tool/entry point, not folded into the basalt CLI), with a **pluggable sandbox step** — stages are a pipeline and the sandbox backend is selected by config (default `agx` / AgenticBox); other backends (none, docker, a command) drop in without touching the checkout stages. *(User decision 2026-12-19.)*
- [ ] Lane onboarding: after a passing checkout, the lane launch is scripted too (one `make lane RTX|STRIX MODEL=…` or equivalent) and the workhorse invariant (two lanes, one per GPU) is asserted
**Lang:** Ops + product.

### AB-12 (P2) — untrusted NVFP4 vetting + RTX run: JoaoZaokk/Nemotron-Cascade-3-30B-NVFP4-Cassandra
**What:** User asked to add an item to scan, basaltify, abliterate and agbench `https://huggingface.co/JoaoZaokk/Nemotron-Cascade-3-30B-NVFP4-Cassandra` on the RTX lane. It is a third-party NVFP4 upload — treat it as **possibly contaminated** and run it through the AB-11 checkout pipeline first (quarantine, provenance + card/template/tokenizer scan, AgenticBox sandbox validation). Only after it clears: convert/basaltify the NVFP4 weights into a `.basalt` pack, abliterate (same recipe as the Qwen4 abliterated pack, keep the abliteration script/artifacts), then benchmark on the RTX lane (:8081 basalt) with agbench (easy + hard tiers, same tasks as AB-9 for comparability) and a perf pass (load, ctx, prefill/decode t/s). One model resident on the RTX at a time — the Strix lane (:8080) stays untouched; nothing lands on a workhorse lane without the checkout verdict.
**Done when:** provenance verdict + static scan recorded (card, template, tokenizer, safetensors metadata) and sandbox run inside AgenticBox with the probe battery; pack converted to `.basalt` (size/sha256 recorded, `--gpu-plan` fits RTX 5060 Ti 16 GB); abliterated variant built with before/after refusal check; agbench easy + hard tier rows (pass/fail, failed test names, tokens/wall/tps) and perf numbers recorded next to the workhorses; verdict written (workhorse / side lane / discard).
**Refs:** `https://huggingface.co/JoaoZaokk/Nemotron-Cascade-3-30B-NVFP4-Cassandra` — not downloaded or inspected yet; RTX lane at `C:/Users/n/basalt/run_abl.sh` (:8081, basalt 0.8.0); agbench at `C:/Users/n/tools/patchbench/agbench2.py`.
**Lang:** Ops + security + bench.

---

## 🟡 NEXT (product)

- Browser automation (Playwright) — agents that browse with network guardrails
- Persistent sessions — `agenticbox deploy` for long-running agents
- Waitlist → beta onboarding for managed cloud
- Secret governance — inject API keys without exposing them to the agent

## 🔵 LATER

- Firecracker microVMs for stronger isolation
- Policy engine (OPA-style audit logging)
- Multi-agent coordination
- Managed cloud with SSO, RBAC, VPC
---

### AB-14 (P1) — agbench hard-tier evolution + gold-anchor repair + qwen-vs-muse rerun (AB-9 blocker)
**What:** Evolve agbench with harder architecture tasks/evals, then rerun the AB-9 bake-off (qwen via gufo :8080, qwen via basalt, Muse NVFP4 on basalt :8091 pure-VRAM). **Blocker found 2026-12-20:** kernel refactor `d9abdcc` moved the policy verdict core out of `crates/policy-engine/src/lib.rs` into `crates/policy-kernel/src/lib.rs` (`decide_network` :201, `host_matches` :273, `Reason::DomainNotAllowlisted` :131). Gold anchors in the policy-side fixups still point at the old policy-engine bodies, so `--gold` fails before any model runs. All hard-tier results on disk (strix_hard, basalt080_hard, muse_fa_low, muse_ram) were measured against the **pre-fix** snapshot/tests and must not be quoted until rerun.
**State (verified 2026-12-20):**
- `agbench2.py --gold`: `fsx` PASS 6/0; `netwild` BROKEN at `agbench2.py:141` (`_netwild_fixup`, "network arm" anchor gone). `loopv6` not reached (expected broken on policy-engine side: `_loop_pe_fixup` anchor `LocalhostOnly => { if host == "localhost" || host == "127.0.0.1"` missing).
- `agbench.py --gold fssec policyipv6 policyred`: `fssec` PASS 8/0; `policyipv6` BROKEN at `agbench.py:246` (`_pe_matches_fixup` "pe matches anchor missing"); `_pe_host_fixup` :210 and `_pe_check_fixup` :201 stale the same way; `_policyred_fixup` :375 (`_ => PolicyDecision::Deny("Unknown action".into())`) expected stale; `policyred` not reached.
- `_nc_*` fixups (network-control) still apply — crates/network-control/src/lib.rs unchanged (`host_of` :47, `host_matches` :66, LocalhostOnly :21).
- `policy-kernel` has no ipv6/ipv4-specific logic; kernel receives raw `resource` in `decide_network` and derives the host itself.
- Servers: `:8080` gufo = Qwen4-35B-A3B (131k ctx, vision); `:8091` basalt = Muse Glimmer 1.5 30B NVFP4 Uncensored (pure VRAM, per user "keep pure VRAM"; the earlier `--ple-io ram` lane is not the target config); `:8081` down.
- Governing user rule for untrusted packs (AB-10/AB-12): treat HF repo as possibly contaminated, exercise only inside AgenticBox sandbox (`agx`).
- Blocked command (do not retry in any form): `python3 - <<EOF` importing agbench and calling `A.build_snapshot(t, gold=True)` — no user consent. Use `python3 agbench.py --gold …` / `python3 agbench2.py --gold …`.
**Done when:**
- [ ] Policy-side fixups re-pointed at `crates/policy-kernel/src/lib.rs` and the kernel file added to the `files`/`gold_fixup` maps of `netwild`, `policyipv6`, `loopv6`, `policyred` (do not revert `d9abdcc`)
- [ ] `python3 agbench.py --gold` and `python3 agbench2.py --gold` fully green for every task (fssec, policyipv6, policyred, fsx, netwild, loopv6)
- [ ] AB-9 bake-off rerun on the same snapshot/HEAD: strix gufo :8080, RTX basalt, Muse :8091 pure-VRAM — all three hard tasks each
- [ ] Comparison table (pass/fail, failed test names, tokens/wall/tps) written to WORKHORSES.md; verdict on Muse as workhorse vs side lane
**Lang:** Bench + Rust.

---

### AB-15 (P1) — run the gufo inference server inside an AgenticBox sandbox
**What:** The Strix lane `:8080` (gufo, Qwen4-35B-A3B, 131k ctx, vision) is currently a **host process** (`gufo.exe`). Per the standing rule "never run executables from unvetted sources on the host", the gufo server must be launched inside an AgenticBox sandbox with the same hardened boundary as the basalt lane (read-only rootfs, `--cap-drop=ALL`, `no-new-privileges`, `--pids-limit`, `--memory`, `--cpus`, `--network none` or a port-published filtered net, non-root user), not on bare Windows/WSL. Separate AGX item — do **not** fold into the basalt sandbox work (that lane's item is the Podman CDI GPU sandbox already merged as `ca730e3`).
**Done when:**
- [x] Probe: does gufo run under the podman GPU sandbox (CDI `nvidia.com/gpu=all`) with the model available — record image, mounts, flags, port mapping (must use a non-8080 host port, e.g. `19083`, to avoid clobbering the live `:8080` lane)
  - **Result 2026-12-29 (windows gufo inside the podman sandbox) — NEGATIVE, structural.** A WSL interop-launched `gufo.exe` *does* start from inside a hardened container (`--cap-drop=ALL --security-opt=no-new-privileges --pids-limit --user 65532 --network none -v gufo:ro -v /init:ro -v /run/WSL:ro -e WSL_INTEROP`) — needs `WSL_INTEROP` + `/run/WSL` + `/init` binds, and a **Windows** model path (`CreateFileW error 3` on the Linux mount path). It loaded Qwen4 on the 8060S (gfx1151, 110 GiB free) and served a real completion (50.6 t/s, 0.69 s for 33+25 tok).
  - **But the boundary is fake for a Windows exe:** WSL interop hands execution to Windows — the process becomes a normal Windows process (PID 23524, created at the exact container-launch second, owner `n`), binds the port on the Windows side, and **survives the container being killed**. So `--cap-drop ALL`, non-root 65532, `--pids-limit`, `--network none` never apply to it. Killing the container does not reap it; killing it does not affect the container.
  - **Conclusion (superseded below):** a *Windows* gufo cannot be sandboxed by a Linux container on this box — WSL interop runs it as a host process. The native-Linux gufo (`gufo-0.42.0` linux-x86_64) loads in `ubuntu-2404` but `serve llm` failed `hipErrorNoDevice` — that was **missing `librocdxg`**, not a missing GPU.
- [x] **SOLVED 2026-12-29 — sandboxed native-Linux gufo on the 8060S from WSL2 via `/dev/dxg` + Mesa `librocdxg`.**
  - **Root cause of the old `hipErrorNoDevice`:** WSL2's kernel has `CONFIG_HSA_AMD` off → **no `/dev/kfd`** → ROCm has no host GPU. But WSL2 *does* expose **`/dev/dxg`** (D3D12/DXCore paravirt GPU device, major 10:258) and ships `libdxcore.so` + `libd3d12.so` in `/usr/lib/wsl/lib`. Upstream **gufo issue #2363** (Strix Halo on bare WSL2 under WSLg): gufo's bundled ROCm 10.1 needs `hsaKmtGetDefaultHostGpu`, **absent in published `librocdxg` v1.2.2**, so device enumeration returned nothing. Newer `librocdxg` + `HSA_ENABLE_DXG_DETECTION=1` enumerates the iGPU.
  - **Verified by me (gd60/gd62):** in `ubuntu-2404`, `gufo diagnose` → `GPU Model: AMD Radeon(TM) 8060S Graphics [gfx1151, 20 CUs] (available)`, `Compatibility Verdict: [supported]`, `hipDeviceIndex: 0`.
  - **Sandboxed run (gd62/gd72):** hardened podman container, Ubuntu 24.04 + gufo's posted deps (`libwebp.so.7` etc.), `--device /dev/dxg --cap-drop=ALL --security-opt=no-new-privileges --pids-limit 512 --network none`, mounts `/usr/lib/wsl`, `/opt/gufo`, `/opt/rocm`, model, and host `libwebp` ro; env `HSA_ENABLE_DXG_DETECTION=1` + `LD_LIBRARY_PATH`. → **`Model loaded in 53.0 s (success)`**, real completion `WSL_ROCDXG_8060S_OK` / ~200-word generation (200 tokens in ~5 s after 58 s wall incl. load).
  - **This is a real boundary** (unlike the Windows-exe interop path): it is a native Linux process in the container's namespaces, with the GPU an explicit device + read-only mounts; container removal kills it; kernel-level confinement applies. Same `--device /dev/dxg` + `--network none` shape as the basalt GPU sandbox, just `dxg` instead of CDI `nvidia.com/gpu=all`.
  - **Caveats:** (1) `--pid=host` must NOT be used with a published port — gufo then binds the host loopback :8080 (collides with the live lane); use the default netns + `-p 127.0.0.1:19085:8080`. (2) `podman run --device /dev/dxg` without `--security-opt label=disable` may be blocked by SELinux; we pass it. (3) Model load in-container 53–69 s on the 8060S with 96 GiB carve. (4) gufo's default listen is 127.0.0.1:8080 in-container; rootlessport mapping to 19085 was verified by `podman ps` (`127.0.0.1:19085->8080/tcp`) though an HTTP hit from WSL for 19085 returned empty in this round — resolve before switching Hermes wiring (either add a client into the image or use `--network=host` with `-p` unsupported).
- [ ] Hardened `agenticbox run --device /dev/dxg` invocation scripted (same flag set as above), container `memory.max`/`pids`/`CapEff=0` verified
- [ ] Matched tps pair host gufo vs sandboxed gufo (same config) recorded; `:8080` untouched throughout
- [ ] Hermes delegation wiring switched from `http://127.0.0.1:8080/v1` to the sandboxed port once verified
- [ ] Docs: note in `docs/ROADMAP.md` + kanban; threat model line for the inference server
**Refs:** `gufo.exe` PID 19620 (`:8080`, `Qwen4-35B-A3B`, ctx 131072, text+image); sandbox run command for basalt (`localhost/basalt-qwen4:0.10.0`, port `19081`); `apps/cli/src/main.rs` `run_podman_gpu_cli`; scratch `agx_verify_final.sh`.
**Lang:** Rust + Ops.

**Verdict (2026-12-29):** the "windows gufo sandboxed" question is **no** (WSL interop runs it as a host Windows process, so the container flags never apply and it outlives the container) — **but AB-15 itself is now solved on the native-Linux lane:** WSL2 exposes `/dev/dxg`, and with `librocdxg` + `HSA_ENABLE_DXG_DETECTION=1` the native gufo's HIP enumerates the 8060S (gfx1151, `[supported]`). A hardened podman container with `--device /dev/dxg --cap-drop=ALL --security-opt=no-new-privileges --pids-limit 512 --network none` (plus read-only binds of `/usr/lib/wsl`, `/opt/gufo`, `/opt/rocm`, the model, and host `libwebp`) loaded Qwen4 in ~53 s and generated a real 200-token completion. That is a genuine container boundary — the process is native Linux in the container namespaces and dies with the container. Remaining: publish a port that rootlessport actually maps to the WSL host (19085 mapping verified in `podman ps` but an HTTP hit returned empty), then script it as an `agenticbox run` invocation and record a host-vs-sandbox tps pair. Nothing is left running: all test containers removed; the live host lane `:8080` (PID 19620) untouched throughout.
**Refs (new):** scratch `qw/gd60.sh` (diagnose), `gd62.sh` (sandboxed completion), `gd72.sh` (200-token gen); upstream gufo issue #2363; `/usr/lib/wsl/lib/libdxcore.so`; `podman run --device /dev/dxg --security-opt label=disable`.
