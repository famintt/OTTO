#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""OTTO —— otter:// 私有代理协议的 Windows 本地图形客户端。

后端调用官方 otter-client.exe(Release v0.2.6,已校验 SHA256),
本程序只做本地易用性封装:保存节点链接、导入配置、启动/停止、
可选接管 Windows 系统代理、显示状态与日志。
"""

import base64
import json
import os
import queue
import socket
import subprocess
import sys
import threading
import time
import tkinter as tk
from collections import deque
from pathlib import Path
from tkinter import filedialog, messagebox, ttk

CREATE_NO_WINDOW = 0x08000000
APP_DIR = Path(__file__).resolve().parent
EXE = APP_DIR / "otter-client.exe"
DATA_DIR = APP_DIR / "data"
CFG_PATH = DATA_DIR / "client.toml"
SETTINGS_PATH = DATA_DIR / "settings.json"
SYS_BACKUP_PATH = DATA_DIR / "system-proxy-backup.json"

TITLE = "OTTO · otter-proxy 简易客户端"
FONT = "Microsoft YaHei UI"

TRANSPORTS = {
    "auto": "自动(QUIC 优先,失败回退 TCP)",
    "prefer-tcp": "优先 TCP/TLS",
    "tcp-only": "仅 TCP/TLS(QUIC 被墙时用)",
}
TRANSPORT_LABELS = {v: k for k, v in TRANSPORTS.items()}


def ensure_dirs():
    DATA_DIR.mkdir(parents=True, exist_ok=True)


def run_cmd(args, timeout=20):
    try:
        p = subprocess.run(
            args,
            capture_output=True,
            text=True,
            encoding="utf-8",
            errors="replace",
            timeout=timeout,
            creationflags=CREATE_NO_WINDOW,
        )
        return p.returncode, (p.stdout or "") + (p.stderr or "")
    except subprocess.TimeoutExpired:
        return -1, "命令超时"
    except OSError as exc:
        return -1, str(exc)


def tail(text, n=6):
    lines = [ln for ln in text.strip().splitlines() if ln.strip()]
    return "\n".join(lines[-n:])


def port_free(port, host="127.0.0.1"):
    sock = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
    try:
        sock.bind((host, port))
        return True
    except OSError:
        return False
    finally:
        sock.close()


def port_open(port, host="127.0.0.1", timeout=0.35):
    try:
        with socket.create_connection((host, port), timeout=timeout):
            return True
    except OSError:
        return False


def link_summary(source):
    """从 otter:// 链接里解出 server,仅用于界面展示(不展示 token)。"""
    src = (source or "").strip()
    if not src.startswith("otter://"):
        return ""
    payload = src[len("otter://"):].split("#", 1)[0]
    try:
        payload += "=" * (-len(payload) % 4)
        info = json.loads(base64.urlsafe_b64decode(payload.encode()).decode("utf-8"))
        return str(info.get("server", ""))
    except Exception:
        return ""


# ---------------------------------------------------------------- 系统代理
def _wininet_refresh():
    try:
        import ctypes

        wininet = ctypes.windll.wininet
        wininet.InternetSetOptionW(0, 39, 0, 0)  # SETTINGS_CHANGED
        wininet.InternetSetOptionW(0, 37, 0, 0)  # REFRESH
    except Exception:
        pass


def set_system_proxy(port):
    import winreg

    key_path = r"Software\Microsoft\Windows\CurrentVersion\Internet Settings"
    with winreg.OpenKey(winreg.HKEY_CURRENT_USER, key_path, 0, winreg.KEY_READ | winreg.KEY_WRITE) as key:
        def get(name, default):
            try:
                return winreg.QueryValueEx(key, name)[0]
            except OSError:
                return default

        backup = {
            "ProxyEnable": get("ProxyEnable", 0),
            "ProxyServer": get("ProxyServer", ""),
            "ProxyOverride": get("ProxyOverride", ""),
        }
        ensure_dirs()
        if not SYS_BACKUP_PATH.exists():
            SYS_BACKUP_PATH.write_text(json.dumps(backup, ensure_ascii=False, indent=2), encoding="utf-8")
        winreg.SetValueEx(key, "ProxyEnable", 0, winreg.REG_DWORD, 1)
        winreg.SetValueEx(key, "ProxyServer", 0, winreg.REG_SZ, "127.0.0.1:%d" % port)
        override = backup["ProxyOverride"] or "localhost;127.*;<local>"
        winreg.SetValueEx(key, "ProxyOverride", 0, winreg.REG_SZ, override)
    _wininet_refresh()


