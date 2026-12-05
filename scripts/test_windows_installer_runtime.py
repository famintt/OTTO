"""Run isolated Windows NSIS regressions; never run an OTTO release installer.

Usage: python scripts/test_windows_installer_runtime.py -v
Set OTTO_MAKENSIS if makensis is not on PATH or in Tauri's local NSIS cache.
Only UUID-owned temporary files, HKCU keys and harmless fixture processes are used.
The legacy reproduction includes its path-based CIM sweep, never its name-based
taskkill calls. Windows jobs bound every fixture process and its descendants.
"""
from __future__ import annotations

import configparser
import ctypes
from ctypes import wintypes
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import time
import unittest
import uuid


REPOSITORY = Path(__file__).resolve().parent.parent
HOOK = REPOSITORY / "src-tauri/windows/installer-hooks.nsh"
INSTALLER = REPOSITORY / "src-tauri/windows/installer.nsi"
REINSTALL = REPOSITORY / "src-tauri/windows/reinstall.nsh"


def process_exit_time(process):
    kernel = ctypes.WinDLL("kernel32", use_last_error=True)
    kernel.GetProcessTimes.argtypes = [
        wintypes.HANDLE,
        ctypes.POINTER(wintypes.FILETIME),
        ctypes.POINTER(wintypes.FILETIME),
        ctypes.POINTER(wintypes.FILETIME),
        ctypes.POINTER(wintypes.FILETIME),
    ]
    kernel.GetProcessTimes.restype = wintypes.BOOL
    creation = wintypes.FILETIME()
    exit_time = wintypes.FILETIME()
    kernel_time = wintypes.FILETIME()
    user_time = wintypes.FILETIME()
    if not kernel.GetProcessTimes(
        wintypes.HANDLE(process._handle),
        ctypes.byref(creation),
        ctypes.byref(exit_time),
        ctypes.byref(kernel_time),
        ctypes.byref(user_time),
    ):
        raise ctypes.WinError(ctypes.get_last_error())
    return (exit_time.dwHighDateTime << 32) | exit_time.dwLowDateTime


def nsis_literal(value):
    return str(value).replace(chr(36), chr(36) * 2).replace(chr(34), chr(36) + chr(92) + chr(34))


def find_makensis():
    configured = os.environ.get("OTTO_MAKENSIS")
    if configured:
        return Path(configured) if Path(configured).is_file() else None
    installed = shutil.which("makensis")
    if installed:
        return Path(installed)
    cache = Path(os.environ.get("LOCALAPPDATA", "")) / "tauri"
    candidates = sorted(cache.glob("NSIS-*/makensis.exe"))
    return candidates[-1] if candidates else None


class IO_COUNTERS(ctypes.Structure):
    _fields_ = [(name, ctypes.c_ulonglong) for name in (
        "ReadOperationCount", "WriteOperationCount", "OtherOperationCount",
        "ReadTransferCount", "WriteTransferCount", "OtherTransferCount")]


class BASIC_LIMITS(ctypes.Structure):
    _fields_ = [
        ("PerProcessUserTimeLimit", ctypes.c_longlong),
        ("PerJobUserTimeLimit", ctypes.c_longlong),
        ("LimitFlags", wintypes.DWORD),
        ("MinimumWorkingSetSize", ctypes.c_size_t),
        ("MaximumWorkingSetSize", ctypes.c_size_t),
        ("ActiveProcessLimit", wintypes.DWORD),
        ("Affinity", ctypes.c_size_t),
        ("PriorityClass", wintypes.DWORD),
        ("SchedulingClass", wintypes.DWORD),
    ]


class EXTENDED_LIMITS(ctypes.Structure):
    _fields_ = [
        ("BasicLimitInformation", BASIC_LIMITS),
        ("IoInfo", IO_COUNTERS),
        ("ProcessMemoryLimit", ctypes.c_size_t),
        ("JobMemoryLimit", ctypes.c_size_t),
        ("PeakProcessMemoryUsed", ctypes.c_size_t),
        ("PeakJobMemoryUsed", ctypes.c_size_t),
    ]


class OwnedProcess:
    """One fixture and all descendants, killed on job close even after failure."""

    def __init__(self, args, *, env, cwd):
        self.kernel = ctypes.WinDLL("kernel32", use_last_error=True)
        self.kernel.CreateJobObjectW.argtypes = [ctypes.c_void_p, wintypes.LPCWSTR]
        self.kernel.CreateJobObjectW.restype = wintypes.HANDLE
        self.kernel.SetInformationJobObject.argtypes = [
            wintypes.HANDLE, ctypes.c_int, ctypes.c_void_p, wintypes.DWORD]
        self.kernel.SetInformationJobObject.restype = wintypes.BOOL
        self.kernel.AssignProcessToJobObject.argtypes = [wintypes.HANDLE, wintypes.HANDLE]
        self.kernel.AssignProcessToJobObject.restype = wintypes.BOOL
        self.kernel.CloseHandle.argtypes = [wintypes.HANDLE]
        self.kernel.CloseHandle.restype = wintypes.BOOL
        self.job = self.kernel.CreateJobObjectW(None, None)
        if not self.job:
            raise ctypes.WinError(ctypes.get_last_error())
        limits = EXTENDED_LIMITS()
        limits.BasicLimitInformation.LimitFlags = 0x2000  # KILL_ON_JOB_CLOSE
        if not self.kernel.SetInformationJobObject(self.job, 9, ctypes.byref(limits), ctypes.sizeof(limits)):
            self.close()
            raise ctypes.WinError(ctypes.get_last_error())
        args = list(map(str, args))
        # NSIS consumes the entire raw final argument for /D= and _?=. Python
        # list2cmdline would quote that whole argument and change NSIS parsing.
        if args[-1].startswith(("/D=", "_?=")):
            command_line = subprocess.list2cmdline(args[:-1]) + " " + args[-1]
        else:
            command_line = subprocess.list2cmdline(args)
        self.process = subprocess.Popen(
            command_line, executable=args[0], cwd=cwd, env=env,
            stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
            creationflags=subprocess.CREATE_NO_WINDOW | 0x4)  # CREATE_SUSPENDED
        if not self.kernel.AssignProcessToJobObject(self.job, wintypes.HANDLE(self.process._handle)):
            error = ctypes.get_last_error()
            self.process.terminate()
            self.process.wait(timeout=10)
            self.close()
            raise ctypes.WinError(error)
        # Popen closes the initial thread handle; resume by the owned process
        # handle only after the entire descendant tree is bound to its job.
        ntdll = ctypes.WinDLL("ntdll")
        ntdll.NtResumeProcess.argtypes = [wintypes.HANDLE]
        ntdll.NtResumeProcess.restype = wintypes.LONG
        status = ntdll.NtResumeProcess(wintypes.HANDLE(self.process._handle))
        if status != 0:
            self.close()
            raise OSError(f"NtResumeProcess failed: {status:#x}")

    def close(self):
        if self.job:
            self.kernel.TerminateJobObject.argtypes = [wintypes.HANDLE, wintypes.UINT]
            self.kernel.TerminateJobObject.restype = wintypes.BOOL
            self.kernel.QueryInformationJobObject.argtypes = [
                wintypes.HANDLE, ctypes.c_int, ctypes.c_void_p, wintypes.DWORD, ctypes.c_void_p]
            self.kernel.QueryInformationJobObject.restype = wintypes.BOOL
            if hasattr(self, "process"):
                self.kernel.TerminateJobObject(self.job, 99)
                self.process.wait(timeout=10)
                deadline = time.monotonic() + 10
                accounting = ctypes.create_string_buffer(48)
                while time.monotonic() < deadline:
                    if not self.kernel.QueryInformationJobObject(self.job, 1, accounting, 48, None):
                        raise ctypes.WinError(ctypes.get_last_error())
                    # JOBOBJECT_BASIC_ACCOUNTING_INFORMATION.ActiveProcesses.
                    if ctypes.c_ulong.from_buffer(accounting, 40).value == 0:
                        break
                    time.sleep(0.05)
                else:
                    raise TimeoutError("fixture job descendants did not exit")
            self.kernel.CloseHandle(self.job)
            self.job = None


