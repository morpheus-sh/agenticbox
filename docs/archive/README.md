# Archive

Declined or abandoned work kept as documentation. Nothing here is compiled,
tested, or referenced by the build.

## Verus proof of the policy kernel (declined 2026-12-16)

- `0001-decline-verus-kernel-proof.md` — ADR-0001: why the unbounded Verus
  proof route was declined (kept the Kani harnesses + property tests instead).
- `verus_kernel.rs.txt` — the parked spec skeleton (~306 lines). It is a
  hand-written *model* of the kernel, not the kernel; 5 lemma bodies are
  empty. Not compiled by cargo; rename to `.rs` and run with `verus` if ever
  revisited. Provenance: commit `920f42a` on the old `feat/verus-kernel`
  branch; ADR at `90c2fff`.

The branch and tag `archive/verus-kernel-declined` were deleted after this
plain-text copy was added. Nothing is lost: `920f42a` and `90c2fff` remain in
the object store until gc.

## Branch hygiene

Retired branches are distilled into `docs/ROADMAP.md` before deletion;
declined work that needs a paper trail goes in `docs/archive/` plus, when
there is a decision to record, an ADR in `docs/adr/`.
