import { useEffect, useState } from "react";
import { api, defaultSettings, type Settings as S } from "../ipc";
import { Card, Toggle } from "../components/ui";

interface AppInfo { version: string; work_dir: string; core: string | null; core_version: string | null }

export default function Settings() {
  const [s, setS] = useState<S | null>(null);
  const [info, setInfo] = useState<AppInfo | null>(null);
  const [themed, setThemed] = useState(document.documentElement.dataset.theme === "dark");

  useEffect(() => { void api.settingsGet().then(setS).catch(() => setS(defaultSettings)); }, []);
  useEffect(() => { void api.appInfo().then(setInfo).catch(() => setInfo(null)); }, []);

  const patch = async (p: Partial<S>) => {
    if (!s) return;
    const next = { ...s, ...p };
    setS(next);
    try { await api.settingsSet(next); } catch { /* 回滚由后端事件驱动 */ }
  };

  const applyTheme = (dark: boolean) => {
    setThemed(dark);
    document.documentElement.dataset.theme = dark ? "dark" : "light";
    localStorage.setItem("ottox.theme", dark ? "dark" : "light");
  };

  if (!s) return <Card><div className="empty">设置加载中…</div></Card>;

  return (
    <div style={{ display: "grid", gap: 12 }}>
      <Card>
        <div className="card-head"><span className="card-title">网络</span></div>
        <div className="list">
          <div className="row"><div className="grow"><div className="name">混合代理端口</div><div className="meta">HTTP + SOCKS5 同端口</div></div>
            <input className="input" style={{ width: 110 }} value={s.mixed_port} onChange={(e) => void patch({ mixed_port: Number(e.target.value) || 7890 })} /></div>
          <div className="row"><div className="grow"><div className="name">控制端口</div><div className="meta">external-controller,被占用会自动顺延</div></div>
            <input className="input" style={{ width: 110 }} value={s.ctl_port} onChange={(e) => void patch({ ctl_port: Number(e.target.value) || 9090 })} /></div>
          <div className="row"><div className="grow"><div className="name">允许局域网连接</div><div className="meta">其他设备可经本机代理</div></div>
            <Toggle on={s.allow_lan} onChange={(v) => void patch({ allow_lan: v })} /></div>
          <div className="row"><div className="grow"><div className="name">IPv6</div><div className="meta">内核与 DNS 解析启用 IPv6</div></div>
            <Toggle on={s.ipv6} onChange={(v) => void patch({ ipv6: v })} /></div>
        </div>
      </Card>

      <Card>
        <div className="card-head"><span className="card-title">系统</span></div>
        <div className="list">
          <div className="row"><div className="grow"><div className="name">开机自启</div><div className="meta">随 Windows 启动并最小化到托盘</div></div>
            <Toggle on={s.autostart} onChange={(v) => void patch({ autostart: v })} /></div>
          <div className="row"><div className="grow"><div className="name">TUN 虚拟网卡</div><div className="meta">接管全部流量,需要管理员权限</div></div>
            <Toggle on={s.tun} onChange={(v) => void patch({ tun: v })} /></div>
          <div className="row"><div className="grow"><div className="name">深色主题</div><div className="meta">跟随界面即时切换</div></div>
            <Toggle on={themed} onChange={applyTheme} /></div>
        </div>
      </Card>

      <Card>
        <div className="card-head"><span className="card-title">内核</span></div>
        <div className="list">
          <div className="row"><div className="grow"><div className="name">mihomo 内核</div>
            <div className="meta" style={{ wordBreak: "break-all" }}>{info?.core ?? "未找到内核文件"}</div></div>
            <span className="tag">{info?.core_version ?? "未运行"}</span></div>
          <div className="row"><div className="grow"><div className="name">工作目录</div>
            <div className="meta" style={{ wordBreak: "break-all" }}>{info?.work_dir || "—"}</div></div></div>
          <div className="row"><div className="grow"><div className="name">OTTO X 版本</div>
            <div className="meta">Rust + Tauri 2 · 前端 React 18</div></div>
            <span className="tag">v{info?.version ?? "0.1.0"}</span></div>
        </div>
      </Card>

      <Card>
        <div className="card-head"><span className="card-title">测速与日志</span></div>
        <div className="list">
          <div className="row"><div className="grow"><div className="name">延迟测试地址</div><div className="meta">策略组 url-test 使用</div></div>
            <input className="input" style={{ width: 300 }} value={s.test_url} onChange={(e) => void patch({ test_url: e.target.value })} /></div>
          <div className="row"><div className="grow"><div className="name">日志等级</div><div className="meta">debug 会显著增加输出</div></div>
            <select className="input" style={{ width: 140 }} value={s.log_level} onChange={(e) => void patch({ log_level: e.target.value })}>
              {["error", "warning", "info", "debug"].map((l) => <option key={l} value={l}>{l}</option>)}
            </select></div>
        </div>
      </Card>
    </div>
  );
}
