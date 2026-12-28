#!/usr/bin/env python3
"""Generate a Homebrew Formula (Formula/devreaper.rb) from release SHA256SUMS.txt."""

from __future__ import annotations

import argparse
import pathlib
import re
import sys

TARGETS = (
    ("macos_arm64", "aarch64-apple-darwin"),
    ("macos_x86_64", "x86_64-apple-darwin"),
    ("linux_arm64", "aarch64-unknown-linux-gnu"),
    ("linux_x86_64", "x86_64-unknown-linux-gnu"),
)

SHA256_RE = re.compile(r"^[0-9a-f]{64}$")
TAG_RE = re.compile(r"^v?([0-9]+\.[0-9]+\.[0-9]+(?:[-+][0-9A-Za-z.-]+)?)$")


def normalize_tag(raw: str) -> tuple[str, str]:
    m = TAG_RE.match(raw.strip())
    if not m:
        raise ValueError(f"Invalid release version/tag: {raw!r}")
    version = m.group(1)
    tag = raw.strip() if raw.strip().startswith("v") else f"v{version}"
    return tag, version


def parse_checksums(text: str) -> dict[str, str]:
    checksums: dict[str, str] = {}
    for line_no, raw_line in enumerate(text.splitlines(), 1):
        line = raw_line.strip()
        if not line:
            continue
        parts = line.split()
        if len(parts) < 2:
            raise ValueError(f"Malformed checksum line {line_no}: {raw_line!r}")
        digest = parts[0].lower()
        filename = parts[-1].lstrip("*")
        if not SHA256_RE.match(digest):
            raise ValueError(f"Invalid SHA-256 digest on line {line_no}: {digest!r}")
        checksums[pathlib.Path(filename).name] = digest
    return checksums


def render_formula(tag: str, version: str, repo: str, checksums: dict[str, str]) -> str:
    resolved: dict[str, tuple[str, str]] = {}
    base = f"https://github.com/{repo}/releases/download/{tag}"
    for key, triple in TARGETS:
        archive = f"devreaper-{tag}-{triple}.tar.gz"
        if archive not in checksums:
            raise KeyError(f"Missing checksum for {archive}")
        resolved[key] = (f"{base}/{archive}", checksums[archive])

    return f'''class Devreaper < Formula
  desc "Local runtime and disk guard for AI coding agents"
  homepage "https://github.com/{repo}"
  version "{version}"
  license "AGPL-3.0-only"

  on_macos do
    if Hardware::CPU.arm?
      url "{resolved["macos_arm64"][0]}"
      sha256 "{resolved["macos_arm64"][1]}"
    else
      url "{resolved["macos_x86_64"][0]}"
      sha256 "{resolved["macos_x86_64"][1]}"
    end
  end

  on_linux do
    if Hardware::CPU.arm?
      url "{resolved["linux_arm64"][0]}"
      sha256 "{resolved["linux_arm64"][1]}"
    else
      url "{resolved["linux_x86_64"][0]}"
      sha256 "{resolved["linux_x86_64"][1]}"
    end
  end

  def install
    bin.install "devreaper"
    %w[README.md README.zh-CN.md LICENSE COMMERCIAL.md SOURCE.txt].each do |file|
      doc.install file if File.exist?(file)
    end
  end

  test do
    assert_match version.to_s, shell_output("#{{bin}}/devreaper --version")
    assert_match "devreaper", shell_output("#{{bin}}/devreaper skill print")
  end
end
'''


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--version", required=True, help="Release tag or version (e.g. v0.3.0)")
    parser.add_argument("--checksums", required=True, type=pathlib.Path, help="Path to SHA256SUMS.txt")
    parser.add_argument("--repo", default="shy3130/devreaper", help="GitHub owner/repo")
    parser.add_argument("--out", required=True, type=pathlib.Path, help="Output path for Formula .rb file")
    args = parser.parse_args(argv)

    tag, version = normalize_tag(args.version)
    checksums = parse_checksums(args.checksums.read_text(encoding="utf-8"))
    formula = render_formula(tag, version, args.repo, checksums)
    args.out.parent.mkdir(parents=True, exist_ok=True)
    args.out.write_text(formula, encoding="utf-8")
    return 0


if __name__ == "__main__":
    sys.exit(main())
