"""Continuously drive one explicitly requested OTTO NSIS GUI, with JSON evidence.

Run this script from a managed parent process. It starts only the requested setup
or the uninstaller registered under HKCU's exact OTTO uninstall key. It never
launches OTTO, reads application/source/configuration files, or manages app/core
processes. Prepare the capture directory under release-candidate beforehand.
"""

from __future__ import annotations

import argparse
import ctypes
from ctypes import wintypes as w
import importlib
import json
import ntpath
import os
from pathlib import Path
import re
import subprocess
import sys
import time
from typing import Callable

UNINSTALL_KEY = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\OTTO"
POLL_SECONDS = 0.2
MESSAGE_TIMEOUT_MS = 150
PAGE_TIMEOUT_SECONDS = 90
INSTALL_TIMEOUT_SECONDS = 360
EXIT_TIMEOUT_SECONDS = 30
BM_GETCHECK = 0x00F0
BM_CLICK = 0x00F5
WM_COMMAND = 0x0111
BN_CLICKED = 0
WM_GETTEXT = 0x000D
WM_GETTEXTLENGTH = 0x000E
GWL_STYLE = -16
GW_OWNER = 4
BS_CHECKBOXES = {2, 3, 5, 6}
BS_RADIOS = {4, 9}


class DriverFailure(RuntimeError):
    """A missing page, unsafe UI state, modal dialog, or unsuccessful process."""


class UiBusy(DriverFailure):
    """A bounded message timed out while the installer was performing work."""


def normal(text: str) -> str:
    return re.sub(r"\s+", " ", text.replace("&", "")).strip().casefold()


def matches(text: str, pattern: str) -> bool:
    return bool(re.search(pattern, normal(text), re.IGNORECASE))


def absolute_windows_path(value: str, *, exe: bool = False) -> str:
    value = value.strip()
    if not value or any(char in value for char in '\x00\r\n"'):
        raise DriverFailure("expected an absolute Windows path without quotes/control characters")
    drive, tail = ntpath.splitdrive(value)
    if not drive or not tail.startswith(("\\", "/")) or not ntpath.isabs(value):
        raise DriverFailure("expected an absolute Windows path: " + value)
    if any(part == ".." for part in re.split(r"[\\/]", tail)):
        raise DriverFailure("parent path segments are not accepted")
    value = ntpath.normpath(value)
    if exe and ntpath.splitext(value)[1].casefold() != ".exe":
        raise DriverFailure("requested executable must have an .exe extension")
    return value


def registered_path(value: object, *, exe: bool = False) -> str:
    if not isinstance(value, str):
        raise DriverFailure("HKCU OTTO path metadata is not a string")
    value = value.strip()
    if value.startswith('"') and value.endswith('"'):
        value = value[1:-1]
    return absolute_windows_path(value, exe=exe)


def same_path(left: str, right: str) -> bool:
    return ntpath.normcase(ntpath.normpath(left)) == ntpath.normcase(ntpath.normpath(right))


def uninstall_command(executable: str, install_dir: str) -> str:
    r"""NSIS consumes everything after the FINAL raw _?= as its install path.

    A subprocess argument list would quote _?=C:\... when it contains spaces.
    That breaks NSIS's no-respawn special argument. Do not quote that argument,
    append switches, or use the registry's potentially silent command line.
    """
    executable = absolute_windows_path(executable, exe=True)
    install_dir = absolute_windows_path(install_dir)
    if not same_path(ntpath.dirname(executable), install_dir):
        raise DriverFailure("registered uninstaller is outside the registered OTTO directory")
    return subprocess.list2cmdline([executable]) + " _?=" + install_dir


