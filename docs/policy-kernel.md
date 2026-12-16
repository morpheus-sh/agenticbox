# policy-kernel — the formally verifiable decision core

`crates/policy-kernel` is the *decision function* of `policy-engine`, isolated
so it can be handed to a Rust verifier. `policy-engine::PolicyEngine::evaluate`
is now a thin adapter: it decodes a `PolicyRequest`, calls the kernel, and
renders the kernel's `Reason` as a message. It has no verdict logic of its own.

## Why the split

The policy engine is the component that decides whether an agent may run a
shell, read a private key, or POST data to the internet. It is the highest-value
thing in the repo to prove correct, but as it stood it was unprovable: `serde`
for decoding, `tracing` for logging, `thiserror`, `ureq` for the semantic
scorer, `String`/`Vec`/`to_lowercase()` everywhere, and a decision tree whose
branches were only covered by example tests.

Nothing in that list is *wrong*; it is simply outside what the current Rust
verification toolchain models. The kernel removes it rather than approximates
it.

## Shape of the core

```rust
#![no_std]              // no heap, no threads, no I/O
#![forbid(unsafe_code)] // no raw pointers, no FFI
// [dependencies] is empty — zero crates, direct or transitive
```

Inputs are enums, booleans and borrowed `&str` slices. Outputs are a two-field
`Verdict`. There is no `unwrap`, no `expect`, no indexing (`#![deny(clippy::
indexing_slicing)]`, `slice::get` everywhere), and no arithmetic that can
overflow. `host_of` returns a slice of its input, so host extraction costs
nothing and allocates nothing.

Public surface:

| item | purpose |
| --- | --- |
| `Action::parse(&str) -> Option<Action>` | wire string → action; `None` means deny |
| `Grants`, `FsAccess`, `Network` | the grant lattice |
| `decide(Action, &Grants, &str) -> Verdict` | **the whole decision** |
| `Verdict { allow, reason }` | verdict + optional `Reason` |
| `Reason::message() -> &'static str` | user-facing text, part of the verified surface |
| `host_of(&str) -> &str` | URL → host, slice-only, total |
| `host_matches(&str, &str) -> bool` | case-insensitive host / subdomain match |

## Invariants

Stated here as the properties a proof must discharge, and as the tests that try
to disprove them today (`crates/policy-kernel/tests/invariants.rs`).

1. **Totality.** `decide` terminates and returns for every input; it cannot
   panic. *Test:* `verdict_is_always_consistent` over the full grid. *Proof:*
   `proof_decide_is_total_and_consistent` (bounded).
2. **Verdict discipline.** `v.allow ⟺ v.reason = None`. *Test:*
   `verdict_is_always_consistent`, `allow_never_carries_a_reason`. *Proof:*
   `proof_decide_is_total_and_consistent` (bounded).
3. **Monotonicity.** With `w ⊑ s` ("`w` no stronger than `s`"), `allow(w) ⇒
   allow(s)`. Ordering: `Deny < ReadOnly < ReadWrite`; `false < true`;
   `Offline ⊑ everything`, `Allowlist(A) ⊑ Allowlist(B)` iff `A ⊆ B`, and
   `LocalhostOnly ⊑ Allowlist(B)` iff `B` covers both `localhost` and
   `127.0.0.1`; `everything ⊑ Full`.
   *Test:* `allow_is_monotone_under_strengthening`. *Proof:* filesystem arm
   `proof_fs_allow_is_monotone`; network arm composed from
   `proof_offline_never_allows`, `proof_localhost_is_exact` + the two literal
   harnesses, and `proof_full_always_allows` — see "Bounded model checking"
   for why it is composed rather than stated once. Note the network grant is
   **not** a total order — ranking `LocalhostOnly < Allowlist` is false, since
   an empty allowlist denies more than `LocalhostOnly`. The relation is
   spelled out in the test for exactly that reason.
