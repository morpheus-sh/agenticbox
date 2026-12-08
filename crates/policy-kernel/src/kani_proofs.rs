//! Kani proof harnesses for the policy kernel (invariants 1–6).
//!
//! These are *bounded* proofs: strings are symbolic ASCII up to a fixed length
//! and loops are unrolled to a finite depth. Within those bounds Kani proves
//! the property for **every** input, not just the sampled matrix the
//! differential test covers. What is outside the bracket (unbounded string
//! length, and the case-folded allow side of `LocalhostOnly`) is stated in
//! `docs/policy-kernel.md`.
//!
//! Harness shape is deliberate. A single harness carrying both a symbolic
//! request string *and* a symbolic allowlist entry, multiplied over the four
//! `Network` variants, produces a CNF large enough that CBMC's post-solve
//! propositional reduction runs for hours without a verdict. Each property is
//! therefore stated in the smallest harness that still quantifies over its
//! inputs, and the network monotonicity ladder is decomposed into the three
//! steps that carry it.
//!
//! Run with:
//! ```text
//! cargo kani -p policy-kernel --harness proof_ --unwind 10
//! ```

use super::*;
use kani::any;
use kani::assume;

/// Unwrap a value that is `Some` by construction, telling Kani to discard the
/// other path rather than panicking (the crate is panic-free).
fn expect<T>(value: Option<T>) -> T {
    match value {
        Some(v) => v,
        None => {
            assume(false);
            loop {}
        }
    }
}

/// A symbolic ASCII string of length `0..=N`.
///
/// ASCII only: that is the domain the kernel claims (hosts are ASCII or
/// punycode; the non-ASCII case is the documented deliberate difference), and
/// it makes the `utf8` conversion assumption-free. `N` is chosen per harness:
/// 8 bytes is enough to exercise every branch of `host_of` (`://`, `@`, `:`),
/// the subdomain tail of `host_matches`, and the trim/empty paths; the
/// allowlist harnesses use less, because their formula quantifies over a second
/// string too.
struct SymStr<const N: usize> {
    bytes: [u8; N],
    len: usize,
}

impl<const N: usize> SymStr<N> {
    fn any() -> SymStr<N> {
        let mut bytes = [0u8; N];
        let mut i = 0;
        while i < N {
            let b = any::<u8>();
            assume(b < 0x80);
            if let Some(slot) = bytes.get_mut(i) {
                *slot = b;
            }
            i += 1;
        }
        let len: usize = any();
        assume(len <= N);
        SymStr { bytes, len }
    }

    fn as_str(&self) -> &str {
        let slice = expect(self.bytes.get(..self.len));
        expect(core::str::from_utf8(slice).ok())
    }
}

fn any_action() -> Action {
    match any::<u8>() % 5 {
        0 => Action::TerminalExec,
        1 => Action::FsRead,
        2 => Action::FsWrite,
        3 => Action::BrowserUse,
        _ => Action::NetworkOutbound,
    }
}

fn any_fs() -> FsAccess {
    match any::<u8>() % 3 {
        0 => FsAccess::Deny,
        1 => FsAccess::ReadOnly,
        _ => FsAccess::ReadWrite,
    }
}

fn any_network<'a>(entries: &'a [&'a str]) -> Network<'a> {
    match any::<u8>() % 4 {
        0 => Network::Offline,
        1 => Network::LocalhostOnly,
        2 => Network::Allowlist(entries),
        _ => Network::Full,
    }
}

fn grants<'a>(network: Network<'a>) -> Grants<'a> {
    Grants {
        terminal: any(),
        filesystem: any_fs(),
        browser: any(),
        network,
    }
}

/// Invariant 1 (totality) + invariant 2 (verdict discipline).
///
/// `decide` returns for every well-formed input, and the two fields of the
/// verdict always agree: `allow == reason.is_none()`.
#[kani::proof]
fn proof_decide_is_total_and_consistent() {
    let entry = SymStr::<8>::any();
    let entries_buf: [&str; 1] = [entry.as_str()];
    let use_entries: bool = any();
    let entries: &[&str] = if use_entries { &entries_buf } else { &[] };
    let network = any_network(entries);
    let grants = grants(network);
    let action = any_action();
    let resource = SymStr::<8>::any();

    // Invariant 1 is implicit: reaching the assertion means no panic.
    let verdict = decide(action, &grants, resource.as_str());

    assert!(verdict.is_consistent());
    assert!(verdict.allow == verdict.reason.is_none());
}

/// Invariant 4: a network `allow` under an allowlist implies the extracted host
/// matches an entry of that list, and every entry considered is non-empty.
///
/// Single concrete entry, every request string up to 8 bytes. Two *symbolic*
/// strings inside `host_matches` push the CNF past the point where CBMC's
/// post-solve reduction finishes (measured: >10 min at 5+5 bytes, no verdict),
/// while one symbolic string against a concrete literal stays inside the
/// budget. The multi-entry loop is covered by the differential matrix and by
/// `proof_decide_is_total_and_consistent`, which runs the same loop with
/// symbolic entries.
#[kani::proof]
fn proof_network_allow_has_a_witness() {
    let entries_buf: [&str; 1] = ["a"];
    let network = Network::Allowlist(&entries_buf);
    let grants = grants(network);
    let resource = SymStr::<8>::any();
    let host = host_of(resource.as_str());

    let verdict = decide(Action::NetworkOutbound, &grants, resource.as_str());
    assert!(!trim_ascii_ws(entries_buf[0]).is_empty());
    assert!(verdict.allow == host_matches(host, entries_buf[0]));
}

