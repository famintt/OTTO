"""Offline Portable packaging checks; PE fixtures are synthetic test inputs only."""
import hashlib
import json
from pathlib import Path
import struct
import tempfile
import unittest
import zipfile

import build_windows_portable as portable


class PortableTests(unittest.TestCase):
    def setUp(self):
        self.temporary = tempfile.TemporaryDirectory(prefix="OTTO packaging spaces ")
        self.addCleanup(self.temporary.cleanup)
        self.root = Path(self.temporary.name) / "Project with spaces"
        (self.root / "src-tauri/target/release").mkdir(parents=True)
        (self.root / "core").mkdir()
        (self.root / "docs/release-materials").mkdir(parents=True)
        (self.root / ".github").mkdir()
        security = {"csp": "default-src 'self'; script-src 'self'; object-src 'none'; base-uri 'self'; frame-ancestors 'none'; connect-src 'self' ipc: http://ipc.localhost https://ipc.localhost"}
        self.base = {"version": "1.6.0", "mainBinaryName": "OTTO", "app": {"security": security},
                     "bundle": {"resources": {"../docs/release-materials/": "legal/"}}}
        self.windows = {"bundle": {"resources": {"../core/mihomo.exe": "mihomo.exe", "../core/otter-client.exe": "otter-client.exe"}}}
        self.save_config()
        self.binary = self.root / "src-tauri/target/release/OTTO.exe"
        for path in (self.binary, self.root / "core/mihomo.exe", self.root / "core/otter-client.exe"):
            self.write_pe(path)
        (self.root / "docs/release-materials/README.md").write_text("Fixture checklist; not a license grant", encoding="utf-8")
        (self.root / "docs/release-materials/NOTICE.txt").write_text("Test notice", encoding="utf-8")
        for name in portable.AUDIT_FILES:
            (self.root / ".github" / name).write_text('{"status":"pending","sha256":null}', encoding="utf-8")

    def save_config(self):
        (self.root / "src-tauri/tauri.conf.json").write_text(json.dumps(self.base), encoding="utf-8")
        (self.root / "src-tauri/tauri.windows.conf.json").write_text(json.dumps(self.windows), encoding="utf-8")

    @staticmethod
    def write_pe(path, machine=0x8664):
        header = bytearray(256)
        header[:2] = b"MZ"
        struct.pack_into("<I", header, 60, 128)
        header[128:132] = b"PE\0\0"
        struct.pack_into("<H", header, 132, machine)
        path.write_bytes(header)

    def build(self, **kwargs):
        return portable.build_portable(root=self.root, **kwargs)

    def test_spaces_resources_marker_clean_data_and_integrity(self):
        # Unrelated work data and output-directory files must never enter a ZIP.
        (self.root / "core/private-subscription.txt").write_text("secret", encoding="utf-8")
        (self.binary.parent / "settings.json").write_text("secret", encoding="utf-8")
        output = self.root / "Output with spaces"
        output.mkdir()
        (output / "old-data.txt").write_text("private", encoding="utf-8")
        archive = self.build(output_dir=output)
        self.assertEqual(archive.name, "OTTO_1.6.0_x64-portable.zip")
        with zipfile.ZipFile(archive) as zipped:
            names = set(zipped.namelist())
            self.assertTrue({"OTTO.exe", "mihomo.exe", "otter-client.exe", "portable.flag", "data/", "legal/NOTICE.txt", "Portable-Readme.txt", "portable-build.json"} <= names)
            self.assertFalse(any("secret" in name or "settings" in name or "old-data" in name for name in names))
            self.assertEqual(zipped.read("OTTO.exe"), self.binary.read_bytes())
            self.assertEqual(zipped.read("data/"), b"")
            for line in zipped.read("SHA256SUMS").decode().splitlines():
                expected, name = line.split("  ", 1)
                self.assertEqual(hashlib.sha256(zipped.read(name)).hexdigest(), expected, name)
            record = json.loads(zipped.read("portable-build.json"))
            self.assertEqual(record["status"], "local-candidate-not-published")
            self.assertEqual(record["data_directory"], "data/")
            self.assertIn("OTTO_DATA_DIR", zipped.read("Portable-Readme.txt").decode())
            self.assertIsNone(json.loads(zipped.read("release-audit/upstream-lock.json"))["sha256"])
        expected = archive.with_suffix(".zip.sha256").read_text().split()[0]
        self.assertEqual(expected, portable.digest(archive))

    def test_version_is_read_from_release_config(self):
        self.base["version"] = "1.6.1-beta.2"
        self.save_config()
        self.assertEqual(self.build().name, "OTTO_1.6.1-beta.2_x64-portable.zip")

    def test_missing_core_fails_before_output(self):
        (self.root / "core/mihomo.exe").unlink()
        with self.assertRaisesRegex(ValueError, "missing, empty"):
            self.build()
        self.assertFalse((self.root / "release-candidate").exists())

    def test_text_core_cannot_be_packaged_as_executable(self):
        (self.root / "core/mihomo.exe").write_text("placeholder", encoding="utf-8")
        with self.assertRaisesRegex(ValueError, "not a Windows PE"):
            self.build()

    def test_mixed_architecture_is_rejected(self):
        self.write_pe(self.root / "core/otter-client.exe", machine=0xAA64)
        with self.assertRaisesRegex(ValueError, "architecture must be x64"):
            self.build()

    def test_output_is_never_overwritten(self):
        archive = self.build()
        before = archive.read_bytes()
        with self.assertRaisesRegex(ValueError, "already exists"):
            self.build()
        self.assertEqual(archive.read_bytes(), before)

    def test_missing_legal_mapping_is_rejected(self):
        self.base["bundle"]["resources"] = {}
        self.save_config()
        with self.assertRaisesRegex(ValueError, "missing legal"):
            self.build()

    def test_case_insensitive_collision_is_rejected(self):
        self.windows["bundle"]["resources"]["../docs/release-materials/NOTICE.txt"] = "MIHOMO.EXE"
        self.save_config()
        with self.assertRaisesRegex(ValueError, "duplicate"):
            self.build()

    def test_zip_traversal_and_runtime_data_destinations_are_rejected(self):
        for value in ("../escape.exe", "C:/escape.exe", "C:escape.exe", "/escape.exe", "data/private.exe", "portable.flag"):
            with self.subTest(value=value):
                self.windows["bundle"]["resources"]["../core/mihomo.exe"] = value
                self.save_config()
                with self.assertRaises(ValueError):
                    self.build()

    def test_external_resource_and_production_debug_configuration_fail(self):
        self.windows["bundle"]["resources"]["../../outside.exe"] = "outside.exe"
        self.save_config()
        with self.assertRaisesRegex(ValueError, "external resource"):
            self.build()
        self.windows["bundle"]["resources"].pop("../../outside.exe")
        self.base["app"]["windows"] = [{"additionalBrowserArgs": "--remote-debugging-port=9412"}]
        self.save_config()
        with self.assertRaisesRegex(ValueError, "production configuration"):
            self.build()