def restore_system_proxy():
    import winreg

    if not SYS_BACKUP_PATH.exists():
        return
    try:
        backup = json.loads(SYS_BACKUP_PATH.read_text(encoding="utf-8"))
        key_path = r"Software\Microsoft\Windows\CurrentVersion\Internet Settings"
        with winreg.OpenKey(winreg.HKEY_CURRENT_USER, key_path, 0, winreg.KEY_WRITE) as key:
            winreg.SetValueEx(key, "ProxyEnable", 0, winreg.REG_DWORD, int(backup.get("ProxyEnable", 0)))
            if backup.get("ProxyServer"):
                winreg.SetValueEx(key, "ProxyServer", 0, winreg.REG_SZ, backup["ProxyServer"])
            if backup.get("ProxyOverride"):
                winreg.SetValueEx(key, "ProxyOverride", 0, winreg.REG_SZ, backup["ProxyOverride"])
        _wininet_refresh()
    finally:
        try:
            SYS_BACKUP_PATH.unlink()
        except OSError:
            pass


# ---------------------------------------------------------------- 控制器
class Controller:
    def __init__(self, on_log=None):
        self.on_log = on_log or (lambda line: None)
        self.proc = None
        self.reader = None
        self.recent = deque(maxlen=60)
        self.sysproxy_on = False

    def _log(self, line):
        line = line.rstrip()
        if not line:
            return
        self.recent.append(line)
        self.on_log(line)

    def running(self):
        return self.proc is not None and self.proc.poll() is None

    def start(self, source, port, transport, use_sysproxy):
        self.stop(silent=True)
        if not EXE.exists():
            return False, "找不到 otter-client.exe,请把它和本程序放在同一目录"
        source = (source or "").strip().strip('"')
        if not source:
            return False, "请先粘贴 otter:// 节点链接,或点击「文件…」选择 invitation.json"
        if not (source.startswith("otter://") or Path(source).is_file()):
            return False, "链接无效:应以 otter:// 开头,或选择一个存在的 invitation.json 文件"
        try:
            port = int(port)
        except ValueError:
            return False, "本地端口必须是数字"
        if not 1 <= port <= 65535:
            return False, "本地端口需在 1-65535 之间"

        ensure_dirs()
        self.recent.clear()
        self._log("导入节点配置 …")
        args = [str(EXE), "import", source, "--output", str(CFG_PATH), "--socks", "127.0.0.1:%d" % port]
        if transport == "prefer-tcp":
            args.append("--prefer-tcp")
        elif transport == "tcp-only":
            args += ["--prefer-tcp", "--disable-quic"]
        rc, out = run_cmd(args, timeout=30)
        self._log(out.strip())
        if rc != 0:
            return False, "导入节点失败:\n" + tail(out, 6)

        self._ensure_admin_port()
        self._log("启动客户端 …")
        self.proc = subprocess.Popen(
            [str(EXE), "run", "--config", CFG_PATH.name],
            cwd=str(DATA_DIR),
            stdin=subprocess.DEVNULL,
            stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT,
            text=True,
            encoding="utf-8",
            errors="replace",
            bufsize=1,
            creationflags=CREATE_NO_WINDOW,
        )
        self.reader = threading.Thread(target=self._read_loop, args=(self.proc,), daemon=True)
        self.reader.start()

        deadline = time.time() + 12
        while time.time() < deadline:
            if self.proc.poll() is not None:
                return False, "客户端进程已退出:\n" + tail("\n".join(self.recent), 8)
            if port_open(port):
                break
            time.sleep(0.25)
        else:
            if self.proc.poll() is None:
                self.proc.terminate()
            return False, "等待本地端口 %d 超时,可能端口被占用" % port

        if use_sysproxy:
            try:
                set_system_proxy(port)
                self.sysproxy_on = True
                self._log("已开启 Windows 系统代理 → 127.0.0.1:%d" % port)
            except Exception as exc:
                self._log("设置系统代理失败:%s" % exc)
        return True, "已启动,本地代理 127.0.0.1:%d(SOCKS5 + HTTP)" % port

    def _ensure_admin_port(self):
        """管理端口(默认 38881)可能被另一个实例占用,自动顺延一个空闲端口。"""
        try:
            import re

            text = CFG_PATH.read_text(encoding="utf-8")
        except OSError:
            return
        for candidate in range(38881, 38981):
            if port_free(candidate):
                text = re.sub(
                    r'^admin_listen\s*=\s*".*?"',
                    'admin_listen = "127.0.0.1:%d"' % candidate,
                    text,
                    count=1,
                    flags=re.M,
                )
                try:
                    CFG_PATH.write_text(text, encoding="utf-8")
                except OSError:
                    pass
                return

    def _read_loop(self, proc):
        try:
            for line in iter(proc.stdout.readline, ""):
                self._log(line)
        except Exception:
            pass

    def status(self):
        if not CFG_PATH.exists():
            return None
        rc, out = run_cmd([str(EXE), "status", "--config", str(CFG_PATH), "--json"], timeout=5)
        if rc != 0:
            return None
        try:
            return json.loads(out.strip().splitlines()[-1])
        except Exception:
            return None

    def stop(self, silent=False):
        if self.sysproxy_on:
            try:
                restore_system_proxy()
                if not silent:
                    self._log("已还原 Windows 系统代理设置")
            finally:
                self.sysproxy_on = False
        if self.proc is not None:
            if self.proc.poll() is None:
                self.proc.terminate()
                try:
                    self.proc.wait(timeout=4)
                except subprocess.TimeoutExpired:
                    self.proc.kill()
            self.proc = None
            if not silent:
                self._log("客户端已停止")


