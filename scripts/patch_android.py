#!/usr/bin/env python3
"""在 `tauri android init` 之后修补生成的 Android 工程(gen/android 是被 gitignore 的)。

做三件事:
1. 把跨编好的 mihomo 内核复制进 app/src/main/jniLibs/<abi>/libmihomo.so
   （Android 10+ 只允许从原生库目录执行二进制,所以内核必须以 .so 名字打包进去）
2. 给 build.gradle.kts 打开 useLegacyPackaging,让这些 .so 被真正解压到磁盘
3. 幂等：重复执行不会重复插入

用法: python scripts/patch_android.py [--core-dir core/android]
"""
import argparse
import shutil
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
GEN = ROOT / "src-tauri" / "gen" / "android" / "app"
JNI = GEN / "src" / "main" / "jniLibs"
GRADLE = GEN / "build.gradle.kts"

ABIS = {
    "x86_64": "mihomo-amd64",
    "arm64-v8a": "mihomo-arm64",
}

GRADLE_MARK = "useLegacyPackaging"
GRADLE_BLOCK = """
    // OTTO: 让 jniLibs 里的 .so 解压到 /data/app/.../lib/<abi>/,内核才能被执行
    packaging {
        jniLibs {
            useLegacyPackaging = true
        }
    }
"""


def copy_cores(core_dir: Path) -> list[str]:
    done = []
    for abi, name in ABIS.items():
        src = core_dir / name
        if not src.is_file():
            print(f"  skip {abi}: 缺少 {src}")
            continue
        dst = JNI / abi / "libmihomo.so"
        dst.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(src, dst)
        dst.chmod(0o755)
        done.append(f"{abi} <- {src.name} ({src.stat().st_size // 1048576} MiB)")
    return done


def patch_gradle() -> bool:
    if not GRADLE.is_file():
        raise SystemExit(f"没有找到 {GRADLE}，先跑 npx tauri android init")
    text = GRADLE.read_text(encoding="utf-8")
    if GRADLE_MARK in text:
        return False
    # 插到 android { ... } 的 buildFeatures 块之后
    anchor = "    buildFeatures {\n        buildConfig = true\n    }"
    if anchor not in text:
        raise SystemExit("build.gradle.kts 结构变了，找不到 buildFeatures 锚点")
    text = text.replace(anchor, anchor + "\n" + GRADLE_BLOCK, 1)
    GRADLE.write_text(text, encoding="utf-8")
    return True


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--core-dir", default="core/android")
    args = ap.parse_args()
    core_dir = (ROOT / args.core_dir).resolve()
    print(f"jniLibs -> {JNI}")
    for line in copy_cores(core_dir):
        print("  ", line)
    changed = patch_gradle()
    print("gradle:", "已打补丁" if changed else "已是最新")
    return 0


if __name__ == "__main__":
    sys.exit(main())