4. **Allowlist containment.** `decide(NetworkOutbound, Allowlist(L), r).allow ⇒
   ∃ e ∈ L. host_matches(host_of(r), e) ∧ e ≠ ""`. *Test:*
   `allowlist_allow_has_a_witness`, with an independent suffix-matching oracle.
   *Proof:* `proof_network_allow_has_a_witness` (bounded, single concrete
   entry).
5. **Localhost exactness.** Under `LocalhostOnly`, allow ⟺ host is exactly
   `localhost` or `127.0.0.1` (ASCII-case-insensitive). No subdomains, no
   lookalikes. *Test:* `localhost_only_is_exact`. *Proof:*
   `proof_localhost_is_exact` (deny direction, all strings ≤ 8 bytes) plus
   `proof_localhost_literal_is_case_insensitive` and
   `proof_loopback_literal_is_accepted` (allow direction).
6. **Deny-unknown.** An action string that does not parse is denied. There is
   no wildcard, no prefix match, no default-allow arm. *Test:*
   `unknown_actions_deny`, plus the differential matrix. *Proof:*
   `proof_only_known_actions_parse` (bounded).
7. **Adapter refinement.** `PolicyEngine::evaluate` agrees with the frozen
   pre-refactor implementation on every point of a >10,000-case matrix
   (actions × resources × permission sets). *Test:*
   `crates/policy-engine/tests/kernel_equivalence.rs`.

Invariant 7 is the load-bearing one for users: it is what makes this a
refactor and not a behaviour change.

## Difference that is deliberate

`policy-kernel` compares hosts and allowlist entries **ASCII-case-insensitively
at the comparison site**, instead of lowering both sides with
`str::to_lowercase()`. For every ASCII input the two are identical (and hosts
are ASCII/punycode by definition). For non-ASCII input the old code applied
Unicode case folding and the kernel does not. That is a tightening, it is
covered by the differential matrix only on ASCII, and it is the one place where
"identical" means "identical on well-formed input".

## What is still *not* proved

- **Path containment.** `decide` ignores `resource` for filesystem actions; the
  real defence against `../../etc/shadow` is `fs-guard`'s `canonicalize` +
  prefix check, which is FFI-backed and stays outside the kernel. The policy
  verdict is a *grant* check, not a path check. This is unchanged from before,
  and worth stating plainly so nobody reads "verified policy" as "verified
  filesystem confinement".
- **The semantic guard.** `policy-engine::semantic` calls a model over HTTP with
  `ureq`; no part of that is formalisable in the kernel. The gate
  (`ThresholdGate`) is small and pure and could be moved in later.
- **Decoding.** `serde` still parses the wire format; a malformed request is a
  decode error, not a kernel verdict.
- **The adapter.** Its correctness rests on the differential test, not a proof.

## Bounded model checking (Kani)

`crates/policy-kernel/src/kani_proofs.rs` holds nine harnesses, compiled only
under `cfg(kani)` so the shipped crate keeps its zero-dependency, zero-test-scaffold
shape. Run them with `scripts/kani.sh`; a toolchain needs `cargo kani setup`
(here: Kani 0.68.0 / CBMC 6.11.0 under WSL, `ubuntu-2404`).

All nine verified on 2026-12-08, `--unwind 10`, strings bounded to 8 ASCII
bytes:

| harness | carries | time |
|---|---|---|
| `proof_fs_allow_is_monotone` | invariant 3, filesystem arm | 6 s |
| `proof_loopback_literal_is_accepted` | invariant 5, allow direction (`127.0.0.1`) | 11 s |
| `proof_offline_never_allows` | invariant 3, ladder step 1 | 29 s |
| `proof_full_always_allows` | invariant 3, ladder step 3 | 30 s |
| `proof_localhost_literal_is_case_insensitive` | invariant 5, allow direction (`localhost`) | 68 s |
| `proof_only_known_actions_parse` | invariant 6 | 76 s |
| `proof_localhost_is_exact` | invariant 5, deny direction | 498 s |
| `proof_network_allow_has_a_witness` | invariant 4 | 597 s |
| `proof_decide_is_total_and_consistent` | invariants 1 and 2 | 715 s |

