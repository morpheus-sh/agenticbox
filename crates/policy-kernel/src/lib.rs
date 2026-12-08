//! # policy-kernel — the provable core of the AgenticBox policy decision
//!
//! This crate is the decision function of `policy-engine`, with every
//! unprovable thing removed:
//!
//! * `#![no_std]` — no heap, no threads, no I/O, no panicking paths.
//! * zero dependencies — nothing from `serde`, `tracing`, `thiserror`, `ureq`.
//! * `#![forbid(unsafe_code)]` — no raw pointers, no FFI.
//! * total functions — every input produces a verdict; there is no `unwrap`,
//!   no indexing that can go out of bounds, and no arithmetic that can overflow.
//!
//! Everything that remains is a pure function over enums, booleans and borrowed
//! string slices, i.e. inside the shape that Rust verification tools model
//! directly (anneal profile v1/v2, Aeneas/Charon, Verus, Creusot).
//!
//! The adapter in `policy-engine` owns the impure world: serde decoding,
//! `tracing`, and turning [`Reason`] into user-facing strings. It must be a
//! *refinement* - it may add context, never change a verdict.
//!
//! Stated invariants (see `docs/policy-kernel.md` for the formal versions):
//!
//! 1. **Totality** - `decide` never panics and always returns a verdict.
//! 2. **Verdict discipline** - `Verdict::allow` implies `reason.is_none()`,
//!    and `!allow` implies `reason.is_some()`.
//! 3. **Deny monotonicity** - weakening a grant can never turn a deny into an
//!    allow. (Ordering: `Deny < ReadOnly < ReadWrite`, `Offline < LocalhostOnly
//!    < Allowlist < Full`, `false < true`.)
//! 4. **Network containment** - an `allow` for `NetworkOutbound` under
//!    `Network::Allowlist` implies the extracted host matches *some* entry of
//!    that list, and the entry is non-empty.
//! 5. **Localhost exactness** - `LocalhostOnly` allows iff the extracted host is
//!    exactly `localhost` or `127.0.0.1` (case-insensitively).
//! 6. **Unknown-action denial** - an action string that does not parse is
//!    denied, never defaulted to allow.

#![no_std]
#![forbid(unsafe_code)]
#![deny(clippy::indexing_slicing)]

/// Bounded model-checking harnesses (invariants 1–6). Compiled only under
/// `cargo kani`; adds nothing to the shipped crate.
#[cfg(kani)]
mod kani_proofs;

/// A policy action, parsed from the wire string.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    TerminalExec,
    FsRead,
    FsWrite,
    BrowserUse,
    NetworkOutbound,
}

impl Action {
    /// Parse an action string. `None` is a *deny*, never an allow.
    pub fn parse(s: &str) -> Option<Action> {
        if str_eq(s, "terminal:exec") {
            Some(Action::TerminalExec)
        } else if str_eq(s, "fs:read") {
            Some(Action::FsRead)
        } else if str_eq(s, "fs:write") {
            Some(Action::FsWrite)
        } else if str_eq(s, "browser:use") {
            Some(Action::BrowserUse)
        } else if str_eq(s, "network:outbound") {
            Some(Action::NetworkOutbound)
        } else {
            None
        }
    }
}

/// Filesystem grant level. Ordered: `Deny < ReadOnly < ReadWrite`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum FsAccess {
    Deny,
    ReadOnly,
    ReadWrite,
}

/// Network grant. Ordered: `Offline < LocalhostOnly < Allowlist < Full`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Network<'a> {
    Offline,
    LocalhostOnly,
    /// Hosts are matched case-insensitively; an entry also matches its subdomains.
    Allowlist(&'a [&'a str]),
    Full,
}

impl<'a> Network<'a> {
    /// Is this the fully-open grant?
    pub fn is_full(&self) -> bool {
        matches!(self, Network::Full)
    }
}

/// The grant set for one request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Grants<'a> {
    pub terminal: bool,
    pub filesystem: FsAccess,
    pub browser: bool,
    pub network: Network<'a>,
}

/// Why a request was denied. One variant per denial site in the decision tree,
/// so the adapter never invents a message and the proof never guesses a cause.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reason {
    TerminalNotGranted,
    FsReadNotGranted,
    FsWriteNotGranted,
    BrowserNotGranted,
    DomainNotAllowlisted,
    NotLocalhost,
    Offline,
    UnknownAction,
}

