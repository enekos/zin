#!/bin/sh
# Install the zin binary from a GitHub release.
#
#   curl -fsSL https://raw.githubusercontent.com/enekos/zin/main/install.sh | sh
#   curl -fsSL https://raw.githubusercontent.com/enekos/zin/main/install.sh | sh -s -- --version v0.7.0 --to /usr/local/bin
#
# Options (or environment variables):
#   --version VERSION   ZIN_VERSION       release tag, e.g. v0.7.0 (default: the latest release)
#   --to DIR            ZIN_INSTALL_DIR   where to put zin (default: $HOME/.local/bin)
#   ZIN_DOWNLOAD_URL    releases base URL (default: https://github.com/enekos/zin/releases)
#
# Linux gets a static (musl) binary; macOS a native one. Every download is
# checked against the release's SHA256SUMS before anything is installed.
set -eu

REPO_URL="${ZIN_DOWNLOAD_URL:-https://github.com/enekos/zin/releases}"
VERSION="${ZIN_VERSION:-}"
INSTALL_DIR="${ZIN_INSTALL_DIR:-${HOME:?HOME is not set}/.local/bin}"

say() { printf 'zin-install: %s\n' "$*" >&2; }
fail() { say "error: $*"; exit 1; }
usage() {
  cat <<'EOF'
Install the zin binary from a GitHub release.

usage: install.sh [--version vX.Y.Z] [--to DIR]
  --version  release tag (default: latest; env ZIN_VERSION)
  --to       install directory (default: $HOME/.local/bin; env ZIN_INSTALL_DIR)
EOF
}

while [ $# -gt 0 ]; do
  case "$1" in
    --version) [ $# -ge 2 ] || fail "--version needs a value"; VERSION="$2"; shift 2 ;;
    --version=*) VERSION="${1#*=}"; shift ;;
    --to) [ $# -ge 2 ] || fail "--to needs a directory"; INSTALL_DIR="$2"; shift 2 ;;
    --to=*) INSTALL_DIR="${1#*=}"; shift ;;
    -h | --help) usage; exit 0 ;;
    *) fail "unknown option $1" ;;
  esac
done

# HTTPS only, unless a mirror or test server was named explicitly over http.
case "$REPO_URL" in http://*) proto='=https,http' ;; *) proto='=https' ;; esac
if command -v curl >/dev/null 2>&1; then
  fetch() { curl --proto "$proto" --proto-redir "$proto" -fsSL --retry 3 -o "$2" "$1"; }
  resolve() { curl --proto "$proto" --proto-redir "$proto" -fsSL --retry 3 -o /dev/null -w '%{url_effective}' "$1"; }
elif command -v wget >/dev/null 2>&1; then
  fetch() { wget -q -O "$2" "$1"; }
  resolve() { wget -q -S -O /dev/null "$1" 2>&1 | sed -n 's/^ *[Ll]ocation: *//p' | tail -n 1 | tr -d '\r'; }
else
  fail "curl or wget is required"
fi

if command -v sha256sum >/dev/null 2>&1; then
  digest() { sha256sum "$1" | cut -d ' ' -f 1; }
elif command -v shasum >/dev/null 2>&1; then
  digest() { shasum -a 256 "$1" | cut -d ' ' -f 1; }
else
  fail "sha256sum or shasum is required to verify the download"
fi

os="$(uname -s)"
arch="$(uname -m)"
case "$arch" in
  x86_64 | amd64) arch=x86_64 ;;
  arm64 | aarch64) arch=aarch64 ;;
  *) fail "no prebuilt zin for $arch; install with: cargo install zin-spec" ;;
esac
case "$os" in
  Linux) targets="$arch-unknown-linux-musl $arch-unknown-linux-gnu" ;;
  Darwin)
    # An x86_64 shell under Rosetta still runs on Apple silicon.
    if [ "$arch" = x86_64 ] && [ "$(sysctl -n hw.optional.arm64 2>/dev/null || echo 0)" = 1 ]; then
      arch=aarch64
    fi
    targets="$arch-apple-darwin" ;;
  *) fail "no prebuilt zin for $os; install with: cargo install zin-spec" ;;
esac

if [ -z "$VERSION" ]; then
  latest="$(resolve "$REPO_URL/latest")" || fail "cannot reach $REPO_URL/latest"
  VERSION="${latest##*/}"
  case "$VERSION" in v[0-9]*) ;; *) fail "cannot tell the latest release from $latest" ;; esac
fi
case "$VERSION" in v*) ;; *) VERSION="v$VERSION" ;; esac

tmp="$(mktemp -d 2>/dev/null || mktemp -d -t zin-install)"
trap 'rm -rf "$tmp"' EXIT INT TERM

base="$REPO_URL/download/$VERSION"
fetch "$base/SHA256SUMS" "$tmp/SHA256SUMS" || fail "zin $VERSION has no SHA256SUMS at $base"

# The checksum listed for a file name (sha256sum writes "hash  name" or "hash *name").
checksum() { awk -v file="$1" '$2 == file || $2 == "*" file { print $1; exit }' "$tmp/SHA256SUMS"; }

# Releases before musl builds only carry glibc archives: take the first listed.
asset=""
for target in $targets; do
  candidate="zin-$VERSION-$target.tar.gz"
  if [ -n "$(checksum "$candidate")" ]; then
    asset="$candidate"
    break
  fi
done
[ -n "$asset" ] || fail "zin $VERSION has no build for $(echo "$targets" | cut -d ' ' -f 1)"

say "downloading $asset"
fetch "$base/$asset" "$tmp/$asset" || fail "cannot download $base/$asset"
expected="$(checksum "$asset")"
actual="$(digest "$tmp/$asset")"
[ "$expected" = "$actual" ] || fail "checksum mismatch for $asset (expected $expected, got $actual)"

tar -xzf "$tmp/$asset" -C "$tmp"
binary="$tmp/${asset%.tar.gz}/zin"
[ -f "$binary" ] || fail "$asset does not contain zin"

mkdir -p "$INSTALL_DIR"
# Copy then rename, so a running zin is never half overwritten.
cp "$binary" "$INSTALL_DIR/.zin.tmp.$$"
chmod 755 "$INSTALL_DIR/.zin.tmp.$$"
mv -f "$INSTALL_DIR/.zin.tmp.$$" "$INSTALL_DIR/zin"

say "installed $("$INSTALL_DIR/zin" --version) to $INSTALL_DIR/zin"
case ":$PATH:" in
  *":$INSTALL_DIR:"*) ;;
  *) say "add $INSTALL_DIR to your PATH, e.g.: export PATH=\"$INSTALL_DIR:\$PATH\"" ;;
esac