def read_registration(*, required: bool = True) -> dict:
    """Read only the exact OTTO uninstall metadata in HKCU (both registry views)."""
    import winreg

    registrations = []
    for view in (winreg.KEY_WOW64_64KEY, winreg.KEY_WOW64_32KEY):
        try:
            key = winreg.OpenKey(winreg.HKEY_CURRENT_USER, UNINSTALL_KEY, 0,
                                 winreg.KEY_QUERY_VALUE | view)
        except FileNotFoundError:
            continue
        with key:
            values = {}
            for name in ("DisplayName", "DisplayVersion", "InstallLocation", "UninstallString"):
                try:
                    values[name] = winreg.QueryValueEx(key, name)[0]
                except FileNotFoundError:
                    pass
        if values.get("DisplayName") not in (None, "OTTO"):
            raise DriverFailure("HKCU OTTO registration has an unexpected display name")
        if not values.get("UninstallString"):
            raise DriverFailure("HKCU OTTO registration has no uninstaller")
        # Accept a quoted executable only, never trailing registry command switches.
        executable = registered_path(values["UninstallString"], exe=True)
        if ntpath.basename(executable).casefold() != "uninstall.exe":
            raise DriverFailure("HKCU OTTO metadata does not identify an NSIS uninstall.exe")
        directory = registered_path(values.get("InstallLocation") or ntpath.dirname(executable))
        uninstall_command(executable, directory)  # Validate the directory/executable pairing.
        registrations.append({"key": "HKCU\\" + UNINSTALL_KEY, "view": view,
                              "version": values.get("DisplayVersion"),
                              "directory": directory, "uninstaller": executable})
    if not registrations:
        if required:
            raise DriverFailure("HKCU OTTO installation metadata was not found")
        return {"key": "HKCU\\" + UNINSTALL_KEY, "version": None,
                "directory": None, "uninstaller": None}
    first = registrations[0]
    if any(not same_path(row["directory"], first["directory"]) or
           not same_path(row["uninstaller"], first["uninstaller"])
           for row in registrations[1:]):
        raise DriverFailure("HKCU OTTO registry views identify different installations")
    return first


def capture_prefix(value: str) -> Path:
    candidate = Path(absolute_windows_path(value)).resolve()
    root = (Path(__file__).resolve().parents[1] / "release-candidate").resolve()
    try:
        candidate.relative_to(root)
    except ValueError as exc:
        raise DriverFailure("capture prefix must be under this repository's release-candidate") from exc
    if candidate == root or not candidate.name or not candidate.parent.is_dir():
        raise DriverFailure("capture prefix needs a filename and an existing parent directory")
    return candidate


def is_button(row: dict, types: set[int] | None = None) -> bool:
    return row["cls"].casefold() == "button" and (types is None or row["button_type"] in types)


def uninstall_first(row: dict) -> bool:
    return is_button(row, BS_RADIOS) and matches(
        row["text"], r"uninstall.*before.*install|(?:安装|安裝).{0,8}(?:前|之前).*卸[载載]|先.*卸[载載]")


def add_reinstall(row: dict) -> bool:
    return is_button(row, BS_RADIOS) and matches(
        row["text"], r"add.*reinstall|(?:添加|新增|增加|加入).*重新安[装裝]|重新安[装裝].*(?:组件|元件)")


def run_otto(row: dict) -> bool:
    return is_button(row, BS_CHECKBOXES) and "otto" in normal(row["text"]) and matches(
        row["text"], r"\brun\b|\blaunch\b|\bstart\b|运行|運行|启动|啟動|执行|執行")


def delete_data(row: dict) -> bool:
    return is_button(row, BS_CHECKBOXES) and matches(
        row["text"], r"delete.*(?:app|application|user).*data|(?:删除|刪除|清除).*(?:数据|資料|资料)")


def nav_kind(text: str) -> str | None:
    patterns = (("finish", r"\bfinish\b|完成"),
                ("uninstall", r"\buninstall\b|卸[载載]|解除安[装裝]"),
                ("install", r"\binstall\b|安[装裝]"),
                ("next", r"\bnext\b|下一[步頁页]"),
                ("close", r"\bclose\b|关[闭閉]|關閉"))
    return next((kind for kind, pattern in patterns if matches(text, pattern)), None)


def page_kind(window: dict, mode: str) -> str:
    controls = window["controls"]
    content = "\n".join(row["text"] for row in controls if row["cls"].casefold() != "button")
    if mode == "setup" and any(run_otto(row) for row in controls):
        return "finish"
    if mode == "uninstall" and any(delete_data(row) for row in controls):
        return "uninstall-confirm"
    if any(uninstall_first(row) or add_reinstall(row) for row in controls):
        return "existing-install"
    if any(row["cls"].casefold() == "msctls_progress32" for row in controls):
        return "installing" if mode == "setup" else "uninstalling"
    if mode == "setup" and matches(content, r"welcome|欢迎|歡迎"):
        return "welcome"
    if mode == "setup" and any(row["cls"].casefold() == "edit" and
                                ntpath.isabs(row["text"].strip()) for row in controls):
        return "directory"
    if mode == "setup" and matches(content, r"start menu|开始菜单|開始[功菜]單"):
        return "start-menu"
    return "unknown"


