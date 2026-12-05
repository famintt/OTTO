#!/usr/bin/env python3
"""在 `tauri android init` 之后修补生成的 Android 工程(gen/android 被 gitignore,每次重生成都要跑)。

做四件事:
1. 把跨编好的 mihomo 内核复制进 app/src/main/jniLibs/<abi>/libmihomo.so
   （Android 10+ 只允许从原生库目录执行二进制,所以内核必须以 .so 名字打包进去）
2. 给 build.gradle.kts 打开 useLegacyPackaging,让这些 .so 被真正解压到磁盘
3. 把 otter 官方 JNI 库(libotter_android.so)复制进 jniLibs/<abi>/,并把它的 Kotlin 门面
   (io.otterproxy.android.OtterProxy)与我们的 OttoOtter.kt 一起装进工程
4. 装入 Kotlin 侧 VPN 门面(OttoVpn.kt / OttoVpnService.kt)
5. 给 AndroidManifest.xml 加 VPN 服务声明与前台服务权限

幂等:重复执行不会重复插入。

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
KT_SRC = ROOT / "scripts" / "android"
KT_DST = GEN / "src" / "main" / "java" / "com" / "famintt" / "otto"
MANIFEST = GEN / "src" / "main" / "AndroidManifest.xml"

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

PERMS = """    <uses-permission android:name="android.permission.FOREGROUND_SERVICE" />
    <uses-permission android:name="android.permission.FOREGROUND_SERVICE_SPECIAL_USE" />
"""

SERVICE = """
        <!-- OTTO:虚拟网卡由 VpnService 建接口,mihomo 子进程通过 tun.file-descriptor 接管 -->
        <service
            android:name=".OttoVpnService"
            android:exported="false"
            android:permission="android.permission.BIND_VPN_SERVICE"
            android:foregroundServiceType="specialUse">
            <intent-filter>
                <action android:name="android.net.VpnService" />
            </intent-filter>
            <property
                android:name="android.app.PROPERTY_SPECIAL_USE_FGS_SUBTYPE"
                android:value="VPN" />
        </service>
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


def copy_otter(core_dir: Path) -> list[str]:
    """otter 的 JNI 库:core/android/otter/<abi>/libotter_android.so"""
    done = []
    for abi in ABIS:
        src = core_dir / "otter" / abi / "libotter_android.so"
        if not src.is_file():
            print(f"  skip otter {abi}: 缺少 {src}")
            continue
        dst = JNI / abi / "libotter_android.so"
        dst.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(src, dst)
        done.append(f"otter {abi} ({src.stat().st_size // 1024} KiB)")
    return done


def install_otter_kotlin() -> list[str]:
    """官方 OtterProxy.kt 必须留在 io.otterproxy.android 包下,否则 JNI 符号解析失败"""
    src_dir = KT_SRC / "otter"
    if not src_dir.is_dir():
        return []
    dst_dir = GEN / "src" / "main" / "java" / "io" / "otterproxy" / "android"
    dst_dir.mkdir(parents=True, exist_ok=True)
    done = []
    for f in sorted(src_dir.glob("*.kt")):
        shutil.copyfile(f, dst_dir / f.name)
        done.append(f"io.otterproxy.android/{f.name}")
    return done



PROGUARD_MARK = "# OTTO: JNI 入口,不能被 R8 删掉"
PROGUARD_PROTECT_RULE = "-keepclassmembers class * implements io.otterproxy.android.OtterProxy$ProtectCallback { public boolean protect(int); }"
PROGUARD_RULES = PROGUARD_MARK + """
-keep class com.famintt.otto.OttoVpn { *; }
-keep class com.famintt.otto.OttoVpnService { *; }
-keep class com.famintt.otto.OttoOtter { *; }
-keep class io.otterproxy.android.** { *; }
""" + PROGUARD_PROTECT_RULE + "\n"


