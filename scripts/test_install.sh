#!/bin/sh
# Exercise install.sh against a release served from a local directory:
#   scripts/test_install.sh path/to/zin
# The binary is packed as this machine's release archive, so the installed
# zin must run here. Checks a clean install, a tampered checksum, a missing
# build and the glibc fallback for releases without musl archives.
set -eu
binary="$(cd "$(dirname "$1")" && pwd)/$(basename "$1")"
root="$(cd "$(dirname "$0")/.." && pwd)"
work="$(mktemp -d)"
server=""
cleanup() { [ -z "$server" ] || kill "$server" 2>/dev/null || true; rm -rf "$work"; }
trap cleanup EXIT INT TERM

case "$(uname -m)" in x86_64 | amd64) arch=x86_64 ;; *) arch=aarch64 ;; esac
case "$(uname -s)" in
  Linux) target="$arch-unknown-linux-musl"; fallback="$arch-unknown-linux-gnu" ;;
  *) target="$arch-apple-darwin"; fallback="" ;;
esac

release() { # release VERSION TARGET -> $work/download/VERSION with SHA256SUMS
  dir="$work/download/$1"
  mkdir -p "$dir/zin-$1-$2"
  cp "$binary" "$root/LICENSE" "$dir/zin-$1-$2/"
  (cd "$dir" && tar czf "zin-$1-$2.tar.gz" "zin-$1-$2" && rm -rf "zin-$1-$2")
  (cd "$dir" && if command -v sha256sum >/dev/null; then sha256sum ./*.tar.gz; else shasum -a 256 ./*.tar.gz; fi \
    | sed 's# \./# #' > SHA256SUMS)
}

release v0.0.1 "$target"
release v0.0.2 "$target"
# Corrupt the archive after its checksum was taken.
printf 'x' >> "$work/download/v0.0.2/zin-v0.0.2-$target.tar.gz"
mkdir -p "$work/download/v0.0.3" && : > "$work/download/v0.0.3/SHA256SUMS"
[ -z "$fallback" ] || release v0.0.4 "$fallback"

port="$(python3 -c 'import socket; s=socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1])')"
python3 -m http.server "$port" --bind 127.0.0.1 --directory "$work" >/dev/null 2>&1 &
server=$!
for _ in 1 2 3 4 5 6 7 8 9 10; do
  curl -fsS "http://127.0.0.1:$port/download/v0.0.1/SHA256SUMS" >/dev/null 2>&1 && break
  sleep 0.3
done
export ZIN_DOWNLOAD_URL="http://127.0.0.1:$port"

sh "$root/install.sh" --version v0.0.1 --to "$work/bin"
"$work/bin/zin" --version
echo "ok: install"

sh "$root/install.sh" --version 0.0.1 --to "$work/bin" 2>/dev/null
echo "ok: reinstall over an existing binary, version without v"

if sh "$root/install.sh" --version v0.0.2 --to "$work/tampered" 2>"$work/err"; then
  echo "tampered archive installed" >&2; exit 1
fi
grep -q "checksum mismatch" "$work/err"
[ ! -e "$work/tampered/zin" ]
echo "ok: checksum mismatch refused"

if sh "$root/install.sh" --version v0.0.3 --to "$work/none" 2>"$work/err"; then
  echo "missing build installed" >&2; exit 1
fi
grep -q "has no build for" "$work/err"
echo "ok: missing build refused"

if [ -n "$fallback" ] && ldd "$binary" >/dev/null 2>&1; then
  sh "$root/install.sh" --version v0.0.4 --to "$work/gnu"
  "$work/gnu/zin" --version
  echo "ok: glibc fallback"
fi
