//! Invariant tests for the verified core. Each test corresponds to one stated
//! invariant in `docs/policy-kernel.md`; these are the executable versions of
//! the claims a proof assistant would be asked to discharge.

use policy_kernel::{
    decide, host_matches, host_of, is_loopback, Action, FsAccess, Grants, Network, Reason, Verdict,
};

fn actions() -> Vec<Action> {
    vec![
        Action::TerminalExec,
        Action::FsRead,
        Action::FsWrite,
        Action::FsAppend,
        Action::FsDelete,
        Action::BrowserUse,
        Action::NetworkOutbound,
    ]
}

fn fs_levels() -> Vec<FsAccess> {
    vec![FsAccess::Deny, FsAccess::ReadOnly, FsAccess::ReadWrite]
}

fn grants_grid() -> Vec<Grants<'static>> {
    const L1: &[&str] = &[];
    const L2: &[&str] = &["example.com"];
    const L3: &[&str] = &["", "  Example.COM  ", "api.example.com"];
    let mut out = Vec::new();
    for &terminal in &[false, true] {
        for fs in fs_levels() {
            for &browser in &[false, true] {
                for network in [
                    Network::Offline,
                    Network::LocalhostOnly,
                    Network::Allowlist(L1),
                    Network::Allowlist(L2),
                    Network::Allowlist(L3),
                    Network::Full,
                ] {
                    out.push(Grants {
                        terminal,
                        filesystem: fs,
                        browser,
                        network,
                    });
                }
            }
        }
    }
    out
}

fn resources() -> Vec<&'static str> {
    vec![
        "",
        "localhost",
        "127.0.0.1",
        "LOCALHOST:8080",
        "127.0.0.1:11434",
        "example.com",
        "example.com:443",
        "api.example.com",
        "notexample.com",
        "evil-example.com",
        "http://example.com",
        "https://Example.COM/path?q=1#frag",
        "https://user:pass@example.com:8443/x",
        "https://localhost/health",
        "ftp://127.0.0.1:21",
        "http://[::1]:80/",
        "example.com.evil.com",
    ]
}

/// Invariant 1 + 2: totality, and the verdict fields always agree.
#[test]
fn verdict_is_always_consistent() {
    for action in actions() {
        for g in grants_grid() {
            for r in resources() {
                let v = decide(action, &g, r);
                assert!(
                    v.is_consistent(),
                    "inconsistent verdict {v:?} for {action:?} {r}"
                );
                if !v.allow {
                    assert!(v.reason.is_some());
                }
            }
        }
    }
}

/// Invariant 2, structural half: allow carries no reason.
#[test]
fn allow_never_carries_a_reason() {
    assert_eq!(
        Verdict::allow(),
        Verdict {
            allow: true,
            reason: None
        }
    );
    for action in actions() {
        for g in grants_grid() {
            let v = decide(action, &g, "example.com");
            if v.allow {
                assert_eq!(v.reason, None);
            }
        }
    }
}

/// Invariant 3: grants order is respected - a stronger grant set never turns an
/// allow into a deny (equivalently, by contrapositive: if the strong set
/// denies, every weaker set denies).
///
/// `weakens(w, s)` reads "w is no stronger than s".
#[test]
fn allow_is_monotone_under_strengthening() {
    let weakens = |w: &Grants, s: &Grants| -> bool {
        (!w.terminal || s.terminal)
            && w.filesystem <= s.filesystem
            && (!w.browser || s.browser)
            && network_no_stronger(&w.network, &s.network)
    };
    for s in grants_grid() {
        for w in grants_grid() {
            if !weakens(&w, &s) {
                continue;
            }
            for action in actions() {
                for r in resources() {
                    if decide(action, &w, r).allow {
                        assert!(
                            decide(action, &s, r).allow,
                            "monotonicity broken: {action:?} on {r}\nweak={w:?}\nstrong={s:?}"
                        );
                    }
                }
            }
        }
    }
}

/// `w` is no stronger than `s` on the network lattice.
///
/// The network grant is *not* a total order: `LocalhostOnly` and `Allowlist`
/// are only comparable when the allowlist actually covers localhost. Comparing
/// by rank would be wrong (an empty allowlist denies more than
/// `LocalhostOnly` while "ranking" higher), so the relation is spelled out.
fn network_no_stronger(w: &Network, s: &Network) -> bool {
    match (w, s) {
        (Network::Offline, _) => true,
        (_, Network::Full) => true,
        (Network::LocalhostOnly, Network::LocalhostOnly) => true,
        (Network::Allowlist(wl), Network::Allowlist(sl)) => wl.iter().all(|e| sl.contains(e)),
        // LocalhostOnly is a subset of an allowlist that covers both loopback
        // spellings.
        (Network::LocalhostOnly, Network::Allowlist(sl)) => {
            sl.iter().any(|e| host_matches("localhost", e))
                && sl.iter().any(|e| host_matches("127.0.0.1", e))
        }
        _ => false,
    }
}