def patch_proguard() -> bool:
    """release 构建会跑 R8:被 Rust 通过类名反射调用的 Kotlin 类必须保留。"""
    f = GEN / "proguard-rules.pro"
    text = f.read_text(encoding="utf-8") if f.is_file() else ""
    if PROGUARD_MARK not in text:
        f.write_text(text.rstrip() + "\n" + PROGUARD_RULES, encoding="utf-8")
        return True
    if PROGUARD_PROTECT_RULE not in text:
        f.write_text(text.rstrip() + "\n" + PROGUARD_PROTECT_RULE + "\n", encoding="utf-8")
        return True
    return False


def clean_stale_assets() -> list[str]:
    """清理 Android assets 里遗留的 Windows 可执行文件（如 mihomo.exe / otter-client.exe）。"""
    assets_dir = GEN / "src" / "main" / "assets"
    if not assets_dir.is_dir():
        return []
    removed = []
    for f in sorted(assets_dir.glob("*.exe")):
        f.unlink()
        removed.append(f.name)
    return removed


def clean_empty_jni_libs() -> list[str]:
    """清理 jniLibs 里残留的 0 字节占位 .so（如未构建 ABI 的 libotto_lib.so）。"""
    if not JNI.is_dir():
        return []
    removed = []
    for f in sorted(JNI.rglob("*.so")):
        if not f.is_symlink() and f.is_file() and f.stat().st_size == 0:
            rel = str(f.relative_to(JNI)).replace("\\", "/")
            f.unlink()
            removed.append(rel)
    for d in sorted(JNI.iterdir()):
        if d.is_dir() and d.name not in ABIS and not any(d.iterdir()):
            d.rmdir()
    return removed


def patch_gradle() -> bool:
    if not GRADLE.is_file():
        raise SystemExit(f"没有找到 {GRADLE}，先跑 npx tauri android init")
    text = GRADLE.read_text(encoding="utf-8")
    if GRADLE_MARK in text:
        return False
    anchor = "    buildFeatures {\n        buildConfig = true\n    }"
    if anchor not in text:
        raise SystemExit("build.gradle.kts 结构变了，找不到 buildFeatures 锚点")
    text = text.replace(anchor, anchor + "\n" + GRADLE_BLOCK, 1)
    GRADLE.write_text(text, encoding="utf-8")
    return True


def install_kotlin() -> list[str]:
    if not KT_SRC.is_dir():
        return []
    KT_DST.mkdir(parents=True, exist_ok=True)
    done = []
    for f in sorted(KT_SRC.glob("*.kt")):
        shutil.copyfile(f, KT_DST / f.name)
        done.append(f.name)
    return done


def patch_manifest() -> bool:
    text = MANIFEST.read_text(encoding="utf-8")
    origin = text
    if "OttoVpnService" not in text:
        text = text.replace("    </application>", SERVICE + "    </application>", 1)
    if "FOREGROUND_SERVICE_SPECIAL_USE" not in text:
        anchor = '    <uses-permission android:name="android.permission.INTERNET" />\n'
        if anchor in text:
            text = text.replace(anchor, anchor + PERMS, 1)
    if text != origin:
        MANIFEST.write_text(text, encoding="utf-8")
        return True
    return False


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--core-dir", default="core/android")
    args = ap.parse_args()
    if not GEN.is_dir():
        raise SystemExit(f"没有找到 {GEN}，先跑 npx tauri android init")
    core_dir = (ROOT / args.core_dir).resolve()
    print(f"jniLibs -> {JNI}")
    for line in copy_cores(core_dir):
        print("  ", line)
    for line in copy_otter(core_dir):
        print("  ", line)
    print("gradle:", "已打补丁" if patch_gradle() else "已是最新")
    kt = install_kotlin() + install_otter_kotlin()
    print("kotlin:", ", ".join(kt) if kt else "无源文件")
    print("manifest:", "已打补丁" if patch_manifest() else "已是最新")
    print("proguard:", "已打补丁" if patch_proguard() else "已是最新")
    pruned = clean_stale_assets()
    if pruned:
        print("pruned stale assets:", ", ".join(pruned))
    pruned_so = clean_empty_jni_libs()
    if pruned_so:
        print("pruned empty jniLibs:", ", ".join(pruned_so))
    return 0


if __name__ == "__main__":
    sys.exit(main())