The bounds are the proof: within 8 ASCII bytes Kani quantifies over *every*
input, so these are not samples. What the brackets leave out is in the next
list.

### Why the harnesses are shaped this way

The first attempt was one harness per invariant, with a symbolic request string
and a symbolic allowlist entry flowing through all four `Network` variants.
CBMC solved the SAT instance in about a second and then spent more than fifteen
minutes in its post-solve propositional reduction with no verdict — twice, for
the two allowlist harnesses. Triggering-cause is not the solver but the size of
the formula handed back for reduction, which grows with the square of the string
bound and with the number of variants instantiated inside one assertion.

So the network properties are stated in the smallest harness that still
quantifies over all their inputs:

- **The monotonicity ladder** `Offline ⊑ LocalhostOnly ⊑ Allowlist(host) ⊑ Full`
  is proved in three pieces rather than one loop, and the pieces compose:
  `Offline` never allows, so nothing needs to be monotone *out of* it;
  `LocalhostOnly` allows only for the two literals, and an allowlist holding
  that same host allows; `Full` allows unconditionally. The middle piece is
  split into a case-folded `localhost` harness (nine symbolic case bits, no
  symbolic string comparison) and a `127.0.0.1` literal harness, because both
  literals are 9 bytes and a ≤8-byte symbolic string cannot reach them.
- **Invariant 4** (allow has a witness) is proved with a concrete entry over
  every request string. Two *symbolic* strings inside `host_matches` is the one
  shape measured to blow the reduction budget even at 5+5 bytes.

### What Kani does not cover here

- **Unbounded length.** Bounded model checking proves the property up to 8
  bytes, not for all strings. Hosts longer than that (a real FQDN is) are
  covered by the differential matrix, not by the prover.
- **Invariant 4 with several entries and a symbolic entry.** The prover covers
  the single-entry case; the multi-entry loop is exercised with symbolic entries
  by `proof_decide_is_total_and_consistent` (which only checks the verdict
  invariants) and by `allowlist_allow_has_a_witness` at runtime.
- **Invariant 3 as a single statement over `w ⊑ s`.** It is composed from the
  harnesses above; the composition argument is written down here, not checked by
  a machine. The filesystem arm *is* a single quantified statement.
- **Invariant 7** (adapter refinement) is differential testing, not a proof, and
  cannot be a proof in the kernel — it is a statement about code outside it.

Total wall clock is about 34 minutes sequentially, which is why this is a local
gate and not a CI step. `ci.yml` runs fmt, clippy and the workspace tests only.

## Next step, concretely

The kernel is in the shape anneal's profile accepts (single crate, no
dependencies, scalar + enums + slices, no unwinding), so the next experiment is
`anneal` on `host_matches` + `decide` and see whether the translation succeeds
before investing in either of the heavier options. Anneal needs Nix +
bubblewrap on x86-64 Linux; the WSL distro that ran Kani has neither, so that
still needs provisioning first.

- **Verus** — annotate `decide` with `requires`/`ensures` for invariants 2–6 and
  `decreases` for the loops in `host_of`/`host_matches`. Highest confidence,
  needs the Verus toolchain. **Declined 2026-12-16** — see
  `docs/archive/0001-decline-verus-kernel-proof.md`; the parked skeleton is in
  `docs/archive/verus_kernel.rs.txt`.
- **Creusot / Aeneas + Charon** — translate to Why3 / Lean and prove there. This
  is the route that produces a machine-checkable artefact in Lean, which is the
  language the rest of the analysis used.
- **Kani** — done for what it can reach: nine harnesses, all verifying, listed
  under "Bounded model checking" above. It proves the invariants over *all*
  inputs within an 8-byte string bound, which is the ceiling for this route;
  the remaining gap is unbounded length, and closing it needs Verus.

Priority if only one is done: **Verus on `decide` + `host_matches`**, since
those two carry invariants 1–6.
