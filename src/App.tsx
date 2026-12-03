import { useEffect, useState } from "react";
import { api, fmtDuration, type CoreStatus, type Mode } from "./ipc";
import { Icons } from "./components/ui";
import Home from "./pages/Home";
import Proxies from "./pages/Proxies";
import Profiles from "./pages/Profiles";
import Connections from "./pages/Connections";
import Rules from "./pages/Rules";
import Logs from "./pages/Logs";
import Settings from "./pages/Settings";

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
  const [err, setErr] = useState<string | null>(null);

  useEffect(() => {
    const saved = localStorage.getItem("ottox.theme");
    if (saved) document.documentElement.dataset.theme = saved;
  }, []);

  useEffect(() => {
    let alive = true;
    const tick = async () => {
      try { const s = await api.coreStatus(); if (alive) setStatus(s); } catch { if (alive) setStatus(null); }
    };
    void tick();
    const t = window.setInterval(tick, 2000);
    void api.settingsGet().then((s) => setMode(s.mode)).catch(() => {});
    return () => { alive = false; window.clearInterval(t); };
  }, []);

  const running = status?.running ?? false;

  const toggleCore = async () => {
    setBusy(true); setErr(null);
    try { setStatus(running ? await api.coreStop() : await api.coreStart()); }
    catch (e) { setErr(String(e)); }
    finally { setBusy(false); }
  };

  const changeMode = async (m: Mode) => {
    setMode(m);
    try { const s = await api.settingsGet(); await api.settingsSet({ ...s, mode: m }); } catch { /* ignore */ }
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
          {err ? <span className="hint" style={{ color: "var(--err)", maxWidth: 380, overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>{err}</span> : null}
          <button className={"btn " + (running ? "" : "primary")} onClick={toggleCore} disabled={busy}>
            {busy ? "处理中…" : running ? "停止内核" : "启动内核"}
          </button>
        </header>

        <div className="content">
          {page === "home" && <Home status={status} mode={mode} onMode={changeMode} />}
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