/// Invariant 4: an allowlist allow is always witnessed by an entry.
#[test]
fn allowlist_allow_has_a_witness() {
    for ends in fs_levels() {
        let g = Grants {
            terminal: false,
            filesystem: ends,
            browser: false,
            network: Network::Allowlist(&["example.com", "", "  Example.COM  "]),
        };
        for r in resources() {
            let v = decide(Action::NetworkOutbound, &g, r);
            if !v.allow {
                assert_eq!(v.reason, Some(Reason::DomainNotAllowlisted));
                continue;
            }
            // Independent oracle: suffix match on '.', ASCII-case-insensitively.
            let host = host_of(r).to_ascii_lowercase();
            let witnessed = ["example.com", "", "  Example.COM  "].iter().any(|e| {
                let e = e.trim().to_ascii_lowercase();
                !e.is_empty() && (host == e || host.ends_with(&format!(".{e}")))
            });
            assert!(
                witnessed,
                "allowed {r:?} with no allowlist entry matching (host={host:?})"
            );
        }
    }
}

/// Invariant 5: LocalhostOnly covers exactly the loopback set - no
/// subdomains, no lookalikes. The set is `localhost`, any `127.x.y.z`, and
/// the IPv6 loopback `::1` (bracketed or bare).
#[test]
fn localhost_only_is_exact() {
    let g = Grants {
        terminal: false,
        filesystem: FsAccess::Deny,
        browser: false,
        network: Network::LocalhostOnly,
    };
    for r in resources() {
        let allowed = decide(Action::NetworkOutbound, &g, r).allow;
        // `host_of` is independently covered by `host_matching_cases`.
        let host = host_of(r);
        let expect = is_loopback(host);
        assert_eq!(
            allowed, expect,
            "localhost decision wrong for {r:?} (host={host:?})"
        );
    }
    // Every member of the loopback set is allowed; every near-miss is not.
    for yes in [
        "localhost",
        "LOCALHOST",
        "127.0.0.1",
        "127.1.2.3",
        "127.0.0.255",
        "::1",
        "[::1]",
    ] {
        assert!(is_loopback(yes), "{yes:?} must be loopback");
    }
    for no in [
        "::2",
        "[::2]",
        "127.",
        "127.0.0",
        "127.0.0.1.1",
        "127.0.0.1.evil.com",
        "128.0.0.1",
        "127.0.0.1000",
        "127.a.b.c",
        "localhost.evil.com",
    ] {
        assert!(!is_loopback(no), "{no:?} must not be loopback");
    }
}

/// Invariant 6: an unparseable action denies and never falls through to allow.
#[test]
fn unknown_actions_deny() {
    for action in [
        "",
        "terminal",
        "terminal:exec ",
        "FS:READ",
        "network",
        "../fs:read",
    ] {
        assert_eq!(Action::parse(action), None, "should not parse: {action:?}");
    }
    for action in [
        "terminal:exec",
        "fs:read",
        "fs:write",
        "fs:append",
        "fs:delete",
        "browser:use",
        "network:outbound",
    ] {
        assert!(Action::parse(action).is_some(), "should parse: {action:?}");
    }
}

/// `fs:append` and `fs:delete` mirror `fs:write`: allowed only under
/// `ReadWrite`, same deny reason otherwise.
#[test]
fn append_delete_mirror_write() {
    for action in [Action::FsAppend, Action::FsDelete] {
        for fs in fs_levels() {
            let g = Grants {
                terminal: false,
                filesystem: fs,
                browser: false,
                network: Network::Offline,
            };
            let v = decide(action, &g, "/workspace/x");
            let w = decide(Action::FsWrite, &g, "/workspace/x");
            assert_eq!(
                v.allow,
                fs == FsAccess::ReadWrite,
                "{action:?} under {fs:?}"
            );
            assert_eq!(v.reason, w.reason, "{action:?} reason under {fs:?}");
            assert_eq!(v.allow, w.allow, "{action:?} verdict under {fs:?}");
        }
    }
}

/// Host extraction is a pure slice of its input: no normalisation surprises.
#[test]
fn host_extraction_cases() {
    let cases = [
        ("example.com", "example.com"),
        ("example.com:443", "example.com"),
        ("https://example.com/a/b?c=d#e", "example.com"),
        ("https://user:pw@example.com:8443/x", "example.com"),
        ("http://[::1]:80/", "[::1]"),
        ("localhost", "localhost"),
        ("", ""),
        ("://", ""),
        ("file:///etc/passwd", ""),
    ];
    for (input, want) in cases {
        assert_eq!(host_of(input), want, "host_of({input:?})");
    }
}

/// Matching rules, stated positively and negatively.
#[test]
fn host_matching_cases() {
    let yes = [
        ("example.com", "example.com"),
        ("EXAMPLE.COM", "example.com"),
        ("api.example.com", "example.com"),
        ("a.b.example.com", "example.com"),
        ("api.example.com", "  API.example.com "),
        ("github.com", "*.github.com"),
        ("api.github.com", "*.github.com"),
        ("deep.api.github.com", "*.github.com"),
        ("[::1]", "[::1]"),
    ];
    let no = [
        ("notexample.com", "example.com"),
        ("example.com.evil.com", "example.com"),
        ("example.com", "api.example.com"),
        ("", ""),
        ("anything", ""),
        ("[::1]:1", "[::1]"),
        ("[::1]", "::1"),
        ("github.attack.com", "*.github.com"),
        ("notgithub.com", "*.github.com"),
    ];
    for (host, allowed) in yes {
        assert!(
            host_matches(host, allowed),
            "{host:?} should match {allowed:?}"
        );
    }
    for (host, allowed) in no {
        assert!(
            !host_matches(host, allowed),
            "{host:?} should not match {allowed:?}"
        );
    }
}
