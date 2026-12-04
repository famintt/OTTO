#!/usr/bin/env python3
"""Package an already-built Windows release without executing it or any core.

Local candidate packaging deliberately does not invent upstream trust or license
review. The existing release_tools.py gates still apply before publication.
"""
import argparse
import hashlib
import json
from pathlib import Path, PurePosixPath, PureWindowsPath
import re
import shutil
import struct
import sys
import tempfile
import zipfile

from release_tools import ROOT, check_config, merge_patch, read_json

PE_MACHINES = {"x64": 0x8664, "arm64": 0xAA64, "x86": 0x014C}
RESERVED = {"portable.flag", "portable-readme.txt", "portable-build.json", "sha256sums", "data"}
AUDIT_FILES = ("upstream-lock.json", "release-materials.json", "release-notes.md")


def digest(path):
    with Path(path).open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def check_pe(path, arch):
    """Reject empty/text/placeholders and a mismatched native architecture."""
    with path.open("rb") as stream:
        header = stream.read(64)
        if len(header) < 64 or header[:2] != b"MZ":
            raise ValueError(f"not a Windows PE binary: {path}")
        offset = struct.unpack_from("<I", header, 60)[0]
        if offset < 64 or offset > path.stat().st_size - 24:
            raise ValueError(f"invalid PE header offset: {path}")
        stream.seek(offset)
        pe = stream.read(24)
        if pe[:4] != b"PE\0\0" or struct.unpack_from("<H", pe, 4)[0] != PE_MACHINES[arch]:
            raise ValueError(f"PE architecture must be {arch}: {path}")


def safe_destination(value):
    name = str(value).replace("\\", "/")
    path = PurePosixPath(name)
    if (not name or path.is_absolute() or PureWindowsPath(name).drive
            or ".." in path.parts or not path.parts
            or any(":" in part or part.rstrip(" .") != part for part in path.parts)):
        raise ValueError("unsafe resource destination: " + name)
    return path


def regular_file(path, root):
    if path.is_symlink() or not path.is_file() or not path.stat().st_size:
        raise ValueError("missing, empty or linked input: " + str(path))
    if not path.resolve().is_relative_to(root):
        raise ValueError("resource escapes project root: " + str(path))


def collect_resources(root, config):
    resources = config.get("bundle", {}).get("resources", {})
    if not isinstance(resources, dict):
        raise ValueError("Portable requires explicit bundle.resources source-to-destination mappings")
    collected = {}
    occupied = set(RESERVED)

    def add(source, destination):
        regular_file(source, root)
        target = safe_destination(destination).as_posix()
        key = target.casefold()
        if key in occupied or key.startswith("data/"):
            raise ValueError("duplicate or reserved Portable destination: " + target)
        # Windows paths are case insensitive, including file-vs-directory conflicts.
        for previous in occupied:
            if key.startswith(previous + "/") or previous.startswith(key + "/"):
                raise ValueError("overlapping Portable destination: " + target)
        occupied.add(key)
        collected[target] = source

    for source_name, target_name in resources.items():
        if any(char in source_name for char in "*?["):
            raise ValueError("Portable requires explicit resources, not globs: " + source_name)
        source = root / "src-tauri" / source_name
        target = safe_destination(target_name)
        if source.is_symlink() or not source.resolve().is_relative_to(root):
            raise ValueError("linked or external resource: " + source_name)
        if source.is_dir():
            entries = sorted(source.rglob("*"))
            if any(entry.is_symlink() for entry in entries):
                raise ValueError("linked resource directory: " + source_name)
            files = [entry for entry in entries if entry.is_file()]
            if not files:
                raise ValueError("empty resource directory: " + source_name)
            for entry in files:
                add(entry, target / entry.relative_to(source).as_posix())
        else:
            add(source, target)
    for required in ("mihomo.exe", "otter-client.exe"):
        if required not in collected:
            raise ValueError("missing required Windows core resource: " + required)
    if not any(path.startswith("legal/") for path in collected):
        raise ValueError("missing legal/ resource materials")
    return collected


def readme(version):
    return fr"""OTTO {version} Windows Portable

1. 将整个压缩包解压到可写目录，再双击 OTTO.exe；不要直接在 ZIP 里运行。
2. portable.flag 启用便携模式：设置、订阅和工作数据保存到程序旁 data/。
   显式设置 OTTO_DATA_DIR 时，该环境变量优先。请不要删除 portable.flag。
3. 升级前退出 OTTO 并备份 data/；将新包解压到新目录，把原 data/ 完整复制过去。
   本包不包含个人订阅或旧版用户数据。安装版继续使用 %APPDATA%\OTTO。
   从安装版迁移时，先退出安装版和便携版，只把该目录中的 state.json 复制到 data/；
   如果旧版只有 settings.json 和 profiles.json，则仅复制这两份文件。
   不要迁移 sysproxy-backup.json 或 work/；它们包含旧环境恢复记录或运行缓存。
4. 运行需要 Microsoft Edge WebView2 Runtime。缺少时请从微软官网安装；
   Portable 包不会静默安装运行库、创建快捷方式或设置系统开机自启。
5. mihomo.exe、otter-client.exe 与 legal/ 必须和 OTTO.exe 一起保留。
6. 本包是本地构建候选；打包校验和仅证明文件完整性，不代表上游信任、
   代码签名或许可审阅已完成。现有审计材料见 legal/ 和 release-audit/；
   请在维护者完成现有发布门禁与安装/升级验收后再公开分发。
"""


