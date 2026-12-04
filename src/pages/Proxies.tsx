import { useEffect, useRef, useState } from "react";
import { api, on, type CoreStatus, type Profile, type ProxyNode, type Settings } from "../ipc";
import { Card } from "../components/ui";
import { redactSensitiveUrls } from "../privacy";

const sessionKey = (status: CoreStatus) => JSON.stringify([status.running, status.pid, status.ctl_port]);
const nodeKey = (group: string, name: string) => JSON.stringify([group, name]);
const settingsKey = (saved: Settings) => JSON.stringify(Object.entries(saved)
  .filter(([key]) => key !== "revision" && key !== "proxy_selections").sort(([a], [b]) => a.localeCompare(b)));
const selectionsKey = (saved: Settings) => JSON.stringify(Object.entries(saved.proxy_selections).sort(([a], [b]) => a.localeCompare(b)));
// Names and timestamps can be reused by an updated subscription. Compare its actual content as well.
const profileKey = (profile: Profile | undefined) => JSON.stringify(profile && [profile.id, profile.updated_at, profile.nodes, profile.otter_links, profile.clash_yaml]);
type Measurement = { kind: string; delay: number | null; tested: boolean };

export default function Proxies() {
  const [nodes, setNodes] = useState<ProxyNode[]>([]);
  const [loading, setLoading] = useState(true);
  const [running, setRunning] = useState(false);
  const [testing, setTesting] = useState<string | null>(null);
  const [selecting, setSelecting] = useState<string | null>(null);
  const [ready, setReady] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [message, setMessage] = useState<string | null>(null);
  const [tested, setTested] = useState<Set<string>>(new Set());
  const pending = useRef(false);
  const requestId = useRef(0);
  const settingsSnapshot = useRef<Settings | null>(null);
  const session = useRef<string | null>(null);
  const selection = useRef<{ request: number; name: string } | null>(null);
  const measurements = useRef(new Map<string, Measurement>());
  const measurementContext = useRef<string | null>(null);

  const readNodes = async (request: number, statusHint?: CoreStatus) => {
    const [status, saved, profiles] = await Promise.all([
      statusHint ? Promise.resolve(statusHint) : api.coreStatus(), api.settingsGet(), api.profiles(),
    ]);
    if (request !== requestId.current) return;
    // A settings event can arrive before an older settings_get response.
    if (!settingsSnapshot.current || saved.revision >= settingsSnapshot.current.revision) settingsSnapshot.current = saved;
    const currentSettings = settingsSnapshot.current;
    session.current = sessionKey(status);
    setRunning(status.running);
    const context = JSON.stringify([settingsKey(currentSettings), profileKey(profiles?.find((p) => p.id === currentSettings.active_profile)), session.current]);
    if (context !== measurementContext.current) {
      measurements.current.clear();
      measurementContext.current = context;
    }
    // A live controller failure must never become an offline preview.
    const next = status.running ? await api.proxies() : await api.nodes();
    if (request !== requestId.current) return;
    const members = new Map(next.map((n) => [nodeKey(n.group, n.name), n.kind]));
    for (const [key, measurement] of measurements.current) {
      if (members.get(key) !== measurement.kind) measurements.current.delete(key);
    }
    const restored = next.map((n) => {
      const measurement = measurements.current.get(nodeKey(n.group, n.name));
      return measurement ? { ...n, delay: measurement.delay } : n;
    });
    setNodes(restored);
    setTested(new Set([...measurements.current].filter(([, value]) => value.tested).map(([key]) => key)));
    setReady(true);
    return { nodes: restored, running: status.running };
  };

  const load = async (statusHint?: CoreStatus) => {
    const request = ++requestId.current;
    pending.current = true;
    selection.current = null;
    setLoading(true); setReady(false); setTesting(null); setSelecting(null);
    setError(null); setMessage(null); setNodes([]); setTested(new Set());
    try { await readNodes(request, statusHint); }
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
      const previous = settingsSnapshot.current;
      if (previous && saved.revision <= previous.revision) return;
      settingsSnapshot.current = saved;
      // proxy_select emits its saved settings before the command resolves. Let that command
      // own its confirmation and errors instead of cancelling it with a second list request.
      const ownSelection = selection.current;
      if (previous && ownSelection?.request === requestId.current
        && settingsKey(previous) === settingsKey(saved) && selectionsKey(previous) !== selectionsKey(saved)
        && saved.proxy_selections[String(saved.active_profile)] === ownSelection.name) return;
      void load();
    });
    void subscribe<CoreStatus>("core://status", (status) => {
      const key = sessionKey(status);
      if (key !== session.current) {
        // Remember the event immediately, including while its list request is pending.
        session.current = key;
        void load(status);
      }
    });
    void load();
    return () => { alive = false; requestId.current++; selection.current = null; stops.forEach((stop) => stop()); };
  }, []);

  const busy = loading || testing !== null || selecting !== null;
  const canSelect = ready && !busy;

  const select = async (node: ProxyNode) => {
    if (!canSelect || node.selectable === false || pending.current) return;
    const request = ++requestId.current;
    pending.current = true;
    selection.current = { request, name: node.name };
    setSelecting(nodeKey(node.group, node.name)); setError(null); setMessage("正在切换至 " + node.name + "…");
    try {
      await api.proxySelect(node.group, node.name);
      if (request !== requestId.current) return;
      try {
        const confirmed = await readNodes(request);
        if (request !== requestId.current || !confirmed) return;
        if (!confirmed.nodes.some((n) => n.group === node.group && n.name === node.name && n.selected)) {
          setMessage(null); setError("节点切换已提交，但未确认所选节点，请刷新后重试。");
        } else {
          setMessage(confirmed.running ? "已切换至 " + node.name : "已预选 " + node.name + "，下次启动生效。");
        }
      } catch (e) {
        if (request === requestId.current) {
          setReady(false); setNodes([]); setTested(new Set()); setMessage(null);
          setError("节点切换已提交，但代理列表读取失败：" + redactSensitiveUrls(String(e)));
        }
      }
    } catch (e) { if (request === requestId.current) { setMessage(null); setError("节点选择失败：" + redactSensitiveUrls(String(e))); } }
    finally {
      if (request === requestId.current) { pending.current = false; selection.current = null; setSelecting(null); }
    }
  };

  const groups = Array.from(new Set(nodes.map((n) => n.group))).sort((a, b) =>
    Number(nodes.some((n) => n.group === b && n.selectable !== false)) - Number(nodes.some((n) => n.group === a && n.selectable !== false)));
  const isTestable = (n: ProxyNode) => !["selector", "urltest", "fallback", "loadbalance", "relay", "direct", "reject", "rejectdrop", "pass"].includes(n.kind.toLowerCase().replace(/-/g, ""))
    && !["DIRECT", "REJECT"].includes(n.name);
  const realNodes = new Set(nodes.filter(isTestable).map((n) => n.name));

  const testAll = async (group: string) => {
    if (!canSelect || pending.current) return;
    const targets = new Map(nodes.filter((n) => n.group === group && isTestable(n)).map((n) => [nodeKey(n.group, n.name), n]));
    if (targets.size === 0) return;
    const request = ++requestId.current;
    pending.current = true;
    setTesting(group); setError(null); setMessage(null);
    for (const [key, node] of targets) measurements.current.set(key, { kind: node.kind, delay: null, tested: false });
    setTested((prev) => new Set([...prev].filter((key) => !targets.has(key))));
    setNodes((prev) => prev.map((n) => targets.has(nodeKey(n.group, n.name)) ? { ...n, delay: null } : n));
    try {
      const res = await api.proxyDelay(group);
      if (request !== requestId.current) return;
      const results = new Map(res.filter((r) => r.group === group && targets.has(nodeKey(r.group, r.name)))
        .map((r) => [nodeKey(r.group, r.name), r]));
      for (const [key, result] of results) measurements.current.set(key, { kind: targets.get(key)!.kind, delay: result.delay, tested: true });
      setTested((prev) => new Set([...prev, ...results.keys()]));
      setNodes((prev) => prev.map((n) => targets.has(nodeKey(n.group, n.name)) ? { ...n, delay: results.get(nodeKey(n.group, n.name))?.delay ?? null } : n));
      const missing = Array.from(targets.values()).filter((n) => !results.has(nodeKey(n.group, n.name)));
      if (missing.length > 0) {
        setError(missing.every((n) => n.kind.toLowerCase() === "socks5")
          ? missing.length + " 个 Otter 节点需要先启动内核才能测速，其余节点已测完。"
          : "延迟测试未返回部分节点的结果，请刷新节点后重试。");
      }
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
      {message ? <div className="notice" role="status">{message}</div> : null}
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
          {nodes.filter((n) => n.group === g).every((n) => n.selectable === false) ? <div className="hint">自动组由内核管理，请在「节点选择」组手动切换节点。</div> : null}
          <div className="list">
            {nodes.filter((n) => n.group === g).map((n) => (
              <button
                type="button"
                key={nodeKey(n.group, n.name)}
                className="row proxy-node"
                aria-label={"选择节点 " + n.name + "（" + n.group + "）"}
                aria-pressed={n.selected}
                aria-busy={selecting === nodeKey(n.group, n.name)}
                disabled={!canSelect || n.selectable === false}
                title={n.selectable === false ? "此组自动选择，请在「节点选择」组切换" : undefined}
                onClick={() => void select(n)}
              >
                <span className="dot" style={{ background: n.selected ? "var(--accent)" : "var(--card-border)" }} />
                <span className="grow">
                  <span className="name">{n.name}</span>
                  <span className="meta">{n.kind}</span>
                </span>
                {selecting === nodeKey(n.group, n.name) ? <span className="tag">切换中…</span> : n.selected ? <span className="tag">{running ? "当前" : "下次启动"}</span> : null}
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
