import { useEffect, useRef, useState } from "react";
import { api, type OtterStatus, type Settings as S } from "../ipc";
import { settingsDraft, validateSettings, type SettingsDraft } from "../settingsDraft";
import { redactSensitiveUrls } from "../privacy";
import { Card, Toggle } from "../components/ui";

interface AppInfo { version: string; work_dir: string; core: string | null; core_version: string | null }

export default function Settings() {
  const [s, setS] = useState<SettingsDraft | null>(null);
  const [saved, setSaved] = useState<S | null>(null);
  const [loading, setLoading] = useState(true);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const pending = useRef(false);
  const [info, setInfo] = useState<AppInfo | null>(null);
  const [themed, setThemed] = useState(document.documentElement.dataset.theme === "dark");
  const [otter, setOtter] = useState<OtterStatus | null>(null);

  const load = async () => {
    if (pending.current) return;
    pending.current = true;
    setLoading(true); setError(null); setNotice(null);
    try {
      const next = await api.settingsGet();
      setSaved(next); setS(settingsDraft(next));
    } catch (e) {
      setError("设置读取失败：" + redactSensitiveUrls(String(e)));
    } finally { pending.current = false; setLoading(false); }
  };
  useEffect(() => { void load(); }, []);
  useEffect(() => { void api.appInfo().then(setInfo).catch(() => setInfo(null)); }, []);
  useEffect(() => {
    let alive = true;
    const tick = () => void api.otterStatus().then((v) => { if (alive) setOtter(v); }).catch(() => undefined);
    tick();
    const t = window.setInterval(tick, 2000);
    return () => { alive = false; window.clearInterval(t); };
  }, []);

  const patch = (p: Partial<SettingsDraft>) => {
    setS((current) => current ? { ...current, ...p } : current);
    setNotice(null);
  };

  const save = async () => {
    if (!s || pending.current) return;
    pending.current = true;
    setSaving(true); setError(null); setNotice(null);
    try {
      const next = await api.settingsSet(validateSettings(s));
      setSaved(next); setS(settingsDraft(next));
      setNotice("设置已保存");
    } catch (e) {
      setError("设置保存失败：" + redactSensitiveUrls(String(e)) + "。未保存的修改已保留；若设置版本冲突，请重新载入后修改。");
    } finally { pending.current = false; setSaving(false); }
  };

  const dirty = !!(s && saved && JSON.stringify(s) !== JSON.stringify(settingsDraft(saved)));
  const disabled = loading || saving;

  const applyTheme = (dark: boolean) => {
    setThemed(dark);
    document.documentElement.dataset.theme = dark ? "dark" : "light";
    localStorage.setItem("otto.theme", dark ? "dark" : "light");
  };

  if (!s) return <Card>
    <div className="empty" role="status">{loading ? "设置加载中…" : "设置未加载"}</div>
    {error ? <div className="notice error" role="alert">{error}</div> : null}
    <button className="btn" disabled={loading} onClick={() => void load()}>重新载入</button>
  </Card>;

  return (
    <div className="settings-form" style={{ display: "grid", gap: 12 }}>
      <Card>
        <div className="card-head" style={{ flexWrap: "wrap" }}>
          <span className="card-title">{dirty ? "有未保存的修改" : "设置"}</span>
          <span className="grow" />
          <button className="btn" disabled={disabled} onClick={() => void load()}>{dirty ? "重新载入（放弃修改）" : "重新载入"}</button>
          <button className="btn primary" disabled={disabled || !dirty} onClick={() => void save()}>{saving ? "保存中…" : "保存设置"}</button>
        </div>
        <div className="hint">网络与系统设置在保存后应用；深色主题即时切换。</div>
        {error ? <div className="notice error" role="alert">{error}</div> : null}
        {notice ? <div className="notice" role="status">{notice}</div> : null}
      </Card>
      <Card>
        <div className="card-head"><span className="card-title">网络</span></div>
        <div className="list">
          <div className="row"><div className="grow"><div className="name">混合代理端口</div><div className="meta">HTTP + SOCKS5 同端口</div></div>
            <input className="input" style={{ width: 110 }} aria-label="混合代理端口" inputMode="numeric" disabled={disabled} value={s.mixed_port} onChange={(e) => patch({ mixed_port: e.target.value })} /></div>
          <div className="row"><div className="grow"><div className="name">控制端口</div><div className="meta">external-controller,被占用会自动顺延</div></div>
            <input className="input" style={{ width: 110 }} aria-label="控制端口" inputMode="numeric" disabled={disabled} value={s.ctl_port} onChange={(e) => patch({ ctl_port: e.target.value })} /></div>
          <div className="row"><div className="grow"><div className="name">允许局域网连接</div><div className="meta">其他设备可经本机代理</div></div>
            <Toggle label="允许局域网连接" disabled={disabled} on={s.allow_lan} onChange={(v) => patch({ allow_lan: v })} /></div>
          <div className="row"><div className="grow"><div className="name">IPv6</div><div className="meta">内核与 DNS 解析启用 IPv6</div></div>
            <Toggle label="IPv6" disabled={disabled} on={s.ipv6} onChange={(v) => patch({ ipv6: v })} /></div>
        </div>
      </Card>

      <Card>
        <div className="card-head"><span className="card-title">系统</span></div>
        <div className="list">
          <div className="row"><div className="grow"><div className="name">开机自启</div><div className="meta">随 Windows 启动并最小化到托盘</div></div>
            <Toggle label="开机自启" disabled={disabled} on={s.autostart} onChange={(v) => patch({ autostart: v })} /></div>
          <div className="row"><div className="grow"><div className="name">TUN 虚拟网卡</div><div className="meta">桌面端需要管理员权限；Android 以首页 VPN 运行状态为准</div></div>
            <Toggle label="TUN 虚拟网卡" disabled={disabled} on={s.tun} onChange={(v) => patch({ tun: v })} /></div>
          <div className="row"><div className="grow"><div className="name">深色主题</div><div className="meta">跟随界面即时切换</div></div>
            <Toggle label="深色主题" on={themed} onChange={applyTheme} /></div>
        </div>
      </Card>

      <Card>
        <div className="card-head"><span className="card-title">Otter 协议</span>
          <span className="tag">{otter?.running ? `运行中 · ${otter.count} 节点` : "未运行"}</span></div>
        <div className="list">
          <div className="row" style={{ alignItems: "flex-start" }}>
            <div className="grow">
              <div className="name">二级内核状态</div>
              <div className="meta">
                订阅里夹带的 otter:// 链接会在导入时识别；启动内核时按当前配置启动 Otter。OTTO 不重写 otter 协议,
                而是托管官方 otter-client.exe,把它的本地 SOCKS5 并入「Otter」出站,与其它协议共用分组与规则。
              </div>
            </div>
          </div>
          {(otter?.nodes ?? []).map((n) => (
            <div className="row" key={n.name}>
              <div className="grow">
                <div className="name">{n.name}</div>
                <div className="meta">本地 SOCKS 127.0.0.1:{n.port} · 已运行 {n.uptime_secs}s</div>
              </div>
            </div>
          ))}
          {!otter?.running ? (
            <div className="row">
              <div className="grow">
                <div className="name">二级内核未运行</div>
                <div className="meta">导入含 otter 节点的订阅，启用配置后再启动内核</div>
              </div>
            </div>
          ) : null}
          <div className="row">
            <div className="grow">
              <div className="meta" style={{ wordBreak: "break-all" }}>{otter?.exe ?? "未找到 otter-client.exe"}</div>
            </div>
          </div>
          {otter?.error ? <div className="row"><div className="grow"><div className="meta" style={{ color: "#c0392b", wordBreak: "break-all" }}>{otter.error}</div></div></div> : null}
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
          <div className="row"><div className="grow"><div className="name">OTTO 版本</div>
            <div className="meta">Rust + Tauri 2 · 前端 React 18</div></div>
            <span className="tag">v{info?.version ?? "1.6.2"}</span></div>
        </div>
      </Card>

      <Card>
        <div className="card-head"><span className="card-title">测速与日志</span></div>
        <div className="list">
          <div className="row"><div className="grow"><div className="name">延迟测试地址</div><div className="meta">策略组 url-test 使用</div></div>
            <input className="input" style={{ width: 300 }} aria-label="延迟测试地址" disabled={disabled} value={s.test_url} onChange={(e) => patch({ test_url: e.target.value })} /></div>
          <div className="row"><div className="grow"><div className="name">日志等级</div><div className="meta">debug 会显著增加输出</div></div>
            <select className="input" style={{ width: 140 }} aria-label="日志等级" disabled={disabled} value={s.log_level} onChange={(e) => patch({ log_level: e.target.value })}>
              {["error", "warning", "info", "debug"].map((l) => <option key={l} value={l}>{l}</option>)}
            </select></div>
        </div>
      </Card>
    </div>
  );
}