# ---------------------------------------------------------------- 图形界面
class App:
    def __init__(self, root):
        self.root = root
        self.log_queue = queue.Queue()
        self.ctl = Controller(self.log_queue.put)
        self.settings = self._load_settings()
        self.polling = False

        root.title(TITLE)
        root.geometry("820x560")
        root.minsize(720, 480)
        root.configure(bg="#eef0f4")
        self._build()
        self._apply_settings()
        self._drain_log()
        self._tick()
        root.protocol("WM_DELETE_WINDOW", self._on_close)

    # ---------- 设置
    def _load_settings(self):
        try:
            return json.loads(SETTINGS_PATH.read_text(encoding="utf-8"))
        except Exception:
            return {}

    def _save_settings(self):
        ensure_dirs()
        data = {
            "source": self.link_var.get().strip(),
            "port": self.port_var.get().strip(),
            "transport": self.transport_var.get(),
            "sysproxy": bool(self.sysproxy_var.get()),
        }
        try:
            SETTINGS_PATH.write_text(json.dumps(data, ensure_ascii=False, indent=2), encoding="utf-8")
        except OSError:
            pass

    def _apply_settings(self):
        s = self.settings
        self.link_var.set(s.get("source", ""))
        self.port_var.set(str(s.get("port", "1080")))
        label = TRANSPORTS.get(s.get("transport", "auto"), TRANSPORTS["auto"])
        self.transport_var.set(label)
        self.sysproxy_var.set(bool(s.get("sysproxy", False)))
        self._update_node_label()

    # ---------- 界面
    def _build(self):
        style = ttk.Style()
        for theme in ("vista", "winnative", "clam"):
            if theme in style.theme_names():
                style.theme_use(theme)
                break
        style.configure("TLabel", background="#eef0f4", font=(FONT, 10))
        style.configure("Card.TLabel", background="white", font=(FONT, 10))
        style.configure("Hint.TLabel", background="white", foreground="#8a9099", font=(FONT, 9))
        style.configure("TEntry", font=(FONT, 10))
        style.configure("TCombobox", font=(FONT, 10))

        outer = tk.Frame(self.root, bg="#eef0f4")
        outer.pack(fill="both", expand=True, padx=16, pady=14)

        tk.Label(outer, text="OTTO", bg="#eef0f4", fg="#1b1f24",
                 font=(FONT, 16, "bold")).pack(anchor="w")
        tk.Label(outer, text="私有代理协议 · 本地 SOCKS5 + HTTP 混合入口",
                 bg="#eef0f4", fg="#6b7280", font=(FONT, 9)).pack(anchor="w", pady=(2, 12))

        card = tk.Frame(outer, bg="white", highlightbackground="#dfe3e8", highlightthickness=1)
        card.pack(fill="x")
        inner = tk.Frame(card, bg="white", padx=16, pady=14)
        inner.pack(fill="x")

        ttk.Label(inner, text="节点链接", style="Card.TLabel").grid(row=0, column=0, sticky="w")
        self.link_var = tk.StringVar()
        self.link_entry = ttk.Entry(inner, textvariable=self.link_var, font=("Consolas", 9))
        self.link_entry.grid(row=0, column=1, columnspan=4, sticky="ew", padx=(10, 8), pady=(0, 10))
        ttk.Button(inner, text="粘贴", width=7, command=self._paste).grid(row=0, column=5, padx=(0, 6), pady=(0, 10))
        ttk.Button(inner, text="文件…", width=7, command=self._pick_file).grid(row=0, column=6, pady=(0, 10))

        ttk.Label(inner, text="本地端口", style="Card.TLabel").grid(row=1, column=0, sticky="w")
        self.port_var = tk.StringVar(value="1080")
        ttk.Entry(inner, textvariable=self.port_var, width=8, font=("Consolas", 10)).grid(
            row=1, column=1, sticky="w", padx=(10, 18))

        ttk.Label(inner, text="传输", style="Card.TLabel").grid(row=1, column=2, sticky="w")
        self.transport_var = tk.StringVar(value=TRANSPORTS["auto"])
        ttk.Combobox(inner, textvariable=self.transport_var, values=list(TRANSPORTS.values()),
                     state="readonly", width=30, font=(FONT, 9)).grid(
            row=1, column=3, columnspan=4, sticky="w", padx=(10, 0))

        self.sysproxy_var = tk.BooleanVar(value=False)
        ttk.Checkbutton(inner, text="启动时接管 Windows 系统代理(停止时自动还原)",
                        variable=self.sysproxy_var).grid(
            row=2, column=0, columnspan=7, sticky="w", pady=(10, 0))

        buttons = tk.Frame(inner, bg="white")
        buttons.grid(row=3, column=0, columnspan=7, sticky="w", pady=(14, 0))
        self.start_btn = tk.Button(buttons, text="▶  启动", command=self._start, bg="#177245", fg="white",
                                   activebackground="#115c37", activeforeground="white", relief="flat",
                                   font=(FONT, 10, "bold"), padx=18, pady=4, cursor="hand2")
        self.start_btn.pack(side="left")
        self.stop_btn = tk.Button(buttons, text="■  停止", command=self._stop, bg="#e9ecef", fg="#333",
                                  activebackground="#dfe3e8", relief="flat",
                                  font=(FONT, 10), padx=18, pady=4, cursor="hand2", state="disabled")
        self.stop_btn.pack(side="left", padx=(10, 0))
        ttk.Button(buttons, text="复制代理地址", command=self._copy_addr).pack(side="left", padx=(10, 0))

        self.status_var = tk.StringVar(value="● 已停止")
        self.status_lbl = tk.Label(inner, textvariable=self.status_var, bg="white", fg="#9aa0a6",
                                   font=(FONT, 10, "bold"))
        self.status_lbl.grid(row=4, column=0, columnspan=3, sticky="w", pady=(12, 0))
        self.info_var = tk.StringVar(value="节点:-    活动会话:-")
        tk.Label(inner, textvariable=self.info_var, bg="white", fg="#6b7280",
                 font=(FONT, 9)).grid(row=4, column=3, columnspan=4, sticky="w", pady=(12, 0))

        inner.columnconfigure(1, weight=1)
        inner.columnconfigure(3, weight=1)

        log_head = tk.Frame(outer, bg="#eef0f4")
        log_head.pack(fill="x", pady=(14, 4))
        tk.Label(log_head, text="日志", bg="#eef0f4", fg="#1b1f24", font=(FONT, 10, "bold")).pack(side="left")
        tk.Button(log_head, text="清空", command=self._clear_log, relief="flat", bg="#eef0f4",
                  fg="#6b7280", font=(FONT, 9), cursor="hand2").pack(side="right")

        log_wrap = tk.Frame(outer, bg="#0f1115", highlightbackground="#0f1115", highlightthickness=1)
        log_wrap.pack(fill="both", expand=True)
        self.log_text = tk.Text(log_wrap, bg="#0f1115", fg="#cfd6df", insertbackground="#cfd6df",
                                relief="flat", font=("Consolas", 9), wrap="word", padx=10, pady=8,
                                state="disabled")
        scroll = ttk.Scrollbar(log_wrap, orient="vertical", command=self.log_text.yview)
        self.log_text.configure(yscrollcommand=scroll.set)
        scroll.pack(side="right", fill="y")
        self.log_text.pack(side="left", fill="both", expand=True)

        tk.Label(outer, text="后端 otter-client.exe v0.2.6 · 本程序仅本地封装,不修改协议",
                 bg="#eef0f4", fg="#9aa0a6", font=(FONT, 8)).pack(anchor="w", pady=(6, 0))

    # ---------- 动作
    def _paste(self):
        try:
            text = self.root.clipboard_get().strip()
        except tk.TclError:
            return
        if text:
            self.link_var.set(text)
            self._update_node_label()

    def _pick_file(self):
        path = filedialog.askopenfilename(title="选择 invitation.json",
                                          filetypes=[("邀请文件", "*.json"), ("所有文件", "*.*")])
        if path:
            self.link_var.set(path)
            self._update_node_label()

    def _update_node_label(self):
        server = link_summary(self.link_var.get())
        if server:
            self.info_var.set("节点:%s    活动会话:-" % server)

    def _copy_addr(self):
        addr = "127.0.0.1:%s" % self.port_var.get().strip()
        self.root.clipboard_clear()
        self.root.clipboard_append(addr)
        self._append_log("已复制代理地址 %s" % addr)

    def _start(self):
        if self.ctl.running():
            return
        transport = TRANSPORT_LABELS.get(self.transport_var.get(), "auto")
        self._save_settings()
        self.status_var.set("● 启动中 …")
        self.status_lbl.configure(fg="#b26a00")
        self.start_btn.configure(state="disabled")
        self._append_log("──── 启动 ────")

        def work():
            ok, msg = self.ctl.start(self.link_var.get(), self.port_var.get(),
                                     transport, self.sysproxy_var.get())
            self.root.after(0, lambda: self._started(ok, msg))

        threading.Thread(target=work, daemon=True).start()

    def _started(self, ok, msg):
        self._append_log(msg)
        if ok:
            self.status_var.set("● 运行中")
            self.status_lbl.configure(fg="#177245")
            self.stop_btn.configure(state="normal")
            self._update_node_label()
            self.polling = True
        else:
            self.status_var.set("● 已停止")
            self.status_lbl.configure(fg="#b3261e")
            self.start_btn.configure(state="normal")
            messagebox.showerror(TITLE, msg)

    def _stop(self):
        self.polling = False
        self.stop_btn.configure(state="disabled")
        self._append_log("──── 停止 ────")
        self.ctl.stop()
        self.status_var.set("● 已停止")
        self.status_lbl.configure(fg="#9aa0a6")
        self.start_btn.configure(state="normal")
        self.info_var.set("节点:%s    活动会话:-" % (link_summary(self.link_var.get()) or "-"))

    def _tick(self):
        if self.ctl.running():
            if not self.polling:
                self.polling = True
                self._start_btn_state()
            self._poll_status()
        elif self.polling:
            self.polling = False
            self._append_log("客户端进程已退出")
            self.status_var.set("● 已停止")
            self.status_lbl.configure(fg="#b3261e")
            self.start_btn.configure(state="normal")
            self.stop_btn.configure(state="disabled")
        self.root.after(2500, self._tick)

    def _start_btn_state(self):
        if self.ctl.running():
            self.start_btn.configure(state="disabled")
            self.stop_btn.configure(state="normal")

    def _poll_status(self):
        def work():
            st = self.ctl.status()
            self.root.after(0, lambda: self._show_status(st))

        threading.Thread(target=work, daemon=True).start()

    def _show_status(self, st):
        if not st:
            return
        sessions = st.get("active_tcp_sessions", 0)
        udp = st.get("udp_active", 0)
        node = link_summary(self.link_var.get()) or "-"
        self.info_var.set("节点:%s    会话:%s    UDP:%s" % (node, sessions, udp))

    # ---------- 日志
    def _append_log(self, line):
        ts = time.strftime("%H:%M:%S")
        self.log_text.configure(state="normal")
        for part in str(line).splitlines():
            self.log_text.insert("end", "[%s] %s\n" % (ts, part))
        self.log_text.see("end")
        self.log_text.configure(state="disabled")

    def _drain_log(self):
        try:
            while True:
                line = self.log_queue.get_nowait()
                self._append_log(line)
        except queue.Empty:
            pass
        self.root.after(120, self._drain_log)

    def _clear_log(self):
        self.log_text.configure(state="normal")
        self.log_text.delete("1.0", "end")
        self.log_text.configure(state="disabled")

    def _on_close(self):
        self._save_settings()
        self.polling = False
        try:
            self.ctl.stop()
        finally:
            self.root.destroy()


