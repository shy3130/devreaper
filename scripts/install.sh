#!/bin/sh
set -eu

# DevReaper Installer for macOS and Linux
# Usage:
#   curl -fsSL https://raw.githubusercontent.com/shy3130/devreaper/main/scripts/install.sh | sh
#   curl -fsSL https://raw.githubusercontent.com/shy3130/devreaper/main/scripts/install.sh | sh -s -- --version v0.2.0
#   curl -fsSL https://raw.githubusercontent.com/shy3130/devreaper/main/scripts/install.sh | sh -s -- --uninstall

REPO="${DEVREAPER_REPO:-shy3130/devreaper}"
INSTALL_DIR="${DEVREAPER_INSTALL_DIR:-$HOME/.local/bin}"
VERSION="${DEVREAPER_VERSION:-}"
UNINSTALL=0

usage() {
  cat <<'EOF'
DevReaper installer (macOS / Linux)

Options:
  -v, --version <tag>   Install a specific release tag (e.g. v0.2.0). Defaults to latest.
  -d, --dir <path>      Installation directory (default: ~/.local/bin).
      --uninstall       Remove the devreaper binary from the install directory.
  -h, --help            Show this help message.

Environment overrides:
  DEVREAPER_REPO        GitHub repository (default: shy3130/devreaper)
  DEVREAPER_INSTALL_DIR Installation directory (default: ~/.local/bin)
  DEVREAPER_VERSION     Release tag to install
  DEVREAPER_BASE_URL    Override release download base URL (for mirrors or testing)
EOF
}

say() {
  printf '%s\n' "$*"
}

err() {
  printf 'devreaper install error: %s\n' "$*" >&2
  exit 1
}

need_cmd() {
  command -v "$1" >/dev/null 2>&1 || err "required command not found: $1"
}

while [ $# -gt 0 ]; do
  case "$1" in
    -v|--version)
      shift
      [ $# -gt 0 ] || err "missing value for --version"
      VERSION="$1"
      shift
      ;;
    --version=*)
      VERSION="${1#*=}"
      [ -n "$VERSION" ] || err "missing value for --version"
      shift
      ;;
    -d|--dir)
      shift
      [ $# -gt 0 ] || err "missing value for --dir"
      INSTALL_DIR="$1"
      shift
      ;;
    --dir=*)
      INSTALL_DIR="${1#*=}"
      [ -n "$INSTALL_DIR" ] || err "missing value for --dir"
      shift
      ;;
    --uninstall)
      UNINSTALL=1
      shift
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      err "unknown option: $1 (use --help for usage)"
      ;;
  esac
done

if [ "$UNINSTALL" -eq 1 ]; then
  TARGET_BIN="${INSTALL_DIR}/devreaper"
  if [ -x "$TARGET_BIN" ]; then
    "$TARGET_BIN" guard uninstall >/dev/null 2>&1 || true
  fi
  if [ -e "$TARGET_BIN" ] || [ -L "$TARGET_BIN" ]; then
    rm -f "$TARGET_BIN"
    say "Removed ${TARGET_BIN}"
  else
    say "devreaper binary not found at ${TARGET_BIN}"
  fi
  say "Config (~/.config/devreaper) and data (~/.local/share/devreaper) were kept."
  say "If agent hooks were configured, run 'devreaper setup --uninstall' before removing."
  exit 0
fi

detect_target() {
  os="$(uname -s)"
  arch="$(uname -m)"

  # On Apple Silicon running under Rosetta, prefer native arm64 binary.
  if [ "$os" = "Darwin" ] && [ "$arch" = "x86_64" ]; then
    if [ "$(sysctl -n sysctl.proc_translated 2>/dev/null || echo 0)" = "1" ]; then
      arch="arm64"
    fi
  fi

  case "${os}:${arch}" in
    Darwin:arm64|Darwin:aarch64)
      printf '%s\n' "aarch64-apple-darwin"
      ;;
    Darwin:x86_64|Darwin:amd64)
      printf '%s\n' "x86_64-apple-darwin"
      ;;
    Linux:x86_64|Linux:amd64)
      printf '%s\n' "x86_64-unknown-linux-gnu"
      ;;
    Linux:aarch64|Linux:arm64)
      printf '%s\n' "aarch64-unknown-linux-gnu"
      ;;
    *)
      err "unsupported platform ${os}/${arch}. Install from source with: cargo install --git https://github.com/${REPO} --locked"
      ;;
  esac
}

