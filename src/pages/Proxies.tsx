import { useEffect, useRef, useState } from "react";
import { api, on, type CoreStatus, type ProxyNode, type Settings } from "../ipc";
import { Card } from "../components/ui";
import { redactSensitiveUrls } from "../privacy";

export default function Proxies() {
  const [nodes, setNodes] = useState<ProxyNode[]>([]);
  const [loading, setLoading] = useState(true);
  const [running, setRunning] = useState(false);
  const [testing, setTesting] = useState<string | null>(null);
  const [selecting, setSelecting] = useState(false);
  const [ready, setReady] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [tested, setTested] = useState<Set<string>>(new Set());
  const pending = useRef(false);
  const requestId = useRef(0);
  const settingsRevision = useRef(-1);
  const session = useRef<string | null>(null);
  const sessionKey = (status: CoreStatus) => JSON.stringify([status.running, status.pid, status.ctl_port]);

  const readNodes = async (request: number) => {
    const status = await api.coreStatus();
    if (request !== requestId.current) return;
    session.current = sessionKey(status);
    setRunning(status.running);
    // A live controller failure must never become an offline preview.
    const next = status.running ? await api.proxies() : await api.nodes();
    if (request !== requestId.current) return;
    setNodes(next); setReady(true);
  };

  const load = async () => {
    const request = ++requestId.current;
    pending.current = true;
    setLoading(true); setReady(false); setTesting(null); setSelecting(false);
    setError(null); setNodes([]); setTested(new Set());
    try { await readNodes(request); }
    catch (e) { if (request === requestId.current) setError("代理列表读取失败：" + redactSensitiveUrls(String(e))); }
    finally { if (request === requestId.current) { pending.current = false; setLoading(false); } }
  };
  useEffect(() => {
    let alive = true;
    const stops: (() => void)[] = [];
    const subscribe = async <T,>(event: string, apply: (value: T) => void) => {
      try {
        const stop = await on<T>(event, (value) => { if (alive) apply(value); });
        if (!alive) stop?.(); else if (stop) stops.push(stop);
      } catch (e) { if (alive) setError("代理状态订阅失败：" + redactSensitiveUrls(String(e))); }
    };
    void subscribe<Settings>("core://settings", (saved) => {
      if (saved.revision <= settingsRevision.current) return;
      settingsRevision.current = saved.revision;
      void load();
    });
    void subscribe<CoreStatus>("core://status", (status) => {
      if (sessionKey(status) !== session.current) void load();
    });
    void load();
    return () => { alive = false; requestId.current++; stops.forEach((stop) => stop()); };
  }, []);

  const busy = loading || testing !== null || selecting;
  const canSelect = ready && !busy;
  const nodeKey = (group: string, name: string) => JSON.stringify([group, name]);

  const select = async (node: ProxyNode) => {
    if (!canSelect || node.selectable === false || pending.current) return;
    const request = ++requestId.current;
    pending.current = true;
    setSelecting(true); setError(null);
    try {
      await api.proxySelect(node.group, node.name);
      if (request !== requestId.current) return;
      setReady(false); setNodes([]); setTested(new Set());
      try { await readNodes(request); }
      catch (e) { if (request === requestId.current) setError("节点切换已提交，但代理列表读取失败：" + redactSensitiveUrls(String(e))); }
    } catch (e) { if (request === requestId.current) setError("节点选择失败：" + redactSensitiveUrls(String(e))); }
    finally { if (request === requestId.current) { pending.current = false; setSelecting(false); } }
  };

  const groups = Array.from(new Set(nodes.map((n) => n.group)));
  const isTestable = (n: ProxyNode) => !["selector", "urltest", "fallback", "loadbalance", "relay", "direct", "reject", "rejectdrop", "pass"].includes(n.kind.toLowerCase().replace(/-/g, ""))
    && !["DIRECT", "REJECT"].includes(n.name);
  const realNodes = new Set(nodes.filter(isTestable).map((n) => n.name));

  const testAll = async (group: string) => {
    if (!canSelect || pending.current) return;
    const targets = new Set(nodes.filter((n) => n.group === group && isTestable(n)).map((n) => nodeKey(n.group, n.name)));
    if (targets.size === 0) return;
    const request = ++requestId.current;
    pending.current = true;
    setTesting(group); setError(null);
    setTested((prev) => new Set([...prev].filter((key) => !targets.has(key))));
    setNodes((prev) => prev.map((n) => n.group === group ? { ...n, delay: null } : n));
    try {
      const res = await api.proxyDelay(group);
      if (request !== requestId.current) return;
      const results = new Map(res.filter((r) => r.group === group && targets.has(nodeKey(r.group, r.name)))
        .map((r) => [nodeKey(r.group, r.name), r]));
      setTested((prev) => new Set([...prev, ...results.keys()]));
      setNodes((prev) => prev.map((n) => n.group === group ? { ...n, delay: results.get(nodeKey(n.group, n.name))?.delay ?? null } : n));
      if (results.size < targets.size) setError("延迟测试未返回部分节点的结果，请刷新节点后重试。");
    } catch (e) { if (request === requestId.current) setError("延迟测试失败：" + redactSensitiveUrls(String(e))); }
    finally { if (request === requestId.current) { pending.current = false; setTesting(null); } }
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
            <button className="btn ghost" disabled={!canSelect || !nodes.some((n) => n.group === g && isTestable(n))} onClick={() => void testAll(g)}>
              {testing === g ? "测速中…" : "延迟测试"}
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