class InstallerHookTests(unittest.TestCase):
    def test_hooks_compile_with_real_nsis_without_running_installer(self):
        import os
        import shutil
        import subprocess
        compiler = os.environ.get("OTTO_MAKENSIS") or shutil.which("makensis")
        if not compiler and os.environ.get("LOCALAPPDATA"):
            cached = sorted((Path(os.environ["LOCALAPPDATA"]) / "tauri").glob("NSIS-*/makensis.exe"))
            compiler = str(cached[-1]) if cached else None
        if not compiler:
            self.skipTest("makensis unavailable; set OTTO_MAKENSIS to compile the hooks")
        hook = Path(__file__).resolve().parent.parent / "src-tauri/windows/installer-hooks.nsh"
        with tempfile.TemporaryDirectory(prefix="OTTO NSIS spaces ") as temporary:
            root = Path(temporary)
            harness = root / "hook-compile.nsi"
            source = chr(10).join([
                'Unicode true',
                '!include "MUI2.nsh"',
                '!include "FileFunc.nsh"',
                '!include "LogicLib.nsh"',
                '!define PRODUCTNAME "OTTO"',
                '!define UNINSTKEY "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\${PRODUCTNAME}"',
                f'!include "{hook}"',
                'Var CmdLineInstallDir',
                'Name "OTTO hook compilation only"',
                'RequestExecutionLevel user',
                f'OutFile "{root / "never-run.exe"}"',
                'InstallDir "placeholder\\OTTO"',
                '!insertmacro MUI_PAGE_DIRECTORY',
                '!insertmacro MUI_PAGE_INSTFILES',
                '!insertmacro NSIS_HOOK_PREFINISHPAGE',
                '!insertmacro MUI_PAGE_FINISH',
                '!insertmacro MUI_LANGUAGE "English"',
                'Section "Compile test"',
                '  !insertmacro NSIS_HOOK_PREINSTALL',
                'SectionEnd',
            ])
            harness.write_text(source, encoding="utf-8")
            result = subprocess.run([compiler, "/V2", "/NOCD", str(harness)],
                                    capture_output=True, text=True, timeout=60)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertTrue((root / "never-run.exe").is_file())

    def test_bundle_config_actually_wires_the_hooks(self):
        # Tauri 只编译 bundle.windows.nsis.installerHooks 指向的文件；
        # 少了这一项，钩子就是死代码（1.6.2/1.6.3 的安装器曾因此完全没生效）。
        project = Path(__file__).resolve().parent.parent
        config = json.loads((project / "src-tauri/tauri.conf.json").read_text(encoding="utf-8"))
        nsis = config["bundle"]["windows"]["nsis"]
        self.assertEqual(nsis.get("installerHooks"), "windows/installer-hooks.nsh")
        self.assertTrue((project / "src-tauri" / nsis["installerHooks"]).is_file())
        hooks = (project / "src-tauri/windows/installer-hooks.nsh").read_text(encoding="utf-8")
        self.assertEqual(nsis.get("template"), "windows/installer.nsi")
        self.assertTrue((project / "src-tauri" / nsis["template"]).is_file())
        for needle in ("Function OttoStopRunningApp", "NSIS_HOOK_PREUNINSTALL", "NSIS_HOOK_PREINSTALL"):
            self.assertIn(needle, hooks)

    def test_uninstall_hook_compiles_into_an_uninstaller(self):
        import os
        import shutil
        import subprocess
        compiler = os.environ.get("OTTO_MAKENSIS") or shutil.which("makensis")
        if not compiler and os.environ.get("LOCALAPPDATA"):
            cached = sorted((Path(os.environ["LOCALAPPDATA"]) / "tauri").glob("NSIS-*/makensis.exe"))
            compiler = str(cached[-1]) if cached else None
        if not compiler:
            self.skipTest("makensis unavailable; set OTTO_MAKENSIS to compile the hooks")
        hook = Path(__file__).resolve().parent.parent / "src-tauri/windows/installer-hooks.nsh"
        with tempfile.TemporaryDirectory(prefix="OTTO NSIS uninstall ") as temporary:
            root = Path(temporary)
            harness = root / "hook-uninstall.nsi"
            source = chr(10).join([
                'Unicode true',
                '!include "MUI2.nsh"',
                '!include "FileFunc.nsh"',
                '!include "LogicLib.nsh"',
                '!define PRODUCTNAME "OTTO"',
                '!define UNINSTKEY "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\${PRODUCTNAME}"',
                f'!include "{hook}"',
                'Var CmdLineInstallDir',
                'Name "OTTO hook compilation only"',
                'RequestExecutionLevel user',
                f'OutFile "{root / "never-run-uninstall.exe"}"',
                'InstallDir "placeholder\\OTTO"',
                '!insertmacro MUI_PAGE_INSTFILES',
                '!insertmacro MUI_LANGUAGE "English"',
                '!insertmacro NSIS_HOOK_PREFINISHPAGE',
                'Section "Compile test"',
                '  SetOutPath "$INSTDIR"',
                '  WriteUninstaller "$INSTDIR\\uninstall.exe"',
                'SectionEnd',
                'Section "Uninstall"',
                '  !insertmacro NSIS_HOOK_PREUNINSTALL',
                'SectionEnd',
            ])
            harness.write_text(source, encoding="utf-8")
            result = subprocess.run([compiler, "/V2", "/NOCD", str(harness)],
                                    capture_output=True, text=True, timeout=60)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertTrue((root / "never-run-uninstall.exe").is_file())


    def test_stop_hook_kills_install_dir_children_and_drops_stale_registration(self):
        # 孤儿 otter-client.exe / mihomo.exe 会锁住安装目录里的 exe,
        # 安装器就会报"无法打开要写入的文件";上次安装中断时残留的卸载登记
        # 又会让"已安装"页的卸载必然得到"无法卸载"。
        hooks = (Path(__file__).resolve().parent.parent / "src-tauri/windows/installer-hooks.nsh").read_text(encoding="utf-8")
        self.assertTrue((Path(__file__).resolve().parent.parent / "src-tauri/windows/stop-processes.ps1").is_file())
        self.assertNotIn("taskkill /IM", hooks)
        self.assertIn('DeleteRegKey SHCTX "${UNINSTKEY}"', hooks)
        self.assertIn("Call un.OttoStopRunningApp", hooks)
        self.assertNotIn("taskkill /IM mihomo.exe", hooks)


if __name__ == "__main__":
    unittest.main()
