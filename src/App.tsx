import { useEffect, useRef, useState } from "react";
import { api, on, fmtDuration, type CoreStatus, type Mode, type Settings as AppSettings } from "./ipc";
import { Icons } from "./components/ui";
import Home from "./pages/Home";
import Proxies from "./pages/Proxies";
import Profiles from "./pages/Profiles";
import Connections from "./pages/Connections";
import Rules from "./pages/Rules";
import Logs from "./pages/Logs";
import Settings from "./pages/Settings";
import { redactSensitiveUrls } from "./privacy";

type Page = "home" | "proxies" | "profiles" | "connections" | "rules" | "logs" | "settings";

const NAV: { key: Page; label: string; icon: React.ReactNode; title: string }[] = [
  { key: "home", label: "首页", icon: Icons.home, title: "首页" },
  { key: "proxies", label: "代理", icon: Icons.proxy, title: "代理组与节点" },
  { key: "profiles", label: "订阅", icon: Icons.profiles, title: "配置与订阅" },
  { key: "connections", label: "连接", icon: Icons.conn, title: "活动连接" },
  { key: "rules", label: "规则", icon: Icons.rules, title: "分流规则" },
  { key: "logs", label: "日志", icon: Icons.logs, title: "运行日志" },
  { key: "settings", label: "设置", icon: Icons.settings, title: "设置" },
];

export default function App() {
  const [page, setPage] = useState<Page>("home");
  const [status, setStatus] = useState<CoreStatus | null>(null);
  const [mode, setMode] = useState<Mode>("rule");
  const [busy, setBusy] = useState(false);
  const [modeBusy, setModeBusy] = useState(false);
  const modePending = useRef(false);
  const settingsRevision = useRef(-1);
  const applySettings = (saved: AppSettings) => {
    if (saved.revision < settingsRevision.current) return;
    settingsRevision.current = saved.revision;
    setMode(saved.mode);
  };
  const [err, setErr] = useState<string | null>(null);

  useEffect(() => {
    const saved = localStorage.getItem("otto.theme");
    if (saved) document.documentElement.dataset.theme = saved;
  }, []);

  useEffect(() => {
    let alive = true;
    const tick = async () => {
      try { const s = await api.coreStatus(); if (alive) setStatus(s); } catch { if (alive) setStatus(null); }
    };
    void tick();
    const t = window.setInterval(tick, 2000);
    void api.settingsGet().then((saved) => { if (alive) applySettings(saved); }).catch((e) => { if (alive) setErr("设置读取失败：" + redactSensitiveUrls(String(e))); });
    return () => { alive = false; window.clearInterval(t); };
  }, []);

  useEffect(() => {
    let alive = true;
    const stops: (() => void)[] = [];
    const subscribe = async <T,>(event: string, apply: (value: T) => void) => {
      try {
        const stop = await on<T>(event, (value) => { if (alive) apply(value); });
        if (!alive) stop?.(); else if (stop) stops.push(stop);
      } catch (e) { if (alive) setErr("状态订阅失败：" + redactSensitiveUrls(String(e))); }
    };
    void subscribe<CoreStatus>("core://status", setStatus);
    void subscribe<AppSettings>("core://settings", applySettings);
    return () => { alive = false; stops.forEach((stop) => stop()); };
  }, []);

  const running = status?.running ?? false;

  const toggleCore = async () => {
    setBusy(true); setErr(null);
    try { setStatus(running ? await api.coreStop() : await api.coreStart()); }
    catch (e) { setErr(redactSensitiveUrls(String(e))); }
    finally { setBusy(false); }
  };

  const changeMode = async (m: Mode) => {
    if (modePending.current || busy || m === mode) return;
    modePending.current = true;
    setModeBusy(true); setErr(null);
    try {
      const current = await api.settingsGet();
      const saved = await api.settingsSet({ ...current, mode: m });
      applySettings(saved);
    } catch (e) { setErr("出站模式保存失败：" + redactSensitiveUrls(String(e))); }
    finally { modePending.current = false; setModeBusy(false); }
  };

  const cur = NAV.find((n) => n.key === page)!;

  return (
    <div className="shell">
      <nav className="rail">
        <div className="rail-logo">X</div>
        {NAV.map((n) => (
          <button key={n.key} className={"rail-item" + (page === n.key ? " active" : "")} onClick={() => setPage(n.key)} title={n.title}>
            {n.icon}
            <span>{n.label}</span>
          </button>
        ))}
        <div className="rail-spacer" />
      </nav>

      <div className="main">
        <header className="topbar">
          <h1>{cur.title}</h1>
          <span className="dot" style={{ background: running ? "var(--ok)" : "var(--text-dim)", boxShadow: running ? "0 0 0 3px rgba(52,199,89,.16)" : "none" }} />
          <span className="hint">
            {running ? `运行中 · ${fmtDuration(status?.uptime_secs ?? 0)}${status?.version ? " · " + status.version : ""}` : "内核未运行"}
          </span>
          <span className="spacer" />
          <button className={"btn " + (running ? "" : "primary")} onClick={toggleCore} disabled={busy || modeBusy}>
            {busy ? "处理中…" : running ? "停止内核" : "启动内核"}
          </button>
        </header>

        <div className="content">
          {err || status?.error ? <div className="notice error" role="alert">{redactSensitiveUrls(err ?? status?.error ?? "")}</div> : null}
          {page === "home" && <Home status={status} mode={mode} onMode={changeMode} busy={busy || modeBusy} />}
          {page === "proxies" && <Proxies />}
          {page === "profiles" && <Profiles />}
          {page === "connections" && <Connections />}
          {page === "rules" && <Rules />}
          {page === "logs" && <Logs />}
          {page === "settings" && <Settings />}
        </div>
      </div>
    </div>
  );
}
