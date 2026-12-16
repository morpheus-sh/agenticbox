# ADR-0001 — Decline the Verus proof of the policy kernel

- **Status:** Declined (2026-12-16)
- **Deciders:** Nick, Hermes
- **Scope:** `crates/policy-kernel` verification route; supersedes the
  "Next step" paragraph of `docs/policy-kernel.md` §"Next step, concretely"
  (Verus annotations on `decide` + `host_matches`)
- **Context commit:** `feat/verus-kernel` (uncommitted, branched from
  `feat/policy-kernel` @ `450c89a`)

## Context

`policy-kernel` is the `#![no_std]`, `#![forbid(unsafe_code)]`,
zero-dependency verdict core. It is covered by:

- `crates/policy-kernel/tests/invariants.rs` — 8 property tests for invariants 1–6
- `crates/policy-engine/tests/kernel_equivalence.rs` — invariant 7, >10,000 cases
- `scripts/kani.sh` — 9 Kani harnesses, `--unwind 10`, **8-byte ASCII bound**,
  verified 2026-12-15 (~32 min, local only, not in CI)

Kani was assessed at **6/10**. The known gaps: the 8-byte string bound leaves
real FQDNs outside the proof; two harnesses had to narrow the world (concrete
allowlist entry, no symbolic string comparison) to converge; `fs-guard` path
containment and `network-control`'s duplicate matcher are uncovered; the
monotonicity composition of invariant 3 is prose, not machine-checked; ~32 min
and not in CI.

The proposed route to raise the score (>7.5) was a **Verus** unbounded proof
over `Seq<u8>`. Verus 0.2026.12.13 was installed in WSL (`/opt/verus`), a
`1.100.1` toolchain linked, and a spec model written at
`crates/policy-kernel/src/verus_kernel.rs` (~306 lines, `verus`-only, not
referenced by `lib.rs`).

What the model actually is:

- Hand-written parallel `spec fn`s (`parse_action`, `host_of_spec`,
  `host_matches_spec`, `decide_network_spec`) — **a model of the kernel, not
  the kernel**. Nothing links it to `lib.rs`; a divergence goes undetected.
- 5 `proof fn` lemmas for invariants 1, 3, 4, 5, 6 — **all with empty bodies**
  (`{ }`). Verus verifies the stated `ensures` from the definitions, so 1/4/5/6
  pass by unfolding and invariant 3 passes without any case analysis. It is a
  skeleton, not a proof.
- Invariant 2 (`allow ⟺ reason = None`) is not modelled (`VerdictSpec` has no
  reason field); invariant 7 is not modelled.
- Runs `verification results:: 8 verified, 0 errors` (exit 0) — that number is
  the entire evidence, and it is ~3–4/10 as evidence of the shipped code.

## Decision

**Decline the Verus proof route.** Do not spend further time filling lemma
bodies, tying the model to `lib.rs`, or wiring Verus into CI. The work stops
as a skeleton and is left parked on its own branch; nothing is merged into
`feat/policy-kernel` or `main`.

`policy-kernel` keeps its existing evidence: property tests (invariants 1–6),
the 15k-case equivalence oracle (invariant 7), and the 9 Kani harnesses. That
is the level of assurance we accept for this crate for now.

## Why not

- **Cost/benefit is poor.** The remaining work is the hard part: write the
  invariant 3 case analysis, add `reason` to the model for invariant 2,
  and — the real gap — connect the model to the shipped functions (Verus
  `exec fn` over the actual impl, or a Kani equivalence contract pinning
  model == code on bounded inputs). That is a multi-session effort for a
  crate whose behaviour is already pinned by 177 tests and 9 Kani harnesses.
- **The skeleton proves less than Kani does.** Kani runs the real `decide`
  code; the Verus model runs a copy. A model that isn't tied to the impl can
  pass while the impl is wrong.
- **No user-visible value.** The gap it closes (unbounded strings, machine-
  checked monotonicity) is real but does not change what ships. We are not
  adding a proof system to the tree for the proof's sake.
- **The alternative score was not the goal.** The 6/10 rating stands; it was
  an assessment, not a backlog item that must be raised.

## Consequences

- `docs/policy-kernel.md` §"Next step, concretely": the Verus paragraph is
  historical; the current route is Kani + the property tests. (Update when
  touching that doc.)
- `crates/policy-kernel/src/verus_kernel.rs` and `feat/verus-kernel` are
  parked, not part of the build. If ever resumed, start from the ADR's list
  of what is missing rather than from the `8 verified` line.
- The other three path items from the same assessment remain independent and
  are **not** declined by this ADR: fold in or delete `network-control`'s
  duplicate matcher; make the monotonicity composition one machine-checked
  statement; parallelize the Kani harnesses and add a path-filtered CI job.
  They are normal engineering (no proof system) and can be ticketed separately.

## Alternatives considered

1. **Continue Verus to completion** — rejected on cost/benefit above.
2. **Keep the skeleton in-tree as documentation of the spec** — rejected:
   it is uncompiled, untested, unreferenced, and an `8 verified` artifact
   that reads as stronger evidence than it is.
3. **Raise the Kani bound / parameterize it** — still a bounded proof; no
   asymptotic gain, and the three slow harnesses get slower. Not declined
   outright, just not now.

## References

- `docs/policy-kernel.md` — spec and Kani shape
- `scripts/kani.sh`, `crates/policy-kernel/src/kani_proofs.rs` — 9 harnesses
- `crates/policy-kernel/tests/invariants.rs`,
  `crates/policy-engine/tests/kernel_equivalence.rs`
- `verus_kernel.rs` on `feat/verus-kernel` (uncommitted as of this ADR)
