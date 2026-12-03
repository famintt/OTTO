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
# 手写 CC/AR/LINKER 会被 cc-rs 的 NDK 自动探测覆盖(它会自己拼 "<triple>-clang" 去 PATH 里找),
# 在 CI(Linux)上表现为 ring 构建 127;统一交给 cargo-ndk,它会正确设置工具链并按 abi 拷 .so。
if ! command -v cargo-ndk >/dev/null 2>&1; then
  echo "安装 cargo-ndk…"
  cargo install cargo-ndk --locked
fi
export ANDROID_NDK_HOME="$ANDROID_NDK_HOME"
# 必须在 crate 目录里跑:cargo-ndk 内部用 cwd 解析 workspace,只给 --manifest-path 会报
# "could not find Cargo.toml in <上一个 cd 的目录>"
cd "$WORK/otter/android/otter-android"
cargo ndk -t x86_64 -t arm64-v8a -o "$OUT/otter" build --release \
  || { echo "cargo ndk 失败"; find "$OUT" -maxdepth 3 | head -40; exit 1; }
echo "cargo-ndk 输出:"
find "$OUT/otter" -maxdepth 2 -type f | head -20
test -f "$OUT/otter/arm64-v8a/libotter_android.so" || {
  echo "缺少 arm64-v8a/libotter_android.so"; find "$OUT" -maxdepth 3 | head -40; exit 1; }

echo "==> 完成"
ls -la "$OUT" "$OUT/otter/x86_64" "$OUT/otter/arm64-v8a"