impl Reason {
    /// The exact user-facing message. Kept here so the wording is part of the
    /// verified surface, not of the adapter.
    pub fn message(&self) -> &'static str {
        match self {
            Reason::TerminalNotGranted => "Terminal access not granted",
            Reason::FsReadNotGranted => "Filesystem read not granted",
            Reason::FsWriteNotGranted => "Filesystem write not granted",
            Reason::BrowserNotGranted => "Browser access not granted",
            Reason::DomainNotAllowlisted => "Domain not in allowlist",
            Reason::NotLocalhost => "Only localhost allowed",
            Reason::Offline => "Network is offline",
            Reason::UnknownAction => "Unknown action",
        }
    }
}

/// The verdict. Invariant 2: the two fields agree.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Verdict {
    pub allow: bool,
    pub reason: Option<Reason>,
}

impl Verdict {
    pub const fn allow() -> Verdict {
        Verdict {
            allow: true,
            reason: None,
        }
    }

    pub const fn deny(reason: Reason) -> Verdict {
        Verdict {
            allow: false,
            reason: Some(reason),
        }
    }

    /// Invariant 2, executable: the fields are consistent.
    pub fn is_consistent(&self) -> bool {
        self.allow == self.reason.is_none()
    }
}

/// The whole decision function.
///
/// `resource` is only inspected for [`Action::NetworkOutbound`]; every other
/// action ignores it, which is why the fs layer must *also* enforce path
/// containment (`fs-guard`) rather than relying on this verdict.
pub fn decide(action: Action, grants: &Grants<'_>, resource: &str) -> Verdict {
    match action {
        Action::TerminalExec => {
            if grants.terminal {
                Verdict::allow()
            } else {
                Verdict::deny(Reason::TerminalNotGranted)
            }
        }
        Action::FsRead => match grants.filesystem {
            FsAccess::ReadOnly | FsAccess::ReadWrite => Verdict::allow(),
            FsAccess::Deny => Verdict::deny(Reason::FsReadNotGranted),
        },
        Action::FsWrite => match grants.filesystem {
            FsAccess::ReadWrite => Verdict::allow(),
            FsAccess::ReadOnly | FsAccess::Deny => Verdict::deny(Reason::FsWriteNotGranted),
        },
        Action::BrowserUse => {
            if grants.browser {
                Verdict::allow()
            } else {
                Verdict::deny(Reason::BrowserNotGranted)
            }
        }
        Action::NetworkOutbound => decide_network(&grants.network, resource),
    }
}

/// Network arm. Split out so the containment invariant has a single home.
fn decide_network(network: &Network<'_>, resource: &str) -> Verdict {
    match network {
        Network::Full => Verdict::allow(),
        Network::Offline => Verdict::deny(Reason::Offline),
        Network::Allowlist(entries) => {
            let host = host_of(resource);
            let mut matched = false;
            let mut i = 0;
            while i < entries.len() {
                // `get` instead of `[]`: unreachable failure, but keeps the
                // function panic-free by construction.
                if let Some(entry) = entries.get(i) {
                    if host_matches(host, entry) {
                        matched = true;
                    }
                }
                i += 1;
            }
            if matched {
                Verdict::allow()
            } else {
                Verdict::deny(Reason::DomainNotAllowlisted)
            }
        }
        Network::LocalhostOnly => {
            let host = host_of(resource);
            if str_eq_ci(host, "localhost") || str_eq(host, "127.0.0.1") {
                Verdict::allow()
            } else {
                Verdict::deny(Reason::NotLocalhost)
            }
        }
    }
}

