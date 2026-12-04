#!/usr/bin/env bash
# Linux/macOS only. Source identity is reviewed in .github/upstream-lock.json.
# Use a native Linux ~/work checkout, never WSL /mnt/c or /mnt/d.
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
WORK="${WORK_DIR:-$ROOT/.build}"
case "$(uname -s)" in
  Linux) HOST_TAG=linux-x86_64 ;;
  Darwin) HOST_TAG=darwin-x86_64 ;;
  *) echo 'Use Linux or macOS with a native checkout.' >&2; exit 1 ;;
esac
if [[ "$(uname -s)" == Linux ]]; then
  case "$ROOT:$WORK" in /mnt/[a-z]/*|*:/mnt/[a-z]/*) echo 'Build in native Linux ~/work, not /mnt drives.' >&2; exit 1 ;; esac
fi
if [[ -n "${NDK_HOME:-}" && -n "${ANDROID_NDK_HOME:-}" && "$NDK_HOME" != "$ANDROID_NDK_HOME" ]]; then
  echo 'NDK_HOME and ANDROID_NDK_HOME disagree.' >&2; exit 1
fi
ANDROID_NDK_HOME="${ANDROID_NDK_HOME:-${NDK_HOME:-}}"
: "${ANDROID_NDK_HOME:?Set ANDROID_NDK_HOME to Android NDK 29.0.14206865}"
export ANDROID_NDK_HOME
BIN="$ANDROID_NDK_HOME/toolchains/llvm/prebuilt/$HOST_TAG/bin"
[[ -d "$BIN" ]] || { echo 'Missing NDK LLVM toolchain.' >&2; exit 1; }
grep -Eq '^Pkg.Revision[[:space:]]*=[[:space:]]*29\.0\.14206865[[:space:]]*$' "$ANDROID_NDK_HOME/source.properties" || {
  echo 'Android NDK 29.0.14206865 is required.' >&2; exit 1;
}
for tool in python3 git go cargo cargo-ndk; do
  command -v "$tool" >/dev/null || { echo "Missing tool: $tool (install explicitly before building)." >&2; exit 1; }
done
# Fails before git clone/fetch or compilation when commits/provenance are absent.
SOURCE_JSON="$(python3 "$ROOT/scripts/release_tools.py" sources)"
MIHOMO_COMMIT="$(python3 -c 'import json,sys;print(json.loads(sys.argv[1])["mihomo"]["commit"])' "$SOURCE_JSON")"
OTTER_COMMIT="$(python3 -c 'import json,sys;print(json.loads(sys.argv[1])["otter"]["commit"])' "$SOURCE_JSON")"
checkout_source() {
  local url="$1" commit="$2" directory="$3"
  if [[ -d "$directory/.git" ]]; then
    [[ -z "$(git -C "$directory" status --porcelain)" ]] || { echo 'Source checkout is dirty; inspect it before rebuilding.' >&2; exit 1; }
  else
    # A fresh --no-checkout clone has no worktree yet; validate cleanliness only on reuse.
    git clone --no-checkout --filter=blob:none "$url" "$directory"
  fi
  [[ "$(git -C "$directory" remote get-url origin)" == "$url" ]] || { echo 'Source origin mismatch.' >&2; exit 1; }
  git -C "$directory" fetch --depth=1 origin "$commit"
  git -C "$directory" checkout --detach "$commit"
  [[ "$(git -C "$directory" rev-parse HEAD)" == "$commit" ]] || { echo 'Source commit mismatch.' >&2; exit 1; }
}
mkdir -p "$WORK" "$ROOT/core/android/otter"
checkout_source https://github.com/MetaCubeX/mihomo.git "$MIHOMO_COMMIT" "$WORK/mihomo"
checkout_source https://github.com/famintt/otter-proxy.git "$OTTER_COMMIT" "$WORK/otter"
OUT="$ROOT/core/android"
cd "$WORK/mihomo"
go mod verify
for arch in amd64 arm64; do
  case "$arch" in amd64) cc=x86_64-linux-android26-clang ;; arm64) cc=aarch64-linux-android26-clang ;; esac
  CGO_ENABLED=1 GOOS=android GOARCH="$arch" CC="$BIN/$cc" \
    go build -mod=readonly -tags 'with_gvisor cmfa' -trimpath \
    -ldflags "-s -w -X github.com/metacubex/mihomo/constant.Version=$MIHOMO_COMMIT" \
    -o "$OUT/mihomo-$arch" .
done
cd "$WORK/otter/android/otter-android"
cargo ndk -t x86_64 -t arm64-v8a -o "$OUT/otter" build --release --locked
for abi in x86_64 arm64-v8a; do
  [[ -s "$OUT/otter/$abi/libotter_android.so" ]] || { echo "Missing JNI library for $abi." >&2; exit 1; }
done
printf 'Android cores built from reviewed commits; binaries were not executed.\n'