class GuiDriver:
    def __init__(self, ui, args: argparse.Namespace, prefix: Path, registration: dict):
        self.ui = ui
        self.u = ui.u
        self.args = args
        self.prefix = prefix
        self.registration = registration
        self.mode = "setup" if args.setup else "uninstall"
        self.phase = "initializing"
        self.process: subprocess.Popen | None = None
        self.main_hwnd: int | None = None
        self.sequence = 0
        self.last_state = None
        self.last_windows: list[dict] = []
        self.last_heartbeat = time.monotonic()
        self._declare_apis()

    @property
    def pid(self) -> int | None:
        return self.process.pid if self.process else None

    def emit(self, event: str, observed_windows: list[dict] | None = None, **fields) -> None:
        windows = self.last_windows if observed_windows is None else observed_windows
        texts = [row["text"] for window in windows for row in [window, *window["controls"]]
                 if row["text"]]
        payload = {"event": event, "phase": self.phase, "pid": self.pid,
                   "visible_texts": texts, "choice": None, "path": None,
                   "screenshots": [], **fields}
        print(json.dumps(payload, ensure_ascii=False), flush=True)

    def _declare_apis(self) -> None:
        self.u.SendMessageTimeoutW.argtypes = [w.HWND, w.UINT, w.WPARAM, w.LPARAM,
                                              w.UINT, w.UINT, ctypes.POINTER(ctypes.c_size_t)]
        self.u.SendMessageTimeoutW.restype = w.LPARAM
        self.u.GetWindow.argtypes = [w.HWND, w.UINT]
        self.u.GetWindow.restype = w.HWND
        self.u.GetParent.argtypes = [w.HWND]
        self.u.GetParent.restype = w.HWND
        self.get_style = getattr(self.u, "GetWindowLongPtrW", self.u.GetWindowLongW)
        self.get_style.argtypes = [w.HWND, ctypes.c_int]
        self.get_style.restype = ctypes.c_ssize_t

    def _send(self, hwnd: int, message: int, wp: int = 0, lp: int = 0) -> int:
        result = ctypes.c_size_t()
        if not self.u.SendMessageTimeoutW(hwnd, message, wp, lp, 0x0002,
                                          MESSAGE_TIMEOUT_MS, ctypes.byref(result)):
            raise UiBusy("installer control did not respond within the bounded UI timeout")
        return result.value

    def _control(self, hwnd: int) -> dict:
        # Avoid info()'s unbounded cross-process SendMessageW for button state.
        cls = ctypes.create_unicode_buffer(256)
        self.u.GetClassNameW(hwnd, cls, len(cls))
        rect = w.RECT()
        self.u.GetWindowRect(hwnd, ctypes.byref(rect))
        value = self.ui.text(hwnd)
        if cls.value.casefold() == "edit":
            length = min(self._send(hwnd, WM_GETTEXTLENGTH), 32767)
            buffer = ctypes.create_unicode_buffer(length + 1)
            self._send(hwnd, WM_GETTEXT, len(buffer), ctypes.addressof(buffer))
            value = buffer.value
        button = cls.value.casefold() == "button"
        return {"hwnd": int(hwnd), "pid": self.ui.pidof(hwnd), "cls": cls.value,
                "id": self.u.GetDlgCtrlID(hwnd), "text": value,
                "enabled": bool(self.u.IsWindowEnabled(hwnd)),
                "button_type": self.get_style(hwnd, GWL_STYLE) & 0xF if button else None,
                "checked": self._send(hwnd, BM_GETCHECK) if button else None,
                "rect": [rect.left, rect.top, rect.right, rect.bottom]}

    def windows(self) -> list[dict]:
        rows, failures = [], []

        @self.ui.CB
        def visit(hwnd, _):
            if self.ui.pidof(hwnd) != self.pid or not self.u.IsWindowVisible(hwnd):
                return True
            try:
                row = self._control(hwnd)
                row["owner"] = int(self.u.GetWindow(hwnd, GW_OWNER) or 0)
                row["controls"] = []

                @self.ui.CB
                def child(handle, _):
                    if self.ui.pidof(handle) == self.pid and self.u.IsWindowVisible(handle):
                        try:
                            row["controls"].append(self._control(handle))
                        except Exception as exc:
                            failures.append(exc)
                    return True

                self.u.EnumChildWindows(hwnd, child, 0)
                rows.append(row)
            except Exception as exc:
                failures.append(exc)
            return True

        if not self.u.EnumWindows(visit, 0):
            raise DriverFailure("could not enumerate installer windows")
        self.last_windows = rows
        if failures:
            error = UiBusy if all(isinstance(exc, UiBusy) for exc in failures) else DriverFailure
            raise error("; ".join(dict.fromkeys(str(exc) for exc in failures)))
        return rows

    @staticmethod
    def navigation(window: dict) -> dict | None:
        return next((row for row in window["controls"]
                     if row["id"] == 1 and is_button(row) and nav_kind(row["text"])), None)

    def capture(self, phase: str, windows: list[dict] | None = None, **fields) -> list[str]:
        self.phase = phase
        windows = self.windows() if windows is None else windows
        from PIL import ImageGrab

        paths = []
        for index, window in enumerate(windows, 1):
            hwnd = window["hwnd"]
            if not self.u.IsWindow(hwnd) or not self.u.IsWindowVisible(hwnd) or \
                    self.ui.pidof(hwnd) != self.pid:
                continue
            self.sequence += 1
            destination = str(self.prefix) + f"-{self.sequence:03d}-{phase}-{index}.png"
            # Capture the owned HWND itself, even when another app is foreground.
            # Never substitute a screen grab or crop using desktop coordinates.
            try:
                with ImageGrab.grab(window=hwnd) as image:
                    if image.width <= 0 or image.height <= 0:
                        raise DriverFailure("HWND screenshot has no image content")
                    image.save(destination)
            except TypeError as exc:
                raise DriverFailure("HWND capture requires Pillow ImageGrab.grab(window=hwnd) support") from exc
            paths.append(destination)
        if windows and not paths:
            raise DriverFailure("installer windows disappeared before screenshots could be captured")
        self.emit("capture", windows, screenshots=paths, windows=windows,
                  capture_method="Pillow.ImageGrab.grab(window=hwnd)", **fields)
        return paths

    def observe(self, *, permit_exit: bool = False) -> dict | None:
        returncode = self.process.poll()
        if returncode is not None and not permit_exit:
            raise DriverFailure(f"installer PID exited before expected finish (exit {returncode})")
        windows = self.windows()
        candidates = [window for window in windows if self.navigation(window) and not window["owner"]]
        main = next((window for window in candidates if window["hwnd"] == self.main_hwnd), None)
        if main is None and len(candidates) == 1:
            main = candidates[0]
            self.main_hwnd = main["hwnd"]
        # After the verified final click, NSIS destroys controls before its top-level
        # HWND disappears. A dying main HWND is not a newly opened modal dialog.
        dialogs = [window for window in windows if window is not main and
                   not (permit_exit and window["hwnd"] == self.main_hwnd and not window["owner"]) and
                   (window["owner"] or window["cls"] == "#32770" or
                    any(is_button(row) for row in window["controls"]))]
        if dialogs or len(candidates) > 1 or (main and not main["enabled"] and not permit_exit):
            self.capture("unexpected-modal", windows)
            raise DriverFailure("unexpected installer/modal dialog; no confirmation button was clicked")
        state = json.dumps(windows, ensure_ascii=False, sort_keys=True)
        if state != self.last_state:
            self.last_state = state
            self.emit("ui", windows, windows=windows)
        if main:
            errors = [row["text"] for row in main["controls"]
                      if row["cls"].casefold() == "static" and matches(
                          row["text"], r"\berror\b|\bfailed\b|\bfailure\b|\baborted\b|错误|錯誤|失败|失敗|已中止")]
            if errors:
                self.capture("installer-error", windows, errors=errors)
                raise DriverFailure("installer reported failure: " + " | ".join(errors))
        return main

    def wait(self, phase: str, predicate: Callable[[dict], bool],
             timeout: float = PAGE_TIMEOUT_SECONDS) -> dict:
        self.phase = phase
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            try:
                main = self.observe()
            except UiBusy:
                main = None
            if main and predicate(main):
                return main
            if time.monotonic() - self.last_heartbeat >= 15:
                self.last_heartbeat = time.monotonic()
                self.emit("waiting", remaining_seconds=round(deadline - time.monotonic(), 1))
            time.sleep(POLL_SECONDS)
        self.capture("timeout-" + phase, self.last_windows)
        raise DriverFailure("timed out waiting for " + phase)

    def wait_page(self, phase: str) -> dict:
        return self.wait(phase, lambda window: page_kind(window, self.mode) == phase)

    def click(self, phase: str, select: Callable[[dict], bool], *, choice: str,
              guard: Callable[[dict], bool] | None = None) -> None:
        # Re-enumerate immediately before every action; never reuse page control handles.
        self.phase = phase
        main = self.observe()
        if not main or page_kind(main, self.mode) != phase:
            raise DriverFailure("page changed before action: " + phase)
        if guard is not None and not guard(main):
            raise DriverFailure("required unchecked safety option changed before " + choice)
        controls = [row for row in main["controls"] if select(row)]
        if len(controls) != 1:
            raise DriverFailure("expected exactly one matching control for " + choice)
        row = controls[0]
        hwnd = row["hwnd"]
        if not is_button(row) or not row["enabled"] or not self.u.IsWindow(hwnd) or \
                not self.u.IsWindowVisible(hwnd) or not self.u.IsWindowEnabled(hwnd) or \
                self.ui.pidof(hwnd) != self.pid or self.u.GetDlgCtrlID(hwnd) != row["id"]:
            raise DriverFailure("action target is no longer an enabled visible installer button")
        if row["id"] == 1 and nav_kind(row["text"]) is not None:
            parent = main["hwnd"]
            if not self.u.IsWindow(parent) or not self.u.IsWindowVisible(parent) or \
                    not self.u.IsWindowEnabled(parent) or self.ui.pidof(parent) != self.pid or \
                    int(self.u.GetParent(hwnd) or 0) != parent:
                raise DriverFailure("navigation button is no longer a child of the owned installer main HWND")
            self.emit("click", choice=choice, target=row, notification="WM_COMMAND/BN_CLICKED",
                      parent_hwnd=parent)
            command = (row["id"] & 0xFFFF) | (BN_CLICKED << 16)
            posted = self.u.PostMessageW(parent, WM_COMMAND, command, hwnd)
        else:
            # Checkbox/radio BM_CLICK retains native state changes and callbacks.
            # set_checked() subsequently verifies the fresh requested checked state.
            self.emit("click", choice=choice, target=row, notification="BM_CLICK")
            posted = self.u.PostMessageW(hwnd, BM_CLICK, 0, 0)
        if not posted:
            raise ctypes.WinError(ctypes.get_last_error())

    def advance(self, phase: str, kinds: set[str], *, require_run_unchecked: bool = False,
                require_data_unchecked: bool = False) -> None:
        def safety(window):
            selector = run_otto if require_run_unchecked else delete_data
            options = [row for row in window["controls"] if selector(row)]
            return len(options) == 1 and options[0]["checked"] == 0
        guard = safety if require_run_unchecked or require_data_unchecked else None
        self.click(phase, lambda row: row["id"] == 1 and nav_kind(row["text"]) in kinds,
                   choice="advance-" + phase, guard=guard)

    def set_checked(self, phase: str, select: Callable[[dict], bool], checked: bool,
                    choice: str) -> dict:
        main = self.observe()
        controls = [row for row in main["controls"] if select(row)] if main else []
        if len(controls) != 1:
            raise DriverFailure("expected exactly one visible control for " + choice)
        target_state = int(checked)
        if controls[0]["checked"] != target_state:
            self.click(phase, select, choice=choice)
        def has_state(window):
            rows = [row for row in window["controls"] if select(row)]
            return page_kind(window, self.mode) == phase and len(rows) == 1 and \
                rows[0]["checked"] == target_state
        return self.wait(phase, has_state, timeout=10)

    def start(self) -> None:
        if self.args.setup:
            executable = absolute_windows_path(self.args.setup, exe=True)
            command = subprocess.list2cmdline([executable])
        else:
            executable = self.registration["uninstaller"]
            command = uninstall_command(executable, self.registration["directory"])
        self.emit("registration", metadata=self.registration, path=self.registration["directory"])
        self.process = subprocess.Popen(command, executable=executable, shell=False,
                                        creationflags=subprocess.CREATE_NEW_PROCESS_GROUP)
        self.phase = "spawned"
        self.emit("spawn", commandline=command, executable=executable,
                  path=self.registration["directory"])

    def wait_successful_exit(self) -> None:
        self.phase = "await-exit"
        deadline = time.monotonic() + EXIT_TIMEOUT_SECONDS
        while time.monotonic() < deadline:
            result = self.process.poll()
            if result is not None:
                self.emit("exit", exit_code=result)
                if result != 0:
                    raise DriverFailure(f"installer returned nonzero exit code {result}")
                self.phase = "complete"
                self.emit("success", exit_code=0, mode=self.mode)
                return
            try:
                self.observe(permit_exit=True)
            except UiBusy:
                pass
            time.sleep(POLL_SECONDS)
        self.capture("timeout-exit", self.last_windows)
        raise DriverFailure("installer did not exit after its verified final page")

    def installation_complete(self, window: dict) -> bool:
        button = self.navigation(window)
        texts = "\n".join(row["text"] for row in window["controls"]
                          if row["cls"].casefold() == "static")
        return bool(button and button["enabled"] and matches(
            texts, r"\bcomplet(?:e|ed)\b|successfully|安装完成|安裝完成|卸载完成|卸載完成|已.*完成|成功.*完成"))

    def setup(self) -> None:
        self.wait_page("welcome")
        self.capture("welcome")
        self.advance("welcome", {"next"})
        main = self.wait("existing-install", lambda window: page_kind(window, self.mode) in
                         {"existing-install", "directory"})
        if page_kind(main, self.mode) != "existing-install":
            if not self.args.allow_fresh_install or self.args.expect_upgrade:
                self.capture("missing-existing-install")
                raise DriverFailure("setup skipped the required existing-install page")
            self.capture("fresh-install", choice="explicitly-allowed-fresh-install")
        else:
            radios = [row for row in main["controls"] if uninstall_first(row)]
            if len(radios) == 1:
                choice, selector = "uninstall-first", uninstall_first
            elif any(add_reinstall(row) for row in main["controls"]):
                choice, selector = "same-version-add-reinstall", add_reinstall
                if self.args.expect_upgrade:
                    self.capture("existing-install", choice=choice)
                    raise DriverFailure("--expect-upgrade requires uninstall-first; same-version add/reinstall is different")
            else:
                self.capture("existing-install", choice="unrecognized")
                raise DriverFailure("existing-install page has no recognized safe installation choice")
            self.set_checked("existing-install", selector, True, choice)
            self.capture("existing-install", choice=choice)
            self.advance("existing-install", {"next", "install"})
        main = self.wait_page("directory")
        edits = [row for row in main["controls"] if row["cls"].casefold() == "edit" and
                 ntpath.isabs(row["text"].strip())]
        if len(edits) != 1 or (self.registration["directory"] and
                              not same_path(edits[0]["text"].strip(), self.registration["directory"])):
            self.capture("directory-mismatch", path=self.registration["directory"])
            raise DriverFailure("directory page does not preserve the registered OTTO install directory")
        self.capture("directory", path=edits[0]["text"].strip(),
                     choice="registered-directory" if self.registration["directory"] else "fresh-default-directory")
        self.advance("directory", {"next", "install"})
        main = self.wait("installing", lambda window: page_kind(window, self.mode) in
                         {"start-menu", "installing"})
        if page_kind(main, self.mode) == "start-menu":
            self.capture("start-menu", choice="default-start-menu")
            self.advance("start-menu", {"next", "install"})
            self.wait_page("installing")
        self.capture("installing")
        self.wait("installing", self.installation_complete, INSTALL_TIMEOUT_SECONDS)
        self.capture("installed")
        self.advance("installing", {"next", "finish"})
        self.wait_page("finish")
        self.set_checked("finish", run_otto, False, "Run OTTO unchecked")
        self.capture("finish", choice="Run OTTO unchecked")
        self.advance("finish", {"finish"}, require_run_unchecked=True)
        self.wait_successful_exit()

    def uninstall(self) -> None:
        self.wait_page("uninstall-confirm")
        self.set_checked("uninstall-confirm", delete_data, False, "delete-appdata unchecked")
        self.capture("uninstall-confirm", choice="delete-appdata unchecked",
                     path=self.registration["directory"])
        # A second fresh state check immediately precedes the destructive button.
        self.set_checked("uninstall-confirm", delete_data, False, "delete-appdata unchecked")
        self.advance("uninstall-confirm", {"uninstall"}, require_data_unchecked=True)
        self.wait_page("uninstalling")
        self.capture("uninstalling")
        self.wait("uninstalling", self.installation_complete, INSTALL_TIMEOUT_SECONDS)
        self.capture("uninstall-complete", choice="application-data retained")
        self.advance("uninstalling", {"close", "finish"})
        self.wait_successful_exit()

    def cleanup_failure(self) -> None:
        if self.process is None or self.process.poll() is not None:
            return
        # Popen's retained process handle identifies exactly our newly spawned PID.
        # Never enumerate/kill descendants, app/core names, process trees, or /IM.
        self.emit("cleanup", choice="terminate-own-installer-pid")
        self.process.terminate()
        try:
            self.process.wait(timeout=5)
        except subprocess.TimeoutExpired:
            self.process.kill()
            self.process.wait(timeout=5)
        self.emit("cleanup-exit", exit_code=self.process.returncode)


