import { useEffect, useRef, useState } from "react";
import { api, type ProxyNode } from "../ipc";
import { Card } from "../components/ui";
import { redactSensitiveUrls } from "../privacy";

export default function Proxies() {
  const [nodes, setNodes] = useState<ProxyNode[]>([]);
  const [loading, setLoading] = useState(true);
  const [running, setRunning] = useState(false);
  const [testing, setTesting] = useState(false);
  const [selecting, setSelecting] = useState(false);
  const [ready, setReady] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [tested, setTested] = useState<Set<string>>(new Set());
  const pending = useRef(false);

  const readNodes = async () => {
    const status = await api.coreStatus();
    setRunning(status.running);
    // A live controller failure must never become an offline preview.
    const next = status.running ? await api.proxies() : await api.nodes();
    setNodes(next); setReady(true);
  };

  const load = async () => {
    if (pending.current) return;
    pending.current = true;
    setLoading(true); setReady(false); setError(null); setNodes([]); setTested(new Set());
    try { await readNodes(); }
    catch (e) { setError("代理列表读取失败：" + redactSensitiveUrls(String(e))); }
    finally { pending.current = false; setLoading(false); }
  };
  useEffect(() => { void load(); }, []);

  const busy = loading || testing || selecting;
  const canSelect = ready && !busy;
  const nodeKey = (group: string, name: string) => JSON.stringify([group, name]);

  const select = async (node: ProxyNode) => {
    if (!canSelect || node.selectable === false || pending.current) return;
    pending.current = true;
    setSelecting(true); setError(null);
    try {
      await api.proxySelect(node.group, node.name);
      setReady(false); setNodes([]);
      try { await readNodes(); }
      catch (e) { setError("节点切换已提交，但代理列表读取失败：" + redactSensitiveUrls(String(e))); }
    } catch (e) { setError("节点选择失败：" + redactSensitiveUrls(String(e))); }
    finally { pending.current = false; setSelecting(false); }
  };

  const groups = Array.from(new Set(nodes.map((n) => n.group)));
  const isGroupKind = (k: string) => k === "Selector" || k === "URLTest" || k === "Fallback" || k === "LoadBalance" || k === "Direct";
  const realNodes = new Set(nodes.filter((n) => !isGroupKind(n.kind) && n.name !== "自动选择").map((n) => n.name));

  const testAll = async (group: string) => {
    if (!running || !canSelect || pending.current) return;
    pending.current = true;
    setTesting(true); setError(null);
    try {
      const res = await api.proxyDelay(group);
      setTested((prev) => new Set([...prev, ...res.map((r) => nodeKey(r.group, r.name))]));
      setNodes((prev) => prev.map((n) => {
        const hit = res.find((r) => r.group === n.group && r.name === n.name);
        return hit ? { ...n, delay: hit.delay } : n;
      }));
    } catch (e) { setError("延迟测试失败：" + redactSensitiveUrls(String(e))); }
    finally { pending.current = false; setTesting(false); }
  };

  return (
    <div style={{ display: "grid", gap: 12 }}>
      <Card>
        <div style={{ display: "flex", alignItems: "center", gap: 10 }}>
          <div className="card-title">代理节点</div>
          <span className="hint">{groups.length} 组 · {realNodes.size} 节点 · {running ? "内核运行中" : "内核未运行（可预选，下次启动生效）"}</span>
          <span style={{ flex: 1 }} />
          <button className="btn" onClick={() => void load()} disabled={busy}>{loading ? "读取中…" : "刷新"}</button>
        </div>
      </Card>

      {error ? <div className="notice error" role="alert">{error}</div> : null}
      {groups.length === 0 && ready && !loading ? (
        <Card><div className="empty">{running ? "运行中的内核未返回代理节点，请检查配置后刷新。" : "还没有可用节点。请到「订阅」页导入并「启用」配置；已有订阅可先更新后重试。"}</div></Card>
      ) : null}

      {groups.map((g) => (
        <Card key={g}>
          <div className="card-head">
            <span className="card-title">{g}</span>
            <span className="grow" />
            <button className="btn ghost" disabled={!running || !canSelect} onClick={() => void testAll(g)}>
              {testing ? "测速中…" : "延迟测试"}
            </button>
          </div>
          <div className="list">
            {nodes.filter((n) => n.group === g).map((n) => (
              <button
                type="button"
                key={nodeKey(n.group, n.name)}
                className="row proxy-node"
                aria-label={"选择节点 " + n.name + "（" + n.group + "）"}
                aria-pressed={n.selected}
                disabled={!canSelect || n.selectable === false}
                title={n.selectable === false ? "此组自动选择，请在「节点选择」组切换" : undefined}
                onClick={() => void select(n)}
              >
                <span className="dot" style={{ background: n.selected ? "var(--accent)" : "var(--card-border)" }} />
                <span className="grow">
                  <span className="name">{n.name}</span>
                  <span className="meta">{n.kind}</span>
                </span>
                {n.selected ? <span className="tag">{running ? "当前" : "下次启动"}</span> : null}
                <span className="delay" style={{ color: n.delay == null ? "var(--text-dim)" : n.delay < 200 ? "var(--ok)" : n.delay < 500 ? "var(--warn)" : "var(--err)" }}>
                  {n.delay != null ? n.delay + "ms" : tested.has(nodeKey(n.group, n.name)) ? "超时" : "—"}
                </span>
              </button>
            ))}
          </div>
        </Card>
      ))}
    </div>
  );
}