/// Extract the host from a URL-like string, as a **slice of the input**: no
/// allocation, no panic. Mirrors the historical `host_of` but without the
/// `to_lowercase` (matching is case-insensitive at the comparison site).
///
/// Handles: `scheme://`, `user:pass@`, `:port`, and paths/queries/fragments.
pub fn host_of(destination: &str) -> &str {
    let bytes = destination.as_bytes();
    let start = match find_sub(bytes, b"://") {
        Some(i) => i + 3,
        None => 0,
    };
    let authority = match bytes.get(start..) {
        Some(rest) => {
            let end = first_of(rest, b"/?#").unwrap_or(rest.len());
            match rest.get(..end) {
                Some(a) => a,
                None => rest,
            }
        }
        None => b"",
    };
    let authority = match rfind_byte(authority, b'@') {
        Some(i) => authority.get(i + 1..).unwrap_or(b""),
        None => authority,
    };
    let host = match rfind_byte(authority, b':') {
        Some(i) => authority.get(..i).unwrap_or(b""),
        None => authority,
    };
    // `host` is a sub-slice of a valid `str` cut at ASCII boundaries, so the
    // conversion always succeeds; `unwrap_or_default` keeps the no-panic claim
    // unconditional without an unreachable branch.
    core::str::from_utf8(host).unwrap_or_default()
}

/// Does `host` match `allowed`? Case-insensitive; `allowed` also covers its
/// subdomains (`api.example.com` matches `example.com`), never the reverse.
pub fn host_matches(host: &str, allowed: &str) -> bool {
    let allowed = trim_ascii_ws(allowed);
    if allowed.is_empty() {
        return false;
    }
    if str_eq_ci(host, allowed) {
        return true;
    }
    let hb = host.as_bytes();
    let ab = allowed.as_bytes();
    match hb.len().checked_sub(ab.len()) {
        Some(off) if off > 0 => match hb.get(..off) {
            Some(_) => match hb.get(off - 1) {
                Some(b'.') => match hb.get(off..) {
                    Some(tail) => eq_ci_bytes(tail, ab),
                    None => false,
                },
                _ => false,
            },
            None => false,
        },
        _ => false,
    }
}

// ── primitives (no allocation, no panic) ────────────────────────────────

fn str_eq(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.as_bytes() == b.as_bytes()
}

/// ASCII case-insensitive equality. Non-ASCII bytes compare exactly, which is
/// the right rule for hosts (IDN is punycode) and matches the historical
/// behaviour for every ASCII input.
fn str_eq_ci(a: &str, b: &str) -> bool {
    a.len() == b.len() && eq_ci_bytes(a.as_bytes(), b.as_bytes())
}

fn eq_ci_bytes(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut i = 0;
    while i < a.len() {
        match (a.get(i), b.get(i)) {
            (Some(x), Some(y)) => {
                if lower_ascii(*x) != lower_ascii(*y) {
                    return false;
                }
            }
            _ => return false,
        }
        i += 1;
    }
    true
}

fn lower_ascii(c: u8) -> u8 {
    if c.is_ascii_uppercase() {
        c + 32
    } else {
        c
    }
}

fn trim_ascii_ws(s: &str) -> &str {
    let b = s.as_bytes();
    let mut start = 0;
    while start < b.len() {
        match b.get(start) {
            Some(c) if c.is_ascii_whitespace() => start += 1,
            _ => break,
        }
    }
    let mut end = b.len();
    while end > start {
        match b.get(end - 1) {
            Some(c) if c.is_ascii_whitespace() => end -= 1,
            _ => break,
        }
    }
    s.get(start..end).unwrap_or("")
}

fn find_sub(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    let mut i = 0;
    while i + needle.len() <= haystack.len() {
        let mut j = 0;
        let mut ok = true;
        while j < needle.len() {
            match (haystack.get(i + j), needle.get(j)) {
                (Some(x), Some(y)) if x == y => {}
                _ => {
                    ok = false;
                    break;
                }
            }
            j += 1;
        }
        if ok {
            return Some(i);
        }
        i += 1;
    }
    None
}

fn first_of(haystack: &[u8], needles: &[u8]) -> Option<usize> {
    let mut i = 0;
    while i < haystack.len() {
        if let Some(c) = haystack.get(i) {
            if needles.contains(c) {
                return Some(i);
            }
        }
        i += 1;
    }
    None
}

fn rfind_byte(haystack: &[u8], needle: u8) -> Option<usize> {
    let mut i = haystack.len();
    while i > 0 {
        if let Some(c) = haystack.get(i - 1) {
            if *c == needle {
                return Some(i - 1);
            }
        }
        i -= 1;
    }
    None
}