download() {
  url="$1"
  dest="$2"
  if command -v curl >/dev/null 2>&1; then
    if [ -n "${GITHUB_TOKEN:-}" ]; then
      curl -fsSL -H "Authorization: Bearer ${GITHUB_TOKEN}" "$url" -o "$dest"
    else
      curl -fsSL "$url" -o "$dest"
    fi
  elif command -v wget >/dev/null 2>&1; then
    if [ -n "${GITHUB_TOKEN:-}" ]; then
      wget -q --header="Authorization: Bearer ${GITHUB_TOKEN}" "$url" -O "$dest"
    else
      wget -q "$url" -O "$dest"
    fi
  else
    err "curl or wget is required to download DevReaper"
  fi
}

resolve_latest_version() {
  if [ -n "${GITHUB_TOKEN:-}" ] && command -v curl >/dev/null 2>&1; then
    tag="$(curl -fsSL \
      -H "Accept: application/vnd.github+json" \
      -H "Authorization: Bearer ${GITHUB_TOKEN}" \
      "https://api.github.com/repos/${REPO}/releases/latest" \
      | sed -n 's/.*"tag_name"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' | head -n 1)"
    if [ -n "$tag" ]; then
      printf '%s\n' "$tag"
      return 0
    fi
  fi

  # Prefer GitHub /releases/latest redirect to avoid unauthenticated API rate limits.
  if command -v curl >/dev/null 2>&1; then
    final_url="$(curl -fsSL -o /dev/null -w '%{url_effective}' "https://github.com/${REPO}/releases/latest" 2>/dev/null || true)"
    case "$final_url" in
      */releases/tag/*)
        printf '%s\n' "${final_url##*/releases/tag/}"
        return 0
        ;;
    esac
  fi

  # Fallback to GitHub Releases API.
  tmp_json="$(mktemp)"
  if download "https://api.github.com/repos/${REPO}/releases/latest" "$tmp_json" 2>/dev/null; then
    tag="$(sed -n 's/.*"tag_name"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' "$tmp_json" | head -n 1)"
    rm -f "$tmp_json"
    if [ -n "$tag" ]; then
      printf '%s\n' "$tag"
      return 0
    fi
  else
    rm -f "$tmp_json"
  fi

  err "could not determine latest release for ${REPO}. Pass --version v0.2.0 or check https://github.com/${REPO}/releases"
}

verify_sha256() {
  archive_file="$1"
  checksum_file="$2"

  expected="$(awk '{print tolower($1)}' "$checksum_file" | head -n 1)"
  [ -n "$expected" ] || err "empty sha256 checksum file"

  if command -v sha256sum >/dev/null 2>&1; then
    actual="$(sha256sum "$archive_file" | awk '{print tolower($1)}')"
  elif command -v shasum >/dev/null 2>&1; then
    actual="$(shasum -a 256 "$archive_file" | awk '{print tolower($1)}')"
  elif command -v openssl >/dev/null 2>&1; then
    actual="$(openssl dgst -sha256 "$archive_file" | awk '{print tolower($NF)}')"
  else
    err "no sha256 verification tool found (need sha256sum, shasum, or openssl)"
  fi

  if [ "$expected" != "$actual" ]; then
    err "SHA-256 mismatch! expected=${expected} actual=${actual}"
  fi
}

need_cmd tar
need_cmd mktemp

TARGET="$(detect_target)"

if [ -z "$VERSION" ]; then
  say "Resolving latest DevReaper release..."
  VERSION="$(resolve_latest_version)"
fi

case "$VERSION" in
  v*) ;;
  *) VERSION="v${VERSION}" ;;
esac

ARCHIVE_BASE="devreaper-${VERSION}-${TARGET}"
ARCHIVE_NAME="${ARCHIVE_BASE}.tar.gz"
BASE_URL="${DEVREAPER_BASE_URL:-https://github.com/${REPO}/releases/download/${VERSION}}"
ARCHIVE_URL="${BASE_URL}/${ARCHIVE_NAME}"
CHECKSUM_URL="${BASE_URL}/${ARCHIVE_NAME}.sha256"

