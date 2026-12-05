import { useEffect, useRef, useState } from "react";
import { api, type Profile } from "../ipc";
import { Card } from "../components/ui";
import { maskProfileName, maskSubscriptionUrl, redactSensitiveUrls } from "../privacy";

export default function Profiles() {
  const [list, setList] = useState<Profile[]>([]);
  const [url, setUrl] = useState("");
  const [busy, setBusy] = useState(false);
  const [err, setErr] = useState<string | null>(null);
  const [active, setActive] = useState(0);
  const [loaded, setLoaded] = useState(false);
  const [revealed, setRevealed] = useState<Set<number>>(new Set());
  const [showInput, setShowInput] = useState(false);
  const pending = useRef(false);
  const alive = useRef(true);

  const load = async () => {
    const [profiles, settings] = await Promise.all([api.profiles(), api.settingsGet()]);
    if (!alive.current) return;
    setList(profiles); setActive(settings.active_profile); setLoaded(true);
    setRevealed(new Set());
  };

  const run = async (label: string, action: () => Promise<unknown>, reload = true) => {
    if (pending.current) return;
    pending.current = true;
    setBusy(true); setErr(null); setRevealed(new Set());
    try {
      await action();
      if (!alive.current) return;
      if (reload) {
        try { await load(); }
        catch (e) { if (alive.current) setErr(label + "已完成，但配置列表读取失败：" + redactSensitiveUrls(String(e))); }
      }
    } catch (e) { if (alive.current) setErr(label + "失败：" + redactSensitiveUrls(String(e))); }
    finally {
      pending.current = false;
      if (alive.current) setBusy(false);
    }
  };
  useEffect(() => {
    alive.current = true;
    void run("读取配置", load, false);
    return () => { alive.current = false; pending.current = false; };
  }, []);

  const add = () => {
    const value = url.trim();
    if (!value) return;
    void run("导入", async () => {
      await api.profileAdd(value); setUrl(""); setShowInput(false);
    });
  };

  const toggleReveal = (id: number) => setRevealed((current) => {
    const next = new Set(current);
    if (next.has(id)) next.delete(id); else next.add(id);
    return next;
  });

  return (
    <div style={{ display: "grid", gap: 12 }}>
      <Card>
        <div className="card-head"><span className="card-title">添加订阅 / 节点</span></div>
        <div style={{ display: "flex", gap: 8, flexWrap: "wrap" }}>
          <input
            className="input"
            aria-label="订阅或节点链接"
            type={showInput ? "text" : "password"}
            autoComplete="off"
            spellCheck={false}
            disabled={busy}
            placeholder="https://…/subscribe?token=… 或 ss:// vmess:// hy2:// vless:// 等节点链接"
            value={url}
            onChange={(e) => setUrl(e.target.value)}
            onKeyDown={(e) => { if (e.key === "Enter") void add(); }}
          />
          <button className="btn ghost" aria-pressed={showInput} onClick={() => setShowInput(!showInput)}>{showInput ? "隐藏输入链接" : "显示输入链接"}</button>
          <button className="btn primary" onClick={add} disabled={busy || !url.trim()}>{busy ? "处理中…" : "导入"}</button>
        </div>
        <div className="hint" style={{ marginTop: 8 }}>
          支持 SS / VMess / Hysteria2(hy2) / TUIC / Snell / AnyTLS / VLESS / Trojan 链接、明文或 Base64 订阅，以及 Clash proxies 和 otter:// 节点。特殊传输或插件请使用 Clash 格式订阅。
        </div>
        <div className="hint" style={{ marginTop: 8 }}>链接默认隐藏凭据、路径、查询与片段；仅在主动显示后展示原文。</div>
        {err ? <div className="notice error" role="alert">{err}</div> : null}
      </Card>

      <Card>
        <div className="card-head">
          <span className="card-title">配置列表</span>
          <span className="grow" />
          <span className="hint">{loaded ? list.length + " 条" : "未载入"}</span>
          <button className="btn ghost" disabled={busy} onClick={() => void run("读取配置", load, false)}>刷新列表</button>
        </div>
        {loaded && list.length > 0 ? <div className="hint" style={{ marginBottom: 8 }}>新导入的配置会自动启用；也可点击其他配置的「启用」切换，代理页支持在内核停止时预选节点。</div> : null}
        {!loaded ? <div className="empty" role="status">{busy ? "配置加载中…" : "配置未载入，请刷新列表重试"}</div> : list.length === 0 ? <div className="empty">还没有配置,先在上面粘贴一条订阅或节点链接</div> : (
          <div className="list">
            {list.map((p) => (
              <div key={p.id} className="row profile-row">
                <span className="dot" style={{ background: active === p.id ? "var(--accent)" : "var(--card-border)" }} />
                <div className="grow">
                  <div className="name">{maskProfileName(p.name, p.url)} {active === p.id ? <span className="tag" style={{ marginLeft: 6 }}>使用中</span> : null}</div>
                  <div className="meta" style={{ overflowWrap: "anywhere" }}>
                    {p.kind === "remote" && p.url ? revealed.has(p.id) ? p.url : maskSubscriptionUrl(p.url) : "本地节点"} · {p.node_count} 节点
                    {(p.otter_links?.length ?? 0) > 0 ? ` + ${p.otter_links!.length} otter` : ""} ·{" "}
                    {new Date(p.updated_at * 1000).toLocaleString("zh-CN", { hour12: false })}
                  </div>
                </div>
                {p.kind === "remote" && p.url ? <button className="btn ghost" aria-pressed={revealed.has(p.id)} onClick={() => toggleReveal(p.id)}>{revealed.has(p.id) ? "隐藏链接" : "显示完整链接"}</button> : null}
                {active !== p.id ? (
                  <button className="btn" disabled={busy} onClick={() => void run("启用配置", () => api.profileActivate(p.id))}>启用</button>
                ) : null}
                {p.kind === "remote" ? (
                  <button className="btn ghost" disabled={busy} onClick={() => void run("更新订阅", () => api.profileRefresh(p.id))}>更新</button>
                ) : null}
                <button className="btn ghost danger" disabled={busy} onClick={() => void run("删除配置", () => api.profileDelete(p.id))}>删除</button>
              </div>
            ))}
          </div>
        )}
      </Card>
    </div>
  );
}
