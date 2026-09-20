# Spike: semantic scorer tier for `guard` (System-One style)

Branch: `spike/semantic-scorer` (from `main` @ v0.2.0)
Status: **spike** — contract + gating + degradation paths only. No weights, no
new deps, no release-binary growth.

## What this spike establishes

Kanban item 3b. Mirrors the cua-s1 / s1-forms contract (cua-ai/cua-s1):
`context + N typed options -> N probabilities` in one pass. The 4B SemIf LLM
approach (probed 2026-09-20, see session history) validated the *contract*:
98% precision at p ≥ 0.9 on adversarial cases, ~33–42% in the 0.6–0.8 dead
zone, confidently wrong on arithmetic. The s1-forms result showed the right
*artifact shape*: a ~1 MB purpose-trained scorer beats hosted Jev (99.7% vs
83.6%) on its home task. This spike wires the contract into `policy-engine`
so any scorer — embedded ONNX micro-model or operator-run HTTP sidecar —
can serve it later.

## What landed

`crates/policy-engine/src/semantic.rs`:

- `SemanticScorer` trait — `score(context, options) -> SemanticVerdict`
  (argmax + probabilities + model revision for audit). `Send + Sync`, so the
  engine can hold `Arc<dyn SemanticScorer>`.
- `ThresholdGate` — confidence gate with default 0.9 / 0.5. p ≥ 0.9 or
  p < 0.5 → `Confident(argmax)`; in between → `Abstain` (dead zone).
  Rejects malformed/non-finite outputs.
- `MockScorer` (deterministic, semantic-free) and `UnavailableScorer` (the
  degradation path) as test backends.
- 8 unit tests, all passing; `cargo clippy -p policy-engine -- -D warnings`
  clean. Zero new dependencies.

## Deliberately not here (follow-ups)

1. **Real backends**: ONNX (candle/ort, in-process, ~1 MB weights) and HTTP
   (operator sidecar). The trait is the only integration point by design.
2. **Guard plumbing**: `PolicyEngine::evaluate` returns `Allow`/`Deny` from
   static rules; semantic tier fires only on an `Uncertain` outcome — which
   the current hand-rolled rules never produce. Needs the `policy.toml`
   work (feat/any-agent-one-policy) to declare `semantic = "..."` criteria.
3. **Training recipe + synthetic generator**: port `cua_s1/synth.py` ideas
   (distractors + confuser pairs) to AgenticBox's policy vocabulary
   (fs paths, domains, command shapes). Train per-domain scorers, ship
   weights + ECE calibration report with each policy pack.
4. **Calibration harness**: collect labeled guard decisions from the audit
   log, Platt-fit thresholds, report ECE. The 0.9/0.5 defaults here are
   folklore until that exists.
5. **Audit integration**: verdict + gate decision + scorer revision into the
   audit chain, same treatment as other decisions.

## Honest limits found while spiking

- The gate's dead-zone edges (0.5/0.9) are calibration folklore from ONE
  108-case adversarial set on ONE 4B model. Fine for a spike; must be
  re-measured per scorer/domain before any product claim.
- `MockScorer`'s confidence-decays-with-length trick makes tests readable
  but is artificial; real scorers will need band-specific fixtures.
- Static rules currently never abstain, so the semantic tier has no natural
  entry point yet — the integration order matters: policy.toml first, then
  this tier fires on `Uncertain`.