TMP_DIR="$(mktemp -d)"
cleanup() {
  rm -rf "$TMP_DIR"
}
trap cleanup EXIT INT TERM

say "Downloading DevReaper ${VERSION} (${TARGET})..."
download "$ARCHIVE_URL" "${TMP_DIR}/${ARCHIVE_NAME}" || err "failed to download ${ARCHIVE_URL}"
download "$CHECKSUM_URL" "${TMP_DIR}/${ARCHIVE_NAME}.sha256" || err "failed to download ${CHECKSUM_URL}"

say "Verifying SHA-256 checksum..."
verify_sha256 "${TMP_DIR}/${ARCHIVE_NAME}" "${TMP_DIR}/${ARCHIVE_NAME}.sha256"

tar -xzf "${TMP_DIR}/${ARCHIVE_NAME}" -C "$TMP_DIR"
BIN_SRC="${TMP_DIR}/${ARCHIVE_BASE}/devreaper"
[ -f "$BIN_SRC" ] || err "expected binary missing in archive: ${ARCHIVE_BASE}/devreaper"

mkdir -p "$INSTALL_DIR"
STAGE_BIN="${INSTALL_DIR}/.devreaper.tmp.$$"
cp "$BIN_SRC" "$STAGE_BIN"
chmod 755 "$STAGE_BIN"
mv -f "$STAGE_BIN" "${INSTALL_DIR}/devreaper"

if INSTALLED_VER="$("${INSTALL_DIR}/devreaper" --version 2>&1)"; then
  say ""
  say "Installed ${INSTALLED_VER} to ${INSTALL_DIR}/devreaper"
else
  say ""
  say "Installed devreaper ${VERSION} to ${INSTALL_DIR}/devreaper"
  printf 'devreaper install warning: binary verification failed (%s)\n' "$INSTALLED_VER" >&2
fi

INSTALLED_BIN="${INSTALL_DIR}/devreaper"
GUARD_PRESENT=0
if [ -f "$HOME/.config/systemd/user/devreaper-guard.service" ]; then
  GUARD_PRESENT=1
fi
for plist in "$HOME"/Library/LaunchAgents/*devreaper*.plist; do
  if [ -f "$plist" ]; then
    GUARD_PRESENT=1
  fi
done
if [ "$GUARD_PRESENT" -eq 1 ] && [ -x "$INSTALLED_BIN" ]; then
  say "Refreshing background guard service with the updated binary..."
  if "$INSTALLED_BIN" guard install >/dev/null 2>&1; then
    say "Guard service updated."
  else
    say "devreaper install warning: guard refresh failed; run '${INSTALLED_BIN} guard install' manually." >&2
  fi
fi

HOOK_HINT=0
if [ -f "$HOME/.codex/hooks.json" ] && grep -q "devreaper" "$HOME/.codex/hooks.json" 2>/dev/null; then
  HOOK_HINT=1
fi
if [ -f "$HOME/.claude/settings.json" ] && grep -q "devreaper" "$HOME/.claude/settings.json" 2>/dev/null; then
  HOOK_HINT=1
fi
if [ "$HOOK_HINT" -eq 1 ]; then
  say "Tip: AI agent hooks referencing devreaper were found. If hooks point to an old binary path, run: devreaper setup --hooks"
fi

case ":${PATH:-}:" in
  *":${INSTALL_DIR}:"*)
    ;;
  *)
    shell_name="$(basename "${SHELL:-sh}")"
    say ""
    say "Note: ${INSTALL_DIR} is not in your PATH yet. Add it with:"
    case "$shell_name" in
      zsh)
        say "  echo 'export PATH=\"${INSTALL_DIR}:\$PATH\"' >> ~/.zshrc && source ~/.zshrc"
        ;;
      bash)
        say "  echo 'export PATH=\"${INSTALL_DIR}:\$PATH\"' >> ~/.bashrc && source ~/.bashrc"
        ;;
      fish)
        say "  fish_add_path ${INSTALL_DIR}"
        ;;
      *)
        say "  export PATH=\"${INSTALL_DIR}:\$PATH\""
        ;;
    esac
    ;;
esac

say ""
say "Quick start:"
say "  devreaper                        # Open interactive terminal (TUI)"
say "  devreaper ui                     # Open built-in web console (GUI)"
say "  devreaper setup --dry-run        # Preview AI agent integration"