def build_portable(root=ROOT, binary=None, output_dir=None, arch="x64"):
    root = Path(root).resolve()
    config = merge_patch(read_json(root / "src-tauri/tauri.conf.json"),
                         read_json(root / "src-tauri/tauri.windows.conf.json"))
    errors = check_config(config)
    if errors:
        raise ValueError("production configuration: " + "; ".join(errors))
    version = config["version"]
    if not re.fullmatch(r"[0-9]+\.[0-9]+\.[0-9]+(?:-[0-9A-Za-z.-]+)?(?:\+[0-9A-Za-z.-]+)?", version):
        raise ValueError("unsafe or unsupported package version")
    main_name = config.get("mainBinaryName", "OTTO") + ".exe"
    if main_name != "OTTO.exe":
        raise ValueError("Portable launcher contract requires mainBinaryName OTTO")
    binary = Path(binary) if binary else root / "src-tauri/target/release" / main_name
    binary = binary.resolve()
    regular_file(binary, root)
    resources = collect_resources(root, config)
    if main_name.casefold() in {name.casefold() for name in resources}:
        raise ValueError("resource overwrites the main executable")
    inputs = {main_name: binary, **resources}
    for name in AUDIT_FILES:
        path = root / ".github" / name
        regular_file(path, root)
        destination = "release-audit/" + name
        if destination.casefold() in {key.casefold() for key in inputs}:
            raise ValueError("resource overwrites audit input: " + destination)
        inputs[destination] = path
    for name in (main_name, "mihomo.exe", "otter-client.exe"):
        check_pe(inputs[name], arch)
    checksums = {name: digest(path) for name, path in sorted(inputs.items())}
    output_dir = Path(output_dir) if output_dir else root / "release-candidate/windows-portable"
    output_dir.mkdir(parents=True, exist_ok=True)
    archive_path = output_dir / f"OTTO_{version}_{arch}-portable.zip"
    checksum_path = archive_path.with_suffix(archive_path.suffix + ".sha256")
    if archive_path.exists() or checksum_path.exists():
        raise ValueError("Portable output already exists; choose a fresh --output-dir")
    record = {"status": "local-candidate-not-published", "version": version,
              "architecture": arch, "data_directory": "data/", "marker": "portable.flag",
              "environment_override": "OTTO_DATA_DIR", "input_sha256": checksums,
              "review": "See release-audit; input/output hashes are integrity records, not upstream trust or license approval."}
    generated = {"portable.flag": "OTTO portable mode\n",
                 "Portable-Readme.txt": readme(version),
                 "portable-build.json": json.dumps(record, ensure_ascii=False, indent=2) + "\n"}
    sums = [f"{value}  {name}" for name, value in checksums.items()]
    sums.extend(f"{hashlib.sha256(text.encode('utf-8')).hexdigest()}  {name}" for name, text in sorted(generated.items()))
    generated["SHA256SUMS"] = "\n".join(sorted(sums)) + "\n"
    with tempfile.TemporaryDirectory(prefix=".otto-portable-", dir=output_dir) as temporary:
        staged = Path(temporary) / archive_path.name
        with zipfile.ZipFile(staged, "w", compression=zipfile.ZIP_DEFLATED, compresslevel=9) as archive:
            for name, path in sorted(inputs.items()):
                info = zipfile.ZipInfo(name, date_time=(1980, 1, 1, 0, 0, 0))
                info.compress_type = zipfile.ZIP_DEFLATED
                info.external_attr = 0o100644 << 16
                with path.open("rb") as source, archive.open(info, "w") as target:
                    shutil.copyfileobj(source, target)
            for name, text in sorted(generated.items()):
                archive.writestr(name, text.encode("utf-8"))
            archive.writestr("data/", b"")
        with zipfile.ZipFile(staged) as archive:
            if archive.testzip() is not None:
                raise ValueError("Portable archive integrity check failed")
            for name, expected in checksums.items():
                with archive.open(name) as stream:
                    if hashlib.file_digest(stream, "sha256").hexdigest() != expected:
                        raise ValueError("Portable input changed while packaging: " + name)
        archive_hash = digest(staged)
        # Never overwrite a reviewed artifact, even if another build races this one.
        with archive_path.open("xb") as target, staged.open("rb") as source:
            shutil.copyfileobj(source, target)
        with checksum_path.open("x", encoding="utf-8", newline="\n") as target:
            target.write(archive_hash + "  " + archive_path.name + "\n")
    return archive_path


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, help="already-built release OTTO.exe; paths with spaces are supported")
    parser.add_argument("--output-dir", type=Path, help="fresh artifact directory (existing ZIPs are never overwritten)")
    parser.add_argument("--arch", choices=tuple(PE_MACHINES), default="x64")
    args = parser.parse_args()
    archive = build_portable(binary=args.binary, output_dir=args.output_dir, arch=args.arch)
    print("Portable candidate: " + str(archive))
    print("SHA256: " + str(archive.with_suffix(archive.suffix + ".sha256")))


if __name__ == "__main__":
    try:
        main()
    except (ValueError, KeyError, OSError, zipfile.BadZipFile) as error:
        print("Portable build: " + str(error), file=sys.stderr)
        sys.exit(1)