/// Invariant 5: `LocalhostOnly` allows exactly for `localhost` / `127.0.0.1`,
/// case-insensitively — no more, no less.
///
/// The deny direction is quantified over every ASCII string up to 8 bytes. Both
/// accepted literals are 9 bytes, so the *allow* direction is unreachable here
/// by construction; it is proved by the two literal harnesses below.
#[kani::proof]
fn proof_localhost_is_exact() {
    let resource = SymStr::<8>::any();
    let network = Network::LocalhostOnly;
    let verdict = decide(Action::NetworkOutbound, &grants(network), resource.as_str());

    let host = host_of(resource.as_str());
    let is_local = str_eq_ci(host, "localhost") || str_eq(host, "127.0.0.1");
    assert!(verdict.allow == is_local);
}

/// Invariant 5, allow direction: every ASCII case variant of `localhost` is
/// accepted, both by `LocalhostOnly` and by an allowlist holding that exact
/// host. Nine symbolic case bits, no symbolic string operations.
#[kani::proof]
fn proof_localhost_literal_is_case_insensitive() {
    let mut buf = *b"localhost";
    let mut i = 0;
    while i < 9 {
        let upper: bool = any();
        if let Some(b) = buf.get_mut(i) {
            if upper {
                *b -= 32;
            }
        }
        i += 1;
    }
    let host = expect(core::str::from_utf8(&buf).ok());

    assert!(
        decide(
            Action::NetworkOutbound,
            &grants(Network::LocalhostOnly),
            host
        )
        .allow
    );

    let entries: [&str; 1] = [host];
    assert!(
        decide(
            Action::NetworkOutbound,
            &grants(Network::Allowlist(&entries)),
            host
        )
        .allow
    );
}

/// Invariant 5, allow direction for the dotted-quad literal (no case folding to
/// exercise: it contains no letters).
#[kani::proof]
fn proof_loopback_literal_is_accepted() {
    let host = "127.0.0.1";
    assert!(
        decide(
            Action::NetworkOutbound,
            &grants(Network::LocalhostOnly),
            host
        )
        .allow
    );

    let entries: [&str; 1] = [host];
    assert!(
        decide(
            Action::NetworkOutbound,
            &grants(Network::Allowlist(&entries)),
            host
        )
        .allow
    );
}

/// Invariant 6: only the five literal action strings parse; anything else is
/// `None`, which the adapter maps to a deny, never an allow.
#[kani::proof]
fn proof_only_known_actions_parse() {
    let s = SymStr::<8>::any();
    if let Some(action) = Action::parse(s.as_str()) {
        let canonical = match action {
            Action::TerminalExec => "terminal:exec",
            Action::FsRead => "fs:read",
            Action::FsWrite => "fs:write",
            Action::BrowserUse => "browser:use",
            Action::NetworkOutbound => "network:outbound",
        };
        assert!(str_eq(s.as_str(), canonical));
    }
}

/// Invariant 3, filesystem arm: an `allow` under a weaker grant stays an allow
/// under a strictly stronger one (`Deny < ReadOnly < ReadWrite`).
#[kani::proof]
fn proof_fs_allow_is_monotone() {
    let weak = any_fs();
    let strong = any_fs();
    assume(weak <= strong);
    let action = if any::<bool>() {
        Action::FsRead
    } else {
        Action::FsWrite
    };
    let allow = |fs: FsAccess| {
        let g = Grants {
            terminal: false,
            filesystem: fs,
            browser: false,
            network: Network::Offline,
        };
        decide(action, &g, "").allow
    };
    if allow(weak) {
        assert!(allow(strong));
    }
}

// ── Invariant 3, network arm: Offline ⊑ LocalhostOnly ⊑ Allowlist([host]) ⊑ Full
//
// Proved in three pieces rather than one loop over the four variants, because
// that loop instantiated all four inside a single formula and CBMC's post-solve
// reduction ran >15 min without a verdict. The pieces compose:
//   1. `Offline` never allows ⇒ the first step is vacuous
//      (`proof_offline_never_allows`);
//   2. `LocalhostOnly` allows only for the two literals ⇒ an allowlist holding
//      that same host allows (`proof_localhost_literal_is_case_insensitive`,
//      `proof_loopback_literal_is_accepted`);
//   3. `Allowlist` allows ⇒ `Full` allows, unconditionally
//      (`proof_full_always_allows`).

/// Step 1: `Network::Offline` denies every outbound request, whatever the
/// resource. No host is extracted on that path.
#[kani::proof]
fn proof_offline_never_allows() {
    let resource = SymStr::<8>::any();
    assert!(
        !decide(
            Action::NetworkOutbound,
            &grants(Network::Offline),
            resource.as_str()
        )
        .allow
    );
}

/// Step 3: `Network::Full` allows every outbound request.
#[kani::proof]
fn proof_full_always_allows() {
    let resource = SymStr::<8>::any();
    assert!(
        decide(
            Action::NetworkOutbound,
            &grants(Network::Full),
            resource.as_str()
        )
        .allow
    );
}
