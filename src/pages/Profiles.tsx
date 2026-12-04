import { useEffect, useState } from "react";
import { api, type Profile } from "../ipc";
import { Card } from "../components/ui";

export default function Profiles() {
  const [list, setList] = useState<Profile[]>([]);
  const [url, setUrl] = useState("");
  const [busy, setBusy] = useState(false);
  const [err, setErr] = useState<string | null>(null);
  const [active, setActive] = useState(0);

  const load = async () => {
    try { setList(await api.profiles()); } catch { setList([]); }
    try { setActive((await api.settingsGet()).active_profile); } catch { setActive(0); }
  };
  useEffect(() => { void load(); }, []);

  const add = async () => {
    const v = url.trim();
    if (!v) return;
    setBusy(true); setErr(null);
    try { await api.profileAdd(v); setUrl(""); await load(); }
    catch (e) { setErr(String(e)); }
    finally { setBusy(false); }
  };

  return (
    <div style={{ display: "grid", gap: 12 }}>
      <Card>
        <div className="card-head"><span className="card-title">添加订阅 / 节点</span></div>
        <div style={{ display: "flex", gap: 8 }}>
          <input
            className="input"
            placeholder="https://…/subscribe?token=… 或 tuic:// snell:// anytls:// vless:// 链接"
            value={url}
            onChange={(e) => setUrl(e.target.value)}
            onKeyDown={(e) => { if (e.key === "Enter") void add(); }}
          />
          <button className="btn primary" onClick={add} disabled={busy}>{busy ? "导入中…" : "导入"}</button>
        </div>
        <div className="hint" style={{ marginTop: 8 }}>
          支持 TUIC / Snell / AnyTLS / VLESS(含 Reality、WS、gRPC)与 Clash 格式订阅(?format=clash,proxies 原样交给内核,vmess/hysteria2/ss 等也能用),以及 otter:// 节点(订阅里夹带的会自动拉起 otter 二级内核)。
        </div>
        {err ? <div className="hint" style={{ color: "var(--err)", marginTop: 8 }}>{err}</div> : null}
      </Card>

      <Card>
        <div className="card-head">
          <span className="card-title">配置列表</span>
          <span className="grow" />
          <span className="hint">{list.length} 条</span>
        </div>
        {list.length === 0 ? <div className="empty">还没有配置,先在上面粘贴一条订阅或节点链接</div> : (
          <div className="list">
            {list.map((p) => (
              <div key={p.id} className="row">
                <span className="dot" style={{ background: active === p.id ? "var(--accent)" : "var(--card-border)" }} />
                <div className="grow">
                  <div className="name">{p.name} {active === p.id ? <span className="tag" style={{ marginLeft: 6 }}>使用中</span> : null}</div>
                  <div className="meta">
                    {p.kind === "remote" ? (p.url ?? "") : "本地节点"} · {p.node_count} 节点
                    {(p.otter_links?.length ?? 0) > 0 ? ` + ${p.otter_links!.length} otter` : ""} ·{" "}
                    {new Date(p.updated_at * 1000).toLocaleString("zh-CN", { hour12: false })}
                  </div>
                </div>
                {active !== p.id ? (
                  <button className="btn" onClick={async () => { await api.profileActivate(p.id).catch(() => {}); await load(); }}>启用</button>
                ) : null}
                {p.kind === "remote" ? (
                  <button className="btn ghost" onClick={async () => { setBusy(true); try { await api.profileRefresh(p.id); await load(); } catch (e) { setErr(String(e)); } finally { setBusy(false); } }}>更新</button>
                ) : null}
                <button className="btn ghost danger" onClick={async () => { await api.profileDelete(p.id).catch(() => {}); await load(); }}>删除</button>
              </div>
            ))}
          </div>
        )}
      </Card>
    </div>
  );
}
