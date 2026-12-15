#!/usr/bin/env bash
# Run every Kani harness in `policy-kernel`, one process per harness.
#
# One process per harness rather than a single `cargo kani --harness proof_`
# invocation: a harness that runs long enough to hit the timeout would otherwise
# swallow the verdicts of every harness queued behind it, and the network
# harnesses are minutes apart in cost (11 s to 12 min). Each gets its own log
# and its own timeout, and the summary at the end is the thing to read.
#
# Requires: Kani installed under the toolchain (`cargo kani setup`), and a
# Linux host — CBMC does not run on Windows, so on this repo's dev box the
# script is invoked through WSL. Not wired into CI; see docs/policy-kernel.md.
#
# Usage: scripts/kani.sh [timeout_secs_per_harness]   (default 900)
set -u

TIMEOUT="${1:-900}"
CACHE_DIR="${KANI_LOG_DIR:-${TMPDIR:-/tmp}/kani-policy-kernel}"
mkdir -p "$CACHE_DIR"
cd "$(git rev-parse --show-toplevel)" || exit 1

HARNESSES=(
  proof_fs_allow_is_monotone
  proof_loopback_literal_is_accepted
  proof_offline_never_allows
  proof_full_always_allows
  proof_localhost_literal_is_case_insensitive
  proof_only_known_actions_parse
  proof_localhost_is_exact
  proof_network_allow_has_a_witness
  proof_decide_is_total_and_consistent
)

fail=0
for h in "${HARNESSES[@]}"; do
  start=$(date +%s)
  timeout "$TIMEOUT" cargo kani -p policy-kernel --harness "$h" --unwind 10 \
    > "$CACHE_DIR/$h.log" 2>&1
  rc=$?
  secs=$(( $(date +%s) - start ))
  if [ "$rc" -eq 0 ]; then
    status=OK
  elif [ "$rc" -eq 124 ]; then
    status=TIMEOUT
    fail=$((fail + 1))
  else
    status=FAIL
    fail=$((fail + 1))
  fi
  printf '%-46s %-8s %4ss\n' "$h" "$status" "$secs"
done

echo "logs: $CACHE_DIR"
if [ "$fail" -ne 0 ]; then
  echo "$fail harness(es) did not verify"
  exit 1
fi
echo "all ${#HARNESSES[@]} harnesses verified"
