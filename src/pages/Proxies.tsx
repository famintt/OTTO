import { useEffect, useState } from "react";
import { api, type ProxyNode } from "../ipc";
import { Card } from "../components/ui";

export default function Proxies() {
  const [nodes, setNodes] = useState<ProxyNode[]>([]);
  const [loading, setLoading] = useState(true);
  const [running, setRunning] = useState(false);
  const [testing, setTesting] = useState(false);
  const [tested, setTested] = useState<Set<string>>(new Set());

  const load = async () => {
    setLoading(true);
    try {
      const st = await api.coreStatus();
      setRunning(st.running);
      if (st.running) {
        const fromCore = await api.proxies();
        setNodes(fromCore.length ? fromCore : await api.nodes());
      } else {
        setNodes(await api.nodes());
      }
    } catch { setNodes([]); }
    setLoading(false);
  };
  useEffect(() => { void load(); }, []);

  const groups = Array.from(new Set(nodes.map((n) => n.group)));
  const isGroupKind = (k: string) => k === "Selector" || k === "URLTest" || k === "Fallback" || k === "LoadBalance" || k === "Direct";
  const realNodes = new Set(nodes.filter((n) => !isGroupKind(n.kind) && n.name !== "自动选择").map((n) => n.name));

  const testAll = async (group: string) => {
    setTesting(true);
    try {
      const res = await api.proxyDelay(group);
      setTested((prev) => new Set([...prev, ...res.map((r) => r.name)]));
      setNodes((prev) => prev.map((n) => {
        const hit = res.find((r) => r.name === n.name);
        return hit ? { ...n, delay: hit.delay } : n;
      }));
    } catch { /* ignore */ }
    setTesting(false);
  };

  return (
    <div style={{ display: "grid", gap: 12 }}>
      <Card>
        <div style={{ display: "flex", alignItems: "center", gap: 10 }}>
          <div className="card-title">代理节点</div>
          <span className="hint">{groups.length} 组 · {realNodes.size} 节点 · {running ? "内核运行中" : "内核未运行(仅预览)"}</span>
          <span style={{ flex: 1 }} />
          <button className="btn" onClick={load} disabled={loading}>{loading ? "读取中…" : "刷新"}</button>
        </div>
      </Card>

      {groups.length === 0 && !loading ? (
        <Card><div className="empty">还没有节点。先去「订阅」页导入订阅或粘贴节点链接。</div></Card>
      ) : null}

      {groups.map((g) => (
        <Card key={g}>
          <div className="card-head">
            <span className="card-title">{g}</span>
            <span className="grow" />
            <button className="btn ghost" disabled={!running || testing} onClick={() => void testAll(g)}>
              {testing ? "测速中…" : "延迟测试"}
            </button>
          </div>
          <div className="list">
            {nodes.filter((n) => n.group === g).map((n) => (
              <div
                key={n.group + n.name}
                className="row"
                onClick={async () => {
                  if (!running) return;
                  try { await api.proxySelect(n.group, n.name); } catch { /* ignore */ }
                  await load();
                }}
              >
                <span className="dot" style={{ background: n.selected ? "var(--accent)" : "var(--card-border)" }} />
                <div className="grow">
                  <div className="name">{n.name}</div>
                  <div className="meta">{n.kind}</div>
                </div>
                {n.selected ? <span className="tag">当前</span> : null}
                <span className="delay" style={{ color: n.delay == null ? "var(--text-dim)" : n.delay < 200 ? "var(--ok)" : n.delay < 500 ? "var(--warn)" : "var(--err)" }}>
                  {n.delay != null ? n.delay + "ms" : tested.has(n.name) ? "超时" : "—"}
                </span>
              </div>
            ))}
          </div>
        </Card>
      ))}
    </div>
  );
}