def parser() -> argparse.ArgumentParser:
    result = argparse.ArgumentParser(description=__doc__)
    mode = result.add_mutually_exclusive_group(required=True)
    mode.add_argument("--setup", metavar="ABSOLUTE_EXE", help="run this full GUI setup without flags")
    mode.add_argument("--uninstall-current", action="store_true", help="use HKCU OTTO uninstaller metadata")
    result.add_argument("--capture-prefix", required=True, metavar="ABSOLUTE_PREFIX",
                        help="PNG filename prefix under release-candidate; parent must already exist")
    result.add_argument("--expect-upgrade", action="store_true",
                        help="fail unless the existing-install page offers uninstall-first")
    result.add_argument("--allow-fresh-install", action="store_true",
                        help="explicitly allow missing HKCU metadata and no existing-install page")
    return result


def main(argv: list[str] | None = None) -> int:
    sys.stdout.reconfigure(encoding="utf-8", errors="backslashreplace")
    args = parser().parse_args(argv)
    driver = None
    try:
        if os.name != "nt":
            raise DriverFailure("this GUI driver requires Windows")
        if (args.expect_upgrade or args.allow_fresh_install) and not args.setup:
            raise DriverFailure("--expect-upgrade/--allow-fresh-install are only valid with --setup")
        if args.expect_upgrade and args.allow_fresh_install:
            raise DriverFailure("--expect-upgrade and --allow-fresh-install cannot be combined")
        prefix = capture_prefix(args.capture_prefix)
        if args.setup:
            absolute_windows_path(args.setup, exe=True)
        registration = read_registration(required=not args.allow_fresh_install)
        # Match GetWindowRect to Pillow physical pixels on scaled Windows displays.
        user32 = ctypes.WinDLL("user32", use_last_error=True)
        try:
            set_dpi = user32.SetProcessDpiAwarenessContext
            set_dpi.argtypes = [ctypes.c_void_p]
            set_dpi.restype = w.BOOL
            if not set_dpi(ctypes.c_void_p(-4)):
                user32.SetProcessDPIAware()
        except AttributeError:
            user32.SetProcessDPIAware()
        # Delay Windows/Pillow imports until after CLI parsing so --help is inert.
        sys.dont_write_bytecode = True
        ui = importlib.import_module("installer_ui_probe")
        driver = GuiDriver(ui, args, prefix, registration)
        driver.start()
        if args.setup:
            driver.setup()
        else:
            driver.uninstall()
        return 0
    except (Exception, KeyboardInterrupt) as exc:
        if driver:
            try:
                driver.capture("failure", driver.last_windows)
            except Exception as capture_error:
                driver.emit("capture-error", error=str(capture_error))
            driver.emit("failure", error=str(exc), error_type=type(exc).__name__)
            try:
                driver.cleanup_failure()
            except Exception as cleanup_error:
                driver.emit("cleanup-error", error=str(cleanup_error))
        else:
            print(json.dumps({"event": "failure", "phase": "validation", "pid": None,
                              "visible_texts": [], "choice": None, "path": None,
                              "screenshots": [], "error": str(exc),
                              "error_type": type(exc).__name__}, ensure_ascii=False), flush=True)
        return 1


if __name__ == "__main__":
    raise SystemExit(main())
