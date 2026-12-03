#!/usr/bin/env bash
# 构建 Android 端需要的两块原生件(Linux / macOS / MSYS 都能跑):
#
#   core/android/mihomo-amd64            mihomo 内核(可执行;进 APK 时改名为 libmihomo.so)
#   core/android/mihomo-arm64
#   core/android/otter/x86_64/libotter_android.so    otter 官方 JNI 库
#   core/android/otter/arm64-v8a/libotter_android.so
#
# 环境变量:
#   ANDROID_NDK_HOME  必填,例如 D:/Android/Sdk/ndk/29.0.14206865
#   WORK_DIR          可选,源码检出目录,默认 <repo>/.build
#   OTTER_REPO        可选,默认 https://github.com/famintt/otter-proxy.git
#   MIHOMO_TAG        可选,默认 v1.19.34
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
: "${ANDROID_NDK_HOME:?需要设置 ANDROID_NDK_HOME}"
WORK="${WORK_DIR:-$ROOT/.build}"
OTTER_REPO="${OTTER_REPO:-https://github.com/famintt/otter-proxy.git}"
MIHOMO_TAG="${MIHOMO_TAG:-v1.19.34}"
OUT="$ROOT/core/android"

# clang 前缀目录(Windows 上是 windows-x86_64,Linux 是 linux-x86_64)
HOST_TAG=""
for t in linux-x86_64 darwin-x86_64 windows-x86_64; do
  if [ -d "$ANDROID_NDK_HOME/toolchains/llvm/prebuilt/$t" ]; then HOST_TAG="$t"; break; fi
done
[ -n "$HOST_TAG" ] || { echo "找不到 NDK 的 llvm prebuilt 目录"; exit 1; }
BIN="$ANDROID_NDK_HOME/toolchains/llvm/prebuilt/$HOST_TAG/bin"
mkdir -p "$WORK" "$OUT/otter/x86_64" "$OUT/otter/arm64-v8a"

echo "==> mihomo $MIHOMO_TAG"
if [ ! -d "$WORK/mihomo/.git" ]; then
  git clone --depth 1 --branch "$MIHOMO_TAG" https://github.com/MetaCubeX/mihomo.git "$WORK/mihomo"
fi
cd "$WORK/mihomo"
# cmfa 构建标签:跳过「读 /data/system/packages.xml 拿应用列表」的 root 路径
GO_TAGS="with_gvisor cmfa"
VER="$(git describe --tags --always)"
for pair in "amd64 x86_64-linux-android26-clang" "arm64 aarch64-linux-android26-clang"; do
  set -- $pair
  arch="$1"; cc="$2"
  echo "   -> $arch"
  CGO_ENABLED=1 GOOS=android GOARCH="$arch" CC="$BIN/$cc" \
    go build -tags "$GO_TAGS" -trimpath \
    -ldflags "-s -w -X github.com/metacubex/mihomo/constant.Version=$VER" \
    -o "$OUT/mihomo-$arch" .
done

echo "==> otter JNI 库"
if [ ! -d "$WORK/otter/.git" ]; then
  git clone --depth 1 "$OTTER_REPO" "$WORK/otter"
fi
cd "$WORK/otter/android/otter-android"
for pair in "x86_64 x86_64-linux-android x86_64" "arm64 aarch64-linux-android arm64-v8a"; do
  set -- $pair
  arch="$1"; triple="$2"; abi="$3"
  echo "   -> $abi"
  # cc-rs 会自己拼 "<triple>-clang"(不带 API level)去找编译器,所以造一个 shim 目录放别名,
  # 同时把社区惯用的 CC_<triple> 与 CC_<triple_下划线> 两种变量都设上。
  # 注意:不能用 symlink —— NDK 的 <triple>26-clang 是个包装脚本,内部按自己的 dirname 找 clang,
  # 走 symlink 会让 dirname 变成 shim 目录从而找不到 clang。这里写成 exec 转发脚本。
  SHIM="$WORK/shim-$abi"
  mkdir -p "$SHIM"
  printf '#!/bin/sh\nexec "%s" "$@"\n' "$BIN/${triple}26-clang" > "$SHIM/${triple}-clang"
  printf '#!/bin/sh\nexec "%s" "$@"\n' "$BIN/llvm-ar" > "$SHIM/llvm-ar"
  printf '#!/bin/sh\nexec "%s" "$@"\n' "$BIN/llvm-ranlib" > "$SHIM/llvm-ranlib"
  chmod +x "$SHIM/${triple}-clang" "$SHIM/llvm-ar" "$SHIM/llvm-ranlib"
  env \
    PATH="$SHIM:$PATH" \
    CC="$SHIM/${triple}-clang" \
    AR="$SHIM/llvm-ar" \
    "CC_${triple}=$SHIM/${triple}-clang" \
    "AR_${triple}=$SHIM/llvm-ar" \
    "CC_${arch}_linux_android=$SHIM/${triple}-clang" \
    "AR_${arch}_linux_android=$SHIM/llvm-ar" \
    "CARGO_TARGET_$(echo "$triple" | tr 'a-z-' 'A-Z_')_LINKER=$BIN/${triple}26-clang" \
    cargo build --release --target "$triple"
  cp "$WORK/otter/target/$triple/release/libotter_android.so" "$OUT/otter/$abi/libotter_android.so"
done

echo "==> 完成"
ls -la "$OUT" "$OUT/otter/x86_64" "$OUT/otter/arm64-v8a"
