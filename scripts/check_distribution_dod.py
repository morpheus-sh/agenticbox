#!/usr/bin/env python3
"""DoD guards for the public distribution contract (installer, site, release)."""
import pathlib
import re
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
errors = []


def check_site_links():
    pub = ROOT / "public"
    redirects = set()
    rfile = pub / "_redirects"
    if rfile.exists():
        for line in rfile.read_text().splitlines():
            parts = line.split()
            if parts:
                redirects.add(parts[0].rstrip("/") or "/")
    for page in pub.rglob("*.html"):
        for href in re.findall(r'href="(/[^"#?]*)"', page.read_text()):
            h = href.split("?")[0].split("#")[0].rstrip("/") or "/"
            cand = pub / h.lstrip("/")
            if h in redirects or cand.exists() or (cand / "index.html").exists():
                continue
            errors.append(f"{page.relative_to(ROOT)}: dead internal link {href}")


def check_release_assets():
    rel = (ROOT / ".github/workflows/release.yml").read_text()
    ps = (ROOT / "install.ps1").read_text()
    have = set(re.findall(r"asset_os:\s*(\w+)\s*\n\s*asset_arch:\s*(\w+)", rel))
    if ("linux", "x86_64") not in have:
        errors.append("release.yml: missing linux/x86_64 asset")
    for arch in re.findall(r"windows-([\w]+)", ps):
        if ("windows", arch) not in have:
            errors.append(f"release.yml: install.ps1 expects windows-{arch}")


def check_placeholders():
    files = ["Cargo.toml", "README.md", "install.sh", "install.ps1"]
    for name in files:
        p = ROOT / name
        if p.exists() and "yourorg" in p.read_text():
            errors.append(f"{name}: placeholder org 'yourorg' still present")


def check_required_files():
    for rel in ("LICENSE-MIT", "LICENSE-APACHE", "public/favicon.svg", "public/og-image.png"):
        if not (ROOT / rel).exists():
            errors.append(f"missing {rel}")
    if (ROOT / "README.md").exists() and "LICENSE.md" in (ROOT / "README.md").read_text():
        errors.append("README.md links LICENSE.md (absent); use LICENSE-MIT / LICENSE-APACHE")


def check_lf():
    for rel in ("install.sh", ".gitattributes"):
        p = ROOT / rel
        if p.exists() and b"\r\n" in p.read_bytes():
            errors.append(f"{rel}: CRLF line endings (breaks bash / clone round-trip)")


def main():
    check_required_files()
    check_placeholders()
    check_site_links()
    check_release_assets()
    check_lf()
    if errors:
        for e in errors:
            print(f"::error::{e}")
        return 1
    print("distribution DoD checks passed")
    return 0


if __name__ == "__main__":
    sys.exit(main())