# ---------------------------------------------------------------- 自检
def _socks5_get(port, url):
    from urllib.parse import urlsplit

    u = urlsplit(url)
    host = u.hostname
    target_port = u.port or 80
    path = u.path or "/"
    with socket.create_connection(("127.0.0.1", port), timeout=10) as s:
        s.sendall(b"\x05\x01\x00")
        if s.recv(2) != b"\x05\x00":
            raise RuntimeError("SOCKS5 握手失败")
        s.sendall(b"\x05\x01\x00\x03" + bytes([len(host)]) + host.encode() + target_port.to_bytes(2, "big"))
        reply = s.recv(4)
        if len(reply) < 4 or reply[1] != 0:
            raise RuntimeError("SOCKS5 CONNECT 失败:%r" % (reply,))
        atyp = reply[3]
        if atyp == 1:
            s.recv(4)
        elif atyp == 3:
            s.recv(s.recv(1)[0])
        elif atyp == 4:
            s.recv(16)
        s.recv(2)
        s.sendall(("GET %s HTTP/1.1\r\nHost: %s\r\nConnection: close\r\n\r\n" % (path, host)).encode())
        chunks = []
        while True:
            data = s.recv(65536)
            if not data:
                break
            chunks.append(data)
    raw = b"".join(chunks)
    head, _, body = raw.partition(b"\r\n\r\n")
    return head.split(b"\r\n", 1)[0].decode("latin1"), body.decode("utf-8", "replace")[:200]


def selftest(argv):
    source, port, url = argv[0], int(argv[1]), argv[2]
    ctl = Controller(lambda line: print("[log]", line, flush=True))
    ok, msg = ctl.start(source, port, "auto", False)
    print("START:", ok, msg, flush=True)
    if not ok:
        return 1
    try:
        status_line, body = _socks5_get(port, url)
        print("HTTP:", status_line, "BODY:", body.strip(), flush=True)
        print("STATUS:", json.dumps(ctl.status(), ensure_ascii=False), flush=True)
    finally:
        ctl.stop()
    print("STOPPED", flush=True)
    return 0


def main():
    if sys.platform == "win32":
        try:
            import ctypes

            ctypes.windll.shcore.SetProcessDpiAwareness(1)
        except Exception:
            pass
    if "--selftest" in sys.argv:
        idx = sys.argv.index("--selftest")
        return selftest(sys.argv[idx + 1:])
    ensure_dirs()
    root = tk.Tk()
    App(root)
    root.mainloop()
    return 0


if __name__ == "__main__":
    sys.exit(main())