@unittest.skipUnless(sys.platform == "win32", "requires Windows NSIS runtime")
class WindowsInstallerRuntimeTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.compiler = find_makensis()
        if not cls.compiler:
            raise unittest.SkipTest("makensis unavailable; set OTTO_MAKENSIS")
        cls.shared = tempfile.TemporaryDirectory(prefix="OTTO NSIS runtime build spaces ")
        cls.addClassCleanup(cls.shared.cleanup)
        cls.build = Path(cls.shared.name)
        cls.sleeper = cls.build / "harmless-sleeper.exe"
        cls.compile_source(cls.build / "sleeper.nsi", r'''
Unicode true
Name "OTTO harmless regression sleeper"
RequestExecutionLevel user
SilentInstall silent
OutFile "@OUT@"
Function .onInit
  Sleep 250
FunctionEnd
Section
  loop:
    Sleep 200
    Goto loop
SectionEnd
'''.replace("@OUT@", nsis_literal(cls.sleeper)))
        page = REINSTALL.read_text(encoding="utf-8-sig")
        match = re.search(r"(?ms)^Function PageLeaveReinstall\r?\n.*?^FunctionEnd\b", page)
        if not match:
            raise AssertionError("production PageLeaveReinstall function not found")
        # Compile the exact production function, including its radio-state read.
        # Other page functions need Tauri's semver plugin, irrelevant to leaving it.
        cls.page_leave = match.group(0)

    @classmethod
    def compile_source(cls, source, text):
        # makensis otherwise guesses the local ANSI code page for non-ASCII source.
        source.write_text(text, encoding="utf-8-sig")
        result = subprocess.run(
            [str(cls.compiler), "/V2", "/NOCD", str(source)],
            capture_output=True, text=True, errors="replace", timeout=60)
        if result.returncode:
            raise AssertionError(f"NSIS compilation failed ({result.returncode}):\n{result.stdout}\n{result.stderr}")

    def setUp(self):
        import winreg
        self.winreg = winreg
        self.token = uuid.uuid4().hex
        self.temporary = tempfile.TemporaryDirectory(prefix="OTTO NSIS runtime owned spaces ")
        self.addCleanup(self.temporary.cleanup)
        self.root = Path(self.temporary.name)
        self.processes = []
        self.addCleanup(self.close_processes)
        self.registry = rf"Software\OTTOInstallerRuntimeTests-{self.token}"
        self.addCleanup(self.remove_registry)
        self.env = os.environ.copy()
        # The real production log and NSIS plugin extraction stay in our fixture.
        self.env["TEMP"] = self.env["TMP"] = str(self.root / "Private NSIS temp")
        Path(self.env["TEMP"]).mkdir()
        self.old = self.root / "[previous] O'TTO install with spaces"
        self.old.mkdir()
        (self.old / f".owned-{self.token}").touch()
        self.results = self.root / "results.ini"

    def close_processes(self):
        for owned in reversed(self.processes):
            owned.close()

    def remove_registry(self):
        # These are the only keys any fixture creates; no OTTO registration is used.
        for suffix in (r"\Product", r"\Uninstall", ""):
            try:
                self.winreg.DeleteKeyEx(self.winreg.HKEY_CURRENT_USER, self.registry + suffix,
                                        self.winreg.KEY_WOW64_32KEY, 0)
            except FileNotFoundError:
                pass

    def spawn(self, executable, *arguments):
        self.assertTrue(Path(executable).resolve().is_relative_to(self.root.resolve()), executable)
        owned = OwnedProcess([executable, *arguments], env=self.env, cwd=self.root)
        self.processes.append(owned)
        return owned.process

    def run_fixture(self, executable, *arguments, expected=0):
        process = self.spawn(executable, *arguments)
        try:
            code = process.wait(timeout=35)
        except subprocess.TimeoutExpired:
            self.fail(f"fixture PID {process.pid} timed out: {Path(executable).name}")
        if expected is not None:
            self.assertEqual(code, expected, f"fixture {Path(executable).name}, exit={code}")
        return process

    def wait_for(self, predicate, message, timeout=12):
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            if predicate():
                return
            time.sleep(0.05)
        self.fail(message)

    def read_ini(self, path=None):
        raw = (path or self.results).read_bytes()
        text = raw.decode("utf-16") if raw.startswith((b"\xff\xfe", b"\xfe\xff")) else raw.decode("utf-8-sig")
        parser = configparser.ConfigParser(interpolation=None)
        parser.read_string(text)
        return parser

    def prepare_legacy(self):
        # This script reproduces ONLY the old installation-path CIM sweep.
        # The owner token prevents accidentally using any real install directory.
        cleanup = self.root / "legacy-path-cleanup.ps1"
        cleanup.write_text(r'''
param([string]$InstallDir, [string]$OwnerToken)
$ErrorActionPreference = 'Stop'
$root = [IO.Path]::GetFullPath($InstallDir).TrimEnd([char]'\') + '\'
if (-not (Test-Path -LiteralPath (Join-Path $InstallDir ('.owned-' + $OwnerToken)))) {
    throw 'Not a test-owned fixture directory'
}
$targets = @(Get-CimInstance Win32_Process | Where-Object {
    $_.ExecutablePath -and $_.ExecutablePath.StartsWith($root, [StringComparison]::OrdinalIgnoreCase)
})
@{ helper_pid = $PID; targets = @($targets | Select-Object ProcessId, ExecutablePath) } |
    ConvertTo-Json -Depth 4 | Set-Content -LiteralPath (Join-Path $InstallDir 'legacy-targets.json') -Encoding UTF8
foreach ($target in $targets) {
    $result = Invoke-CimMethod -InputObject $target -MethodName Terminate
    if ($result.ReturnValue -ne 0) { throw "Fixture termination failed: $($result.ReturnValue)" }
}
Set-Content -LiteralPath (Join-Path $InstallDir 'legacy-sweep-finished.txt') -Value 'finished'
''', encoding="utf-8-sig")
        builder = self.root / "legacy-builder.exe"
        source = r'''
Unicode true
!include "LogicLib.nsh"
!include "FileFunc.nsh"
Name "OTTO isolated legacy reproduction"
RequestExecutionLevel user
SilentInstall silent
SilentUnInstall silent
OutFile "@OUT@"
Var FixtureUpdate
Function .onInit
  Sleep 250
  StrCpy $INSTDIR "@OLD@"
  IfFileExists "$INSTDIR\.owned-@TOKEN@" +3
    SetErrorLevel 90
    Quit
FunctionEnd
Function un.onInit
  Sleep 250
  IfFileExists "$INSTDIR\.owned-@TOKEN@" +3
    SetErrorLevel 90
    Quit
  StrCpy $FixtureUpdate 0
  ${un.GetParameters} $0
  ClearErrors
  ${un.GetOptions} $0 "/UPDATE" $1
  ${IfNot} ${Errors}
    StrCpy $FixtureUpdate 1
  ${EndIf}
FunctionEnd
Section
  WriteUninstaller "$INSTDIR\uninstall.exe"
SectionEnd
Section "Uninstall"
  WriteINIStr "$INSTDIR\trace.ini" "uninstall" "started" "1"
  WriteINIStr "$INSTDIR\trace.ini" "uninstall" "exe" "$EXEPATH"
  WriteINIStr "$INSTDIR\trace.ini" "uninstall" "update" "$FixtureUpdate"
  WriteINIStr "$INSTDIR\trace.ini" "uninstall" "cmdline" "$CMDLINE"
  WriteINIStr "$INSTDIR\trace.ini" "uninstall" "instdir" "$INSTDIR"
  System::Call 'kernel32::GetCommandLineW() w .r0'
  WriteINIStr "$INSTDIR\trace.ini" "uninstall" "raw_cmdline" "$0"
  System::Call 'kernel32::GetCurrentProcessId() i .r0'
  WriteINIStr "$INSTDIR\trace.ini" "uninstall" "pid" "$0"
  nsExec::ExecToStack '"$SYSDIR\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -NonInteractive -ExecutionPolicy Bypass -File "@CLEANUP@" -InstallDir "$INSTDIR" -OwnerToken "@TOKEN@"'
  Pop $0
  Pop $1
  WriteINIStr "$INSTDIR\trace.ini" "uninstall" "cleanup_exit" "$0"
  Delete "$INSTDIR\OTTO.exe"
  Delete "$INSTDIR\managed.dll"
  Delete "$INSTDIR\uninstall.exe"
  ${If} $FixtureUpdate != 1
    Delete "$INSTDIR\data\settings.json"
  ${EndIf}
  WriteINIStr "$INSTDIR\trace.ini" "uninstall" "completed" "1"
  SetErrorLevel 0
SectionEnd
'''
        for key, value in {"@OUT@": builder, "@TOKEN@": self.token, "@CLEANUP@": cleanup,
                           "@OLD@": self.old}.items():
            source = source.replace(key, nsis_literal(value))
        self.compile_source(self.root / "legacy-builder.nsi", source)
        self.run_fixture(builder, "/S")
        self.assertTrue((self.old / "uninstall.exe").is_file(), "legacy fixture was not created")
        (self.old / "OTTO.exe").write_text("managed application fixture", encoding="utf-8")
        (self.old / "managed.dll").write_text("managed resource fixture", encoding="utf-8")
        (self.old / "unrelated-user-file.txt").write_text("keep sentinel", encoding="utf-8")
        (self.old / "data").mkdir()
        (self.old / "data/settings.json").write_text('{"keep":"user data"}', encoding="utf-8")

    def adapter(self, body, *, extra="", uninstall="", hook=HOOK):
        executable = self.root / "production-hook-adapter.exe"
        source = r'''
Unicode true
!include "MUI2.nsh"
!include "FileFunc.nsh"
!include "LogicLib.nsh"
!include "nsDialogs.nsh"
!include "StrFunc.nsh"
${StrCase}
${StrLoc}
${StrRep}
!define PRODUCTNAME "OTTO runtime fixture"
!define UNINSTKEY "@REG@\Uninstall"
!define MANUPRODUCTKEY "@REG@\Product"
!define MAINBINARYNAME "OTTO"
!include "@HOOK@"
Var CmdLineInstallDir
Var ReinstallFirstOption
Var ReinstallSelection
Var WixUninstallKey
Var UpdateMode
Var VersionCompareResult
Var UninstallCommand
Var UninstallExitCode
Var PreviousInstallDir
Name "OTTO isolated production hook adapter"
RequestExecutionLevel user
SilentInstall silent
SilentUnInstall silent
OutFile "@OUT@"
!insertmacro NSIS_HOOK_PREFINISHPAGE
LangString unableToUninstall 1033 "Fixture previous uninstall failed"
Function .onInit
  Sleep 250
  SetShellVarContext current
  SetRegView 32
FunctionEnd
@EXTRA@
Section
@BODY@
SectionEnd
@UNINSTALL@
'''
        substitutions = {"@REG@": nsis_literal(self.registry), "@HOOK@": nsis_literal(hook),
                         "@OUT@": nsis_literal(executable), "@BODY@": body,
                         "@EXTRA@": extra, "@UNINSTALL@": uninstall}
        for key, value in substitutions.items():
            source = source.replace(key, value)
        self.compile_source(self.root / "production-hook-adapter.nsi", source)
        return executable

    def assert_completed_legacy(self, *, original_removed):
        trace = self.read_ini(self.old / "trace.ini")["uninstall"]
        self.assertEqual(trace["started"], "1")
        self.assertEqual(trace["completed"], "1")
        self.assertEqual(trace["cleanup_exit"], "0")
        self.assertEqual(trace["update"], "1", "/UPDATE must preserve application data")
        # NSIS removes _?= from $CMDLINE after parsing it; inspect Win32 raw
        # command line and the resulting install directory independently.
        self.assertIn(f"_?={self.old}", trace["raw_cmdline"])
        self.assertEqual(trace["instdir"], str(self.old))
        self.assertFalse(Path(trace["exe"]).is_relative_to(self.old))
        targets = json.loads((self.old / "legacy-targets.json").read_text(encoding="utf-8-sig"))["targets"]
        self.assertEqual(targets, [], "copied uninstaller must execute outside the old directory")
        self.assertFalse((self.old / "OTTO.exe").exists())
        self.assertFalse((self.old / "managed.dll").exists())
        self.assertEqual((self.old / "unrelated-user-file.txt").read_text(), "keep sentinel")
        self.assertEqual((self.old / "data/settings.json").read_text(), '{"keep":"user data"}')
        if original_removed:
            self.assertFalse((self.old / "uninstall.exe").exists())
        self.assertFalse(Path(trace["exe"]).exists(), "temporary uninstaller copy must be deleted")

    def test_legacy_in_place_cim_sweep_terminates_itself_before_deletion(self):
        self.prepare_legacy()
        process = self.run_fixture(self.old / "uninstall.exe", "/S", "/UPDATE",
                                   f"_?={self.old}", expected=None)
        self.wait_for(lambda: (self.old / "legacy-sweep-finished.txt").exists(), "legacy CIM helper did not finish")
        trace = self.read_ini(self.old / "trace.ini")["uninstall"]
        evidence = json.loads((self.old / "legacy-targets.json").read_text(encoding="utf-8-sig"))
        self.assertIn(process.pid, [target["ProcessId"] for target in evidence["targets"]])
        self.assertEqual(Path(trace["exe"]), self.old / "uninstall.exe")
        self.assertEqual(int(trace["pid"]), process.pid)
        self.assertNotIn("completed", trace, "legacy hook must not reach subsequent deletion")
        self.assertTrue((self.old / "OTTO.exe").exists())
        self.assertTrue((self.old / "managed.dll").exists())
        # Win32_Process.Terminate defaults Reason to zero: even this aborted
        # uninstall returns 0, so completion and remaining-payload checks matter.
        self.assertEqual(process.returncode, 0)

    def test_production_previous_uninstaller_helper_completes_legacy_uninstall(self):
        self.prepare_legacy()
        body = r'''
  StrCpy $OttoPreviousDir "@OLD@"
  Call OttoRunPreviousUninstaller
  StrCpy $0 0
  ${If} ${Errors}
    StrCpy $0 1
  ${EndIf}
  WriteINIStr "@RESULT@" "result" "error" "$0"
  WriteINIStr "@RESULT@" "result" "exit" "$OttoMigrationExitCode"
  WriteINIStr "@RESULT@" "result" "launch_failed" "$OttoUninstallFailed"
'''.replace("@OLD@", nsis_literal(self.old)).replace("@RESULT@", nsis_literal(self.results))
        self.run_fixture(self.adapter(body), "/S")
        self.assertEqual(dict(self.read_ini()["result"]), {"error": "0", "exit": "0", "launch_failed": "0"})
        self.assert_completed_legacy(original_removed=True)

    def run_page_leave(self, *, version_compare, first_checked, fallback=False, same_directory=False):
        self.prepare_legacy()
        destination = self.old if same_directory else self.root / "chosen new install with spaces"
        destination.mkdir(exist_ok=True)
        if fallback:
            registry_body = r'''  WriteRegStr SHCTX "${UNINSTKEY}" "InstallLocation" "$\"@OLD@$\"" '''
        else:
            registry_body = r'''  WriteRegStr SHCTX "${MANUPRODUCTKEY}" "" "@OLD@" '''
        body = r'''
  StrCpy $INSTDIR "@DEST@"
  StrCpy $WixUninstallKey ""
  StrCpy $UpdateMode 0
  StrCpy $VersionCompareResult @VERSION@
@REGISTRY@
  ; A real hidden Win32 radio lets the unchanged ${NSD_GetState} read BM_GETCHECK.
  System::Call 'user32::CreateWindowExW(i 0, w "BUTTON", w "owned fixture radio", i 0x80000009, i 0, i 0, i 1, i 1, p 0, p 0, p 0, p 0) p .r0'
  ${If} $0 == 0
    SetErrorLevel 91
    Quit
  ${EndIf}
  StrCpy $ReinstallFirstOption $0
  SendMessage $ReinstallFirstOption ${BM_SETCHECK} @CHECKED@ 0
  Call PageLeaveReinstall
  System::Call 'user32::DestroyWindow(p $ReinstallFirstOption)'
  WriteINIStr "@RESULT@" "result" "continued" "1"
  WriteINIStr "@RESULT@" "result" "old" "$PreviousInstallDir"
  WriteINIStr "@RESULT@" "result" "new" "$INSTDIR"
  FileOpen $0 "$INSTDIR\new-install-marker.txt" w
  FileWrite $0 "new installation continued"
  FileClose $0
'''
        for key, value in {"@REGISTRY@": registry_body, "@OLD@": nsis_literal(self.old),
                           "@DEST@": nsis_literal(destination), "@RESULT@": nsis_literal(self.results),
                           "@VERSION@": str(version_compare), "@CHECKED@": str(int(first_checked))}.items():
            body = body.replace(key, value)
        self.run_fixture(self.adapter(body, extra=self.page_leave), "/S")
        self.assertEqual(self.read_ini()["result"]["continued"], "1")
        self.assertEqual(self.read_ini()["result"]["new"], str(destination))
        self.assertTrue((destination / "new-install-marker.txt").is_file())

    def test_actual_page_leave_upgrade_uninstall_radio_removes_old_directory_payload(self):
        self.run_page_leave(version_compare=1, first_checked=True)
        self.assertEqual(self.read_ini()["result"]["old"], str(self.old))
        self.assert_completed_legacy(original_removed=True)

    def test_actual_page_leave_upgrade_uninstall_then_reinstall_same_directory(self):
        self.run_page_leave(version_compare=1, first_checked=True, same_directory=True)
        self.assert_completed_legacy(original_removed=True)

    def test_actual_page_leave_same_version_uninstall_and_quoted_registry_fallback(self):
        self.run_page_leave(version_compare=0, first_checked=False, fallback=True)
        self.assertEqual(self.read_ini()["result"]["old"], str(self.old))
        self.assert_completed_legacy(original_removed=True)

    def test_actual_page_leave_upgrade_keep_radio_does_not_uninstall(self):
        self.run_page_leave(version_compare=1, first_checked=False)
        self.assertFalse((self.old / "trace.ini").exists())
        self.assertTrue((self.old / "OTTO.exe").exists())
        self.assertTrue((self.old / "uninstall.exe").exists())

    def preuninstall(self, *, caller_name="uninstall.exe", force_cleanup_failure=False):
        uninstaller = self.old / caller_name
        body = r'  WriteUninstaller "@UNINSTALLER@"'.replace("@UNINSTALLER@", nsis_literal(uninstaller))
        section = r'''
Function un.onInit
  Sleep 250
FunctionEnd
Section "Uninstall"
  WriteINIStr "@RESULT@" "result" "before" "1"
  !insertmacro NSIS_HOOK_PREUNINSTALL
  WriteINIStr "@RESULT@" "result" "after" "1"
  WriteINIStr "@RESULT@" "result" "exe" "$EXEPATH"
  SetErrorLevel 0
SectionEnd
'''.replace("@RESULT@", nsis_literal(self.results))
        hook = HOOK
        if force_cleanup_failure:
            # Inject only the embedded resource; all NSIS error/abort logic below
            # comes from the production hook, without mocking nsExec or its exit.
            failure_helper = self.root / "owned-failure-helper.ps1"
            reached = str(self.root / "failure-helper-reached.txt").replace("'", "''")
            failure_helper.write_text(
                f"Set-Content -LiteralPath '{reached}' -Value 'reached'\nexit 37\n", encoding="utf-8-sig")
            hook = self.root / "hook-with-owned-failure-resource.nsh"
            original = HOOK.read_text(encoding="utf-8-sig")
            directive = r'!define OTTO_PROCESS_HELPER "${__FILEDIR__}\stop-processes.ps1"'
            self.assertEqual(original.count(directive), 1)
            hook.write_text(original.replace(directive,
                            f'!define OTTO_PROCESS_HELPER "{nsis_literal(failure_helper)}"'), encoding="utf-8")
        self.run_fixture(self.adapter(body, uninstall=section, hook=hook), "/S")
        self.assertTrue(uninstaller.is_file())
        return uninstaller

    def start_sleeper(self, directory, name):
        directory.mkdir(parents=True, exist_ok=True)
        executable = directory / name
        shutil.copy2(self.sleeper, executable)
        process = self.spawn(executable, "/S")
        time.sleep(0.3)
        self.assertIsNone(process.poll(), f"harmless fixture {name} exited early")
        return process

    def test_production_preuninstall_in_place_survives_and_scopes_cleanup(self):
        uninstaller = self.preuninstall()
        targets = [self.start_sleeper(self.old / "managed nested cores", name)
                   for name in ("OTTO.exe", "otter-client.exe", "mihomo.exe")]
        survivors = [
            self.start_sleeper(self.root / "outside installation", "OTTO.exe"),
            self.start_sleeper(Path(str(self.old) + "-sibling"), "mihomo.exe"),
            self.start_sleeper(self.old / "user files", "unrelated.exe"),
        ]
        self.run_fixture(uninstaller, "/S", f"_?={self.old}")
        for target in targets:
            self.wait_for(lambda target=target: target.poll() is not None, f"owned core PID {target.pid} survived")
        for survivor in survivors:
            self.assertIsNone(survivor.poll(), f"out-of-scope PID {survivor.pid} was stopped")
        result = self.read_ini()["result"]
        self.assertEqual(result["before"], "1")
        self.assertEqual(result["after"], "1")
        self.assertEqual(Path(result["exe"]), uninstaller)

    def test_production_preuninstall_aborts_when_helper_returns_failure(self):
        uninstaller = self.preuninstall(force_cleanup_failure=True)
        self.run_fixture(uninstaller, "/S", f"_?={self.old}", expected=1)
        result = self.read_ini()["result"]
        self.assertEqual(result["before"], "1")
        self.assertTrue((self.root / "failure-helper-reached.txt").is_file())
        self.assertNotIn("after", result, "failed cleanup must stop before file deletion")

    def test_production_preuninstall_excludes_even_a_whitelisted_caller(self):
        uninstaller = self.preuninstall(caller_name="OTTO.exe")
        target = self.start_sleeper(self.old / "nested", "mihomo.exe")
        self.run_fixture(uninstaller, "/S", f"_?={self.old}")
        self.wait_for(lambda: target.poll() is not None, "owned core survived")
        self.assertEqual(self.read_ini()["result"]["after"], "1")
        self.assertEqual(Path(self.read_ini()["result"]["exe"]), uninstaller)

    def test_production_previous_helper_blocks_setup_inside_old_directory(self):
        self.prepare_legacy()
        for trailing_separator in (False, True):
            with self.subTest(trailing_separator=trailing_separator):
                previous = str(self.old) + (chr(92) if trailing_separator else "")
                body = r'''
  StrCpy $OttoPreviousDir "@OLD@"
  Call OttoRunPreviousUninstaller
  StrCpy $0 0
  ${If} ${Errors}
    StrCpy $0 1
  ${EndIf}
  WriteINIStr "@RESULT@" "result" "error" "$0"
  WriteINIStr "@RESULT@" "result" "exit" "$OttoMigrationExitCode"
  WriteINIStr "@RESULT@" "result" "launch_failed" "$OttoUninstallFailed"
'''.replace("@OLD@", nsis_literal(previous)).replace("@RESULT@", nsis_literal(self.results))
                setup = self.old / "fixture-setup.exe"
                shutil.copy2(self.adapter(body), setup)
                self.run_fixture(setup, "/S")
                self.assertEqual(dict(self.read_ini()["result"]),
                                 {"error": "1", "exit": "-1", "launch_failed": "1"})
                self.assertFalse((self.old / "trace.ini").exists(), "legacy uninstaller must never launch")
                self.assertTrue((self.old / "OTTO.exe").is_file())
                self.assertTrue((self.old / "uninstall.exe").is_file())

    def test_production_previous_helper_reports_missing_uninstaller(self):
        body = r'''
  StrCpy $OttoPreviousDir "@OLD@"
  Call OttoRunPreviousUninstaller
  StrCpy $0 0
  ${If} ${Errors}
    StrCpy $0 1
  ${EndIf}
  WriteINIStr "@RESULT@" "result" "error" "$0"
  WriteINIStr "@RESULT@" "result" "exit" "$OttoMigrationExitCode"
  WriteINIStr "@RESULT@" "result" "launch_failed" "$OttoUninstallFailed"
'''.replace("@OLD@", nsis_literal(self.old)).replace("@RESULT@", nsis_literal(self.results))
        self.run_fixture(self.adapter(body), "/S")
        self.assertEqual(dict(self.read_ini()["result"]), {"error": "1", "exit": "-1", "launch_failed": "1"})

    def test_installer_template_uninstall_appdata_cleanup_and_update_guard(self):
        template = INSTALLER.read_text(encoding="utf-8-sig")
        self.assertEqual(template.count('RmDir /r "$APPDATA\\OTTO"'), 1)
        block_match = re.search(
            r"(?ms)^  \$\{If\} \$DeleteAppDataCheckboxState = 1\r?\n  \$\{AndIf\} \$UpdateMode <> 1\r?\n.*?^  \$\{EndIf\}",
            template,
        )
        self.assertIsNotNone(block_match, "Delete app data block not found in installer.nsi")
        block = block_match.group(0)
        for expected in (
            "SetShellVarContext current",
            'RmDir /r "$APPDATA\\OTTO"',
            'RmDir /r "$APPDATA\\${BUNDLEID}"',
            'RmDir /r "$LOCALAPPDATA\\${BUNDLEID}"',
        ):
            self.assertIn(expected, block)

        # Compile and run the exact extracted block against isolated fixture directories only.
        isolated_block = block.replace("$APPDATA", "$TestAppData").replace("$LOCALAPPDATA", "$TestLocalAppData")
        self.assertNotIn("$APPDATA", isolated_block)
        self.assertNotIn("$LOCALAPPDATA", isolated_block)

        uninit_fn = re.search(r"(?ms)^Function un\.onInit\r?\n.*?^FunctionEnd\b", template)
        self.assertIsNotNone(uninit_fn, "Function un.onInit not found in installer.nsi")
        uninit_match = re.search(
            r"(?ms)^  \$\{GetOptions\} \$CMDLINE \"/UPDATE\" \$UpdateMode\r?\n.*?^  \$\{EndIf\}\r?\n\r?\n  ; Delete app data.*?\$\{EndIf\}",
            uninit_fn.group(0),
        )
        self.assertIsNotNone(uninit_match, "un.onInit /UPDATE and /DELETEAPPDATA parsing not found")
        uninit_options = uninit_match.group(0)

        fake_appdata = self.root / "isolated-appdata"
        fake_localappdata = self.root / "isolated-localappdata"
        uninstaller = self.old / "appdata-uninstall.exe"
        builder = self.root / "appdata-uninstall-builder.exe"
        source = r'''
Unicode true
!include "FileFunc.nsh"
!include "LogicLib.nsh"
!define BUNDLEID "com.famintt.otto"
!define MANUKEY "@REG@"
!define MANUPRODUCTKEY "@REG@\Product"
Var UpdateMode
Var DeleteAppDataCheckboxState
Var TestAppData
Var TestLocalAppData
Name "OTTO isolated appdata uninstall fixture"
RequestExecutionLevel user
SilentInstall silent
SilentUnInstall silent
OutFile "@OUT@"
Function .onInit
  Sleep 150
  SetShellVarContext current
  SetRegView 32
FunctionEnd
Function un.onInit
  Sleep 150
  SetShellVarContext current
  SetRegView 32
  StrCpy $UpdateMode 0
  StrCpy $DeleteAppDataCheckboxState 0
  StrCpy $TestAppData "@APPDATA@"
  StrCpy $TestLocalAppData "@LOCALAPPDATA@"
@UNINIT_OPTIONS@
FunctionEnd
Section
  WriteUninstaller "@UNINSTALLER@"
SectionEnd
Section "Uninstall"
@BLOCK@
  SetErrorLevel 0
SectionEnd
'''
        for key, value in {
            "@REG@": nsis_literal(self.registry),
            "@OUT@": nsis_literal(builder),
            "@APPDATA@": nsis_literal(fake_appdata),
            "@LOCALAPPDATA@": nsis_literal(fake_localappdata),
            "@UNINSTALLER@": nsis_literal(uninstaller),
            "@UNINIT_OPTIONS@": uninit_options,
            "@BLOCK@": isolated_block,
        }.items():
            source = source.replace(key, value)
        self.compile_source(self.root / "appdata-uninstall-builder.nsi", source)
        self.run_fixture(builder, "/S")
        self.assertTrue(uninstaller.is_file())

        def seed_appdata():
            for base in (fake_appdata, fake_localappdata):
                if base.exists():
                    shutil.rmtree(base)
            (fake_appdata / "OTTO/work").mkdir(parents=True)
            (fake_appdata / "OTTO/state.json").write_text('{"profiles":[]}', encoding="utf-8")
            (fake_appdata / "OTTO/work/config.yaml").write_text("mixed-port: 7890\n", encoding="utf-8")
            (fake_appdata / "com.famintt.otto").mkdir(parents=True)
            (fake_appdata / "com.famintt.otto/marker.txt").write_text("bundle", encoding="utf-8")
            (fake_appdata / "OtherApp").mkdir(parents=True)
            (fake_appdata / "OtherApp/keep.txt").write_text("do not delete", encoding="utf-8")
            (fake_localappdata / "com.famintt.otto").mkdir(parents=True)
            (fake_localappdata / "com.famintt.otto/webview.txt").write_text("cache", encoding="utf-8")
            (fake_localappdata / "OtherApp").mkdir(parents=True)
            (fake_localappdata / "OtherApp/keep.txt").write_text("do not delete", encoding="utf-8")

        # 1. /UPDATE must NEVER delete $APPDATA\OTTO even if /DELETEAPPDATA is also supplied.
        seed_appdata()
        self.run_fixture(uninstaller, "/S", "/UPDATE", "/DELETEAPPDATA", f"_?={self.old}")
        self.assertTrue((fake_appdata / "OTTO/state.json").is_file())
        self.assertTrue((fake_appdata / "OTTO/work/config.yaml").is_file())
        self.assertTrue((fake_appdata / "com.famintt.otto/marker.txt").is_file())
        self.assertTrue((fake_localappdata / "com.famintt.otto/webview.txt").is_file())

        # 2. Normal uninstall without /DELETEAPPDATA must preserve all app data.
        seed_appdata()
        self.run_fixture(uninstaller, "/S", f"_?={self.old}")
        self.assertTrue((fake_appdata / "OTTO/state.json").is_file())
        self.assertTrue((fake_appdata / "com.famintt.otto/marker.txt").is_file())
        self.assertTrue((fake_localappdata / "com.famintt.otto/webview.txt").is_file())

        # 3. Full uninstall with /DELETEAPPDATA (and not /UPDATE) removes OTTO + bundle dirs only.
        seed_appdata()
        self.run_fixture(uninstaller, "/S", "/DELETEAPPDATA", f"_?={self.old}")
        self.assertFalse((fake_appdata / "OTTO").exists())
        self.assertFalse((fake_appdata / "com.famintt.otto").exists())
        self.assertFalse((fake_localappdata / "com.famintt.otto").exists())
        self.assertEqual((fake_appdata / "OtherApp/keep.txt").read_text(encoding="utf-8"), "do not delete")
        self.assertEqual((fake_localappdata / "OtherApp/keep.txt").read_text(encoding="utf-8"), "do not delete")

    def test_production_preuninstall_stops_otto_before_mihomo_and_otter(self):
        uninstaller = self.preuninstall()
        # Spawn in reverse order so OTTO.exe has a higher PID than mihomo.exe and otter-client.exe.
        otter = self.start_sleeper(self.old / "cores", "otter-client.exe")
        mihomo = self.start_sleeper(self.old / "cores", "mihomo.exe")
        otto = self.start_sleeper(self.old, "OTTO.exe")
        survivors = [
            self.start_sleeper(self.root / "outside installation", "OTTO.exe"),
            self.start_sleeper(self.old / "user files", "unrelated.exe"),
        ]
        self.run_fixture(uninstaller, "/S", f"_?={self.old}")
        for target in (otto, mihomo, otter):
            self.wait_for(lambda target=target: target.poll() is not None, f"owned PID {target.pid} survived")
        for survivor in survivors:
            self.assertIsNone(survivor.poll(), f"out-of-scope PID {survivor.pid} was stopped")
        otto_exit = process_exit_time(otto)
        mihomo_exit = process_exit_time(mihomo)
        otter_exit = process_exit_time(otter)
        self.assertLess(otto_exit, mihomo_exit, "OTTO.exe must be stopped before mihomo.exe")
        self.assertLess(mihomo_exit, otter_exit, "mihomo.exe must be stopped before otter-client.exe")
        self.assertEqual(self.read_ini()["result"]["after"], "1")

    def test_production_preuninstall_stops_watchdog_otto_without_respawning_mihomo(self):
        uninstaller = self.preuninstall()
        trace = self.root / "watchdog-trace.ini"
        child_exe = self.old / "mihomo.exe"
        watchdog_exe = self.old / "OTTO.exe"
        self.compile_source(self.root / "watchdog-child.nsi", r'''
Unicode true
Name "OTTO harmless watchdog child fixture"
RequestExecutionLevel user
SilentInstall silent
OutFile "@OUT@"
Function .onInit
  Sleep 100
FunctionEnd
Section
  WriteINIStr "@TRACE@" "child" "started" "1"
  loop:
    Sleep 200
    Goto loop
SectionEnd
'''.replace("@OUT@", nsis_literal(child_exe)).replace("@TRACE@", nsis_literal(trace)))
        self.compile_source(self.root / "watchdog-otto.nsi", r'''
Unicode true
Name "OTTO harmless watchdog parent fixture"
RequestExecutionLevel user
SilentInstall silent
OutFile "@OUT@"
Function .onInit
  Sleep 100
FunctionEnd
Section
  StrCpy $R0 0
  watchdog_loop:
    IntOp $R0 $R0 + 1
    WriteINIStr "@TRACE@" "watchdog" "launches" "$R0"
    ExecWait `"@CHILD@" /S`
    WriteINIStr "@TRACE@" "watchdog" "respawned" "1"
    Goto watchdog_loop
SectionEnd
'''.replace("@OUT@", nsis_literal(watchdog_exe))
           .replace("@TRACE@", nsis_literal(trace))
           .replace("@CHILD@", nsis_literal(child_exe)))
        watchdog = self.spawn(watchdog_exe, "/S")
        self.wait_for(
            lambda: trace.is_file()
            and self.read_ini(trace).get("watchdog", "launches", fallback="") == "1"
            and self.read_ini(trace).get("child", "started", fallback="") == "1",
            "watchdog OTTO.exe and child mihomo.exe did not start",
        )
        time.sleep(0.2)
        self.run_fixture(uninstaller, "/S", f"_?={self.old}")
        self.wait_for(lambda: watchdog.poll() is not None, "watchdog OTTO.exe survived")
        parsed = self.read_ini(trace)
        self.assertEqual(parsed["watchdog"]["launches"], "1")
        self.assertNotIn("respawned", parsed["watchdog"], "OTTO.exe watchdog respawned mihomo.exe mid-cleanup")
        self.assertEqual(self.read_ini()["result"]["after"], "1")

    def test_actual_page_leave_reports_silent_previous_uninstall_exit_code_1(self):
        builder = self.root / "failing-previous-builder.exe"
        source = r'''
Unicode true
Name "OTTO failing silent previous uninstaller fixture"
RequestExecutionLevel user
SilentInstall silent
SilentUnInstall silent
OutFile "@OUT@"
Function .onInit
  Sleep 150
  StrCpy $INSTDIR "@OLD@"
FunctionEnd
Function un.onInit
  Sleep 150
FunctionEnd
Section
  WriteUninstaller "$INSTDIR\uninstall.exe"
SectionEnd
Section "Uninstall"
  SetErrorLevel 1
  Abort
SectionEnd
'''.replace("@OUT@", nsis_literal(builder)).replace("@OLD@", nsis_literal(self.old))
        self.compile_source(self.root / "failing-previous-builder.nsi", source)
        self.run_fixture(builder, "/S")
        (self.old / "OTTO.exe").write_text("previous main binary", encoding="utf-8")

        destination = self.root / "chosen new install"
        destination.mkdir()
        body = r'''
  StrCpy $INSTDIR "@DEST@"
  StrCpy $WixUninstallKey ""
  StrCpy $UpdateMode 0
  StrCpy $VersionCompareResult 1
  WriteRegStr SHCTX "${MANUPRODUCTKEY}" "" "@OLD@"
  System::Call 'user32::CreateWindowExW(i 0, w "BUTTON", w "owned fixture radio", i 0x80000009, i 0, i 0, i 1, i 1, p 0, p 0, p 0, p 0) p .r0'
  ${If} $0 == 0
    SetErrorLevel 91
    Quit
  ${EndIf}
  StrCpy $ReinstallFirstOption $0
  SendMessage $ReinstallFirstOption ${BM_SETCHECK} 1 0
  Call PageLeaveReinstall
  System::Call 'user32::DestroyWindow(p $ReinstallFirstOption)'
  WriteINIStr "@RESULT@" "result" "continued" "1"
'''
        for key, value in {
            "@OLD@": nsis_literal(self.old),
            "@DEST@": nsis_literal(destination),
            "@RESULT@": nsis_literal(self.results),
        }.items():
            body = body.replace(key, value)
        self.run_fixture(self.adapter(body, extra=self.page_leave), "/S", expected=2)
        self.assertFalse(self.results.exists(), "PageLeaveReinstall must abort on silent exit code 1")
        self.assertTrue((self.old / "OTTO.exe").is_file())
        log_path = Path(self.env["TEMP"]) / "OTTO-install.log"
        log_text = log_path.read_text(encoding="utf-8", errors="replace")
        self.assertIn("stage=PREVIOUS-UNINSTALL exit=1 launch-error=0", log_text)
        self.assertIn("stage=REINSTALL-FAILED exit=1 remaining-main=1", log_text)

    def test_actual_page_leave_preserves_interactive_cancel_semantics(self):
        reinstall_text = REINSTALL.read_text(encoding="utf-8-sig")
        self.assertIn('${If} $WixUninstallKey != ""\n      ${AndIf} $UninstallExitCode = 1602', reinstall_text)
        (self.old / "OTTO.exe").write_text("previous main binary", encoding="utf-8")

        for silent_flag, expect_failure_log in ((0, False), (1, True)):
            with self.subTest(silent_flag=silent_flag):
                log_path = Path(self.env["TEMP"]) / "OTTO-install.log"
                if log_path.exists():
                    log_path.unlink()
                executable = self.root / f"page-leave-cancel-{silent_flag}.exe"
                source = r'''
Unicode true
!include "MUI2.nsh"
!include "FileFunc.nsh"
!include "LogicLib.nsh"
!include "nsDialogs.nsh"
!include "StrFunc.nsh"
${StrCase}
${StrLoc}
${StrRep}
!define PRODUCTNAME "OTTO runtime fixture"
!define UNINSTKEY "@REG@\Uninstall"
!define MANUPRODUCTKEY "@REG@\Product"
!define MAINBINARYNAME "OTTO"
Var OttoInstallDirInitialized
Var OttoPreviousDir
Var OttoMigrationExitCode
Var OttoUninstallFailed
Var OttoPreviousUninstallSilent
Var CmdLineInstallDir
Var ReinstallFirstOption
Var ReinstallSelection
Var WixUninstallKey
Var UpdateMode
Var VersionCompareResult
Var UninstallCommand
Var UninstallExitCode
Var PreviousInstallDir
Name "OTTO isolated page leave cancel fixture"
RequestExecutionLevel user
SilentInstall silent
OutFile "@OUT@"
Function .onInit
  Sleep 150
  SetShellVarContext current
  SetRegView 32
FunctionEnd
Function OttoLogStage
  Push $0
  FileOpen $0 "$TEMP\OTTO-install.log" a
  FileSeek $0 0 END
  FileWrite $0 "stage=$R9 dir=[$INSTDIR] prev=[$OttoPreviousDir]$\r$\n"
  FileClose $0
  Pop $0
FunctionEnd
Function OttoRunPreviousUninstaller
  StrCpy $OttoPreviousUninstallSilent @SILENT_FLAG@
  StrCpy $OttoMigrationExitCode 1
  ClearErrors
FunctionEnd
@PAGE_LEAVE@
Section
  StrCpy $INSTDIR "@DEST@"
  StrCpy $WixUninstallKey ""
  StrCpy $UpdateMode 0
  StrCpy $VersionCompareResult 1
  WriteRegStr SHCTX "${MANUPRODUCTKEY}" "" "@OLD@"
  System::Call 'user32::CreateWindowExW(i 0, w "BUTTON", w "owned fixture radio", i 0x80000009, i 0, i 0, i 1, i 1, p 0, p 0, p 0, p 0) p .r0'
  ${If} $0 == 0
    SetErrorLevel 91
    Quit
  ${EndIf}
  StrCpy $ReinstallFirstOption $0
  SendMessage $ReinstallFirstOption ${BM_SETCHECK} 1 0
  Call PageLeaveReinstall
  System::Call 'user32::DestroyWindow(p $ReinstallFirstOption)'
  WriteINIStr "@RESULT@" "result" "continued" "1"
SectionEnd
'''
                for key, value in {
                    "@REG@": nsis_literal(self.registry),
                    "@OUT@": nsis_literal(executable),
                    "@SILENT_FLAG@": str(silent_flag),
                    "@PAGE_LEAVE@": self.page_leave,
                    "@DEST@": nsis_literal(self.root / "dest"),
                    "@OLD@": nsis_literal(self.old),
                    "@RESULT@": nsis_literal(self.results),
                }.items():
                    source = source.replace(key, value)
                self.compile_source(self.root / f"page-leave-cancel-{silent_flag}.nsi", source)
                self.run_fixture(executable, "/S", expected=2)
                self.assertFalse(self.results.exists())
                log_text = log_path.read_text(encoding="utf-8", errors="replace") if log_path.exists() else ""
                if expect_failure_log:
                    self.assertIn("stage=REINSTALL-FAILED exit=1 remaining-main=1", log_text)
                else:
                    self.assertNotIn("REINSTALL-FAILED", log_text)


if __name__ == "__main__":
    unittest.main()
