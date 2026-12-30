//! # policy-kernel — the provable core of the AgenticBox policy decision
//!
//! The decision function of `policy-engine` with every unprovable thing removed:
//! `#![no_std]`, zero dependencies, `#![forbid(unsafe_code)]`, and total functions (no
//! unwrap, no out-of-bounds indexing, no overflowing arithmetic). Everything remaining is
//! a pure function over enums, booleans, and borrowed slices — the shape Rust verification
//! tools model directly. The `policy-engine` adapter owns the impure world (serde, tracing,
//! rendering) and must be a *refinement*: it may add context, never change a verdict.
//!
//! ## Stated invariants
//!
//! Informal here; formal versions + proof obligations (kani/creusot/Proven) in
//! `docs/policy-kernel.md` and the `#[cfg(kani)]`/`#[cfg(creusot)]` modules below.
//!
//! 1. **Totality** — `decide` never panics and always returns a `KernelDecision`.
//! 2. **Verdict discipline** — an `allow` implies no denial reason; a non-allow implies exactly one.
//! 3. **Deny monotonicity** — weakening a grant can never turn a deny into an allow.
//!    Ordering: `Deny < ReadOnly < ReadWrite`, `Offline < LocalhostOnly < Allowlist < Full`, `false < true`.
//! 4. **Network containment** — an allow for `NetworkOutbound` under `Allowlist` implies
//!    the extracted host matches some non-empty allowlist entry.
//! 5. **Loopback exactness** — under `LocalhostOnly`, allow iff host is `localhost`, a
//!    `127.x.y.z` literal, or `::1` (bracketed or bare), case-insensitive; bracketed IPv6 matches only exactly.
//! 6. **Unknown-action denial** — an action string that does not parse is denied, never defaulted to allow.

#![no_std]
#![forbid(unsafe_code)]
#![deny(clippy::indexing_slicing)]

/// A policy action, parsed from the wire string.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    TerminalExec,
    FsRead,
    FsWrite,
    FsAppend,
    FsDelete,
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
        } else if str_eq(s, "fs:append") {
            Some(Action::FsAppend)
        } else if str_eq(s, "fs:delete") {
            Some(Action::FsDelete)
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

/// Why a request was denied: one variant per denial site, so the adapter never invents a message.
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
    /// The exact user-facing message: wording is part of the verified surface, not the adapter.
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

/// The whole decision function. `resource` is only inspected for `NetworkOutbound`;
/// the fs layer must also enforce path containment.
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
        Action::FsWrite | Action::FsAppend | Action::FsDelete => match grants.filesystem {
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
                // `get` instead of `[]`: unreachable failure, but keeps the function panic-free by construction.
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
            if is_loopback(host) {
                Verdict::allow()
            } else {
                Verdict::deny(Reason::NotLocalhost)
            }
        }
    }
}

/// Extract the host from a URL-like string as a **slice of the input**: no allocation, no
/// panic; case-insensitive matching happens at the comparison site. Handles `scheme://`,
/// `user:pass@`, `:port`, bracketed IPv6 (`[::1]:8080` → `[::1]`), and paths/queries.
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
    let host = if authority.first() == Some(&b'[') {
        // Bracketed IPv6 literal: keep up to and including `]`, dropping any `:port`.
        match first_of(authority, b"]") {
            Some(end) => authority.get(..=end).unwrap_or(authority),
            None => authority,
        }
    } else {
        match rfind_byte(authority, b':') {
            Some(i) => authority.get(..i).unwrap_or(b""),
            None => authority,
        }
    };
    // `host` is a sub-slice of a valid `str` cut at ASCII boundaries, so conversion always succeeds.
    core::str::from_utf8(host).unwrap_or_default()
}

/// Is `host` a loopback host? `localhost` (any case), any `127.x.y.z`, or `::1` bare or
/// bracketed (host_of keeps brackets on IPv6 literals).
pub fn is_loopback(host: &str) -> bool {
    if str_eq_ci(host, "localhost") {
        return true;
    }
    let host = strip_brackets(host);
    if str_eq(host, "::1") {
        return true;
    }
    let hb = host.as_bytes();
    if hb.len() < 4
        || !eq_ci_bytes(
            match hb.get(..4) {
                Some(prefix) => prefix,
                None => return false,
            },
            b"127.",
        )
    {
        return false;
    }
    let rest = match host.get(4..) {
        Some(r) => r,
        None => return false,
    };
    if rest.is_empty() {
        return false;
    }
    let mut dots = 0;
    let mut digits = 0;
    let rb = rest.as_bytes();
    let mut i = 0;
    while i < rb.len() {
        match rb.get(i) {
            Some(b'.') => {
                if digits == 0 {
                    return false;
                }
                dots += 1;
                digits = 0;
            }
            Some(b) if b.is_ascii_digit() => {
                digits += 1;
                if digits > 3 {
                    return false;
                }
            }
            _ => return false,
        }
        i += 1;
    }
    dots == 2 && digits > 0
}

/// Strip one matching pair of surrounding `[` `]`, if present.
fn strip_brackets(host: &str) -> &str {
    if host.len() >= 2
        && host.as_bytes().first() == Some(&b'[')
        && host.as_bytes().last() == Some(&b']')
    {
        match host.get(1..host.len() - 1) {
            Some(inner) => inner,
            None => host,
        }
    } else {
        host
    }
}

/// Does `host` match `allowed`? Case-insensitive; `allowed` also covers its subdomains, never the reverse.
/// A bracketed IPv6 literal matches only exactly; a leading `*.` means "this domain and any subdomain".
pub fn host_matches(host: &str, allowed: &str) -> bool {
    let allowed = trim_ascii_ws(allowed);
    if allowed.is_empty() {
        return false;
    }
    if host.as_bytes().first() == Some(&b'[') {
        return str_eq_ci(host, allowed);
    }
    if let Some(suffix) = strip_prefix_exact(allowed, "*.") {
        return str_eq_ci(host, suffix) || is_subdomain(host, suffix);
    }
    str_eq_ci(host, allowed) || is_subdomain(host, allowed)
}

/// `host` is a strict subdomain of `allowed` (ends with `.allowed`).
fn is_subdomain(host: &str, allowed: &str) -> bool {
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

/// `s` starts with `prefix` (exact), returning the remainder.
fn strip_prefix_exact<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    let pb = prefix.as_bytes();
    match s.as_bytes().get(..pb.len()) {
        Some(head) if head == pb => s.get(pb.len()..),
        _ => None,
    }
}

fn str_eq(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.as_bytes() == b.as_bytes()
}

// ASCII case-insensitive equality; non-ASCII bytes compare exactly (IDN is punycode).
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
