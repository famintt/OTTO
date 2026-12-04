#!/usr/bin/env python3
"""Test a real Windows Portable archive without importing user profiles."""
from __future__ import annotations
import argparse
import ctypes
from ctypes import wintypes
import hashlib
import json
import os
from pathlib import Path, PurePosixPath
import subprocess
import tempfile
import time
import zipfile

ROOT = Path(__file__).resolve().parents[1]


def digest(path: Path) -> str | None:
    return hashlib.sha256(path.read_bytes()).hexdigest() if path.is_file() else None


def file_version(path: Path) -> str:
    api = ctypes.windll.version
    size = api.GetFileVersionInfoSizeW(str(path), None)
    if not size:
        raise RuntimeError("Executable has no Windows version resource")
    data = ctypes.create_string_buffer(size)
    if not api.GetFileVersionInfoW(str(path), 0, size, data):
        raise ctypes.WinError()
    pointer = ctypes.c_void_p()
    length = wintypes.UINT()
    if not api.VerQueryValueW(data, "\\", ctypes.byref(pointer), ctypes.byref(length)):
        raise ctypes.WinError()
    words = ctypes.cast(pointer, ctypes.POINTER(wintypes.DWORD))
    if words[0] != 0xFEEF04BD:
        raise RuntimeError("Invalid Windows version resource")
    return ".".join(str(n) for n in (words[2] >> 16, words[2] & 65535, words[3] >> 16, words[3] & 65535))


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--archive", type=Path, required=True)
    parser.add_argument("--report", type=Path, required=True)
    args = parser.parse_args()
    expected_version = json.loads((ROOT / "package.json").read_text(encoding="utf-8"))["version"] + ".0"
    if os.name != "nt":
        parser.error("Run on Windows with WebView2 installed")
    report = {"archive": args.archive.name, "archive_sha256": digest(args.archive),
              "scope": "Portable startup and data isolation; no GUI interaction or proxy connection"}
    appdata = Path(os.environ["APPDATA"]) / "OTTO"
    protected = [appdata / name for name in ("state.json", "settings.json", "profiles.json", "sysproxy-backup.json")]
    before = {str(path): digest(path) for path in protected}
    process = None
    try:
        with tempfile.TemporaryDirectory(prefix="OTTO portable smoke ") as directory:
            target = Path(directory) / "Program Files" / "OTTO"
            target.mkdir(parents=True)
            with zipfile.ZipFile(args.archive) as archive:
                names = archive.namelist()
                for name in names:
                    part = PurePosixPath(name)
                    if part.is_absolute() or ".." in part.parts or "\\" in name or ":" in name:
                        raise RuntimeError(f"Unsafe archive path: {name}")
                for name in ("OTTO.exe", "mihomo.exe", "otter-client.exe", "portable.flag", "data/"):
                    if name not in names:
                        raise RuntimeError(f"Missing Portable entry: {name}")
                if any(name.startswith("data/") and name != "data/" for name in names):
                    raise RuntimeError("Portable must ship an empty data directory")
                if not any(name.startswith("legal/") for name in names):
                    raise RuntimeError("Portable is missing license material")
                if archive.testzip() is not None:
                    raise RuntimeError("ZIP CRC verification failed")
                archive.extractall(target)
            report["executable_version"] = file_version(target / "OTTO.exe")
            if report["executable_version"] != expected_version:
                raise RuntimeError(f"Unexpected version: {report['executable_version']}")
            source_files = {"OTTO.exe": ROOT / "src-tauri/target/release/OTTO.exe",
                            "mihomo.exe": ROOT / "core/mihomo.exe",
                            "otter-client.exe": ROOT / "core/otter-client.exe"}
            report["executable_hashes"] = {}
            for name, source in source_files.items():
                actual = digest(target / name)
                if actual != digest(source):
                    raise RuntimeError(f"Packaged executable differs from build input: {name}")
                report["executable_hashes"][name] = actual
            env = os.environ.copy()
            env.pop("OTTO_DATA_DIR", None)
            env.pop("WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS", None)
            process = subprocess.Popen([str(target / "OTTO.exe")], cwd=ROOT, env=env,
                                       stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
            state_path = target / "data/state.json"
            deadline = time.monotonic() + 15
            while not state_path.is_file() and time.monotonic() < deadline and process.poll() is None:
                time.sleep(0.2)
            if not state_path.is_file():
                raise RuntimeError(f"Portable did not create local state; exit={process.poll()}")
            document = json.loads(state_path.read_text(encoding="utf-8"))
            if document.get("schema_version") != 1 or document.get("profiles") != []:
                raise RuntimeError("Unexpected schema or imported profiles")
            for key in ("sys_proxy", "tun", "autostart"):
                if document["settings"].get(key) is not False:
                    raise RuntimeError(f"Fresh Portable unexpectedly enables {key}")
            time.sleep(2)
            if process.poll() is not None:
                raise RuntimeError(f"Portable exited during startup: {process.returncode}")
            report.update({"local_state_created": True, "path_with_spaces": True,
                           "fresh_profiles_empty": True, "proxy_tun_autostart_disabled": True,
                           "process_running_after_startup": True})
            stopped = subprocess.run(["taskkill", "/PID", str(process.pid), "/T", "/F"],
                                     capture_output=True, timeout=15)
            process.wait(timeout=10)
            if stopped.returncode != 0:
                raise RuntimeError("Could not stop the smoke test's own process tree")
            process = None
            if before != {str(path): digest(path) for path in protected}:
                raise RuntimeError("Installed-version state changed during isolated startup")
            report.update({"installed_version_state_unchanged": True, "result": "passed"})
    except Exception as error:
        report.update({"result": "failed", "error": str(error)})
    finally:
        if process is not None and process.poll() is None:
            subprocess.run(["taskkill", "/PID", str(process.pid), "/T", "/F"], capture_output=True, timeout=15)
            process.wait(timeout=10)
        args.report.parent.mkdir(parents=True, exist_ok=True)
        args.report.write_text(json.dumps(report, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    print(json.dumps(report, ensure_ascii=False, indent=2))
    return 0 if report.get("result") == "passed" else 1


if __name__ == "__main__":
    raise SystemExit(main())
