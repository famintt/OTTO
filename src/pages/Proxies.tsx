import { useEffect, useMemo, useRef, useState } from "react";
import { api, on, type CoreStatus, type Profile, type ProxyNode, type Settings } from "../ipc";
import { Card, Icons, Segmented } from "../components/ui";
import { redactSensitiveUrls } from "../privacy";

const PRIMARY_GROUP = "节点选择";
const AUTO_GROUP = "自动选择";

const sessionKey = (status: CoreStatus) => JSON.stringify([status.running, status.pid, status.ctl_port]);
const nodeKey = (group: string, name: string) => JSON.stringify([group, name]);
const settingsKey = (saved: Settings) => JSON.stringify(Object.entries(saved)
  .filter(([key]) => key !== "revision" && key !== "proxy_selections").sort(([a], [b]) => a.localeCompare(b)));
const selectionsKey = (saved: Settings) => JSON.stringify(Object.entries(saved.proxy_selections).sort(([a], [b]) => a.localeCompare(b)));
// Names and timestamps can be reused by an updated subscription. Compare its actual content as well.
const profileKey = (profile: Profile | undefined) => JSON.stringify(profile && [profile.id, profile.updated_at, profile.nodes, profile.otter_links, profile.clash_yaml]);
const isTestable = (n: ProxyNode) => !["selector", "urltest", "fallback", "loadbalance", "relay", "direct", "reject", "rejectdrop", "pass"]
  .includes(n.kind.toLowerCase().replace(/-/g, ""))
  && !["DIRECT", "REJECT"].includes(n.name);
const isOtterNode = (n: ProxyNode) => n.kind.toLowerCase() === "socks5";
const delayColor = (delay: number | null) =>
  delay == null ? "var(--text-dim)" : delay < 200 ? "var(--ok)" : delay < 500 ? "var(--warn)" : "var(--err)";
const delayText = (delay: number | null, isTested: boolean) =>
  delay != null ? delay + "ms" : isTested ? "超时" : "—";

type Measurement = { kind: string; delay: number | null; tested: boolean };
type SortMode = "default" | "delay";

export default function Proxies() {
  const [nodes, setNodes] = useState<ProxyNode[]>([]);
  const [loading, setLoading] = useState(true);
  const [running, setRunning] = useState(false);
  const [testing, setTesting] = useState<string | null>(null);
  const [testingNode, setTestingNode] = useState<string | null>(null);
  const [selecting, setSelecting] = useState<string | null>(null);
  const [ready, setReady] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [message, setMessage] = useState<string | null>(null);
  const [tested, setTested] = useState<Set<string>>(new Set());
  const [manualOpen, setManualOpen] = useState(false);
  const [query, setQuery] = useState("");
  const [sortMode, setSortMode] = useState<SortMode>("default");
  const pending = useRef(false);
  const requestId = useRef(0);
  const settingsSnapshot = useRef<Settings | null>(null);
  const session = useRef<string | null>(null);
  const selection = useRef<{ request: number; name: string; inRpc: boolean } | null>(null);
  const deferredStatus = useRef<CoreStatus | null>(null);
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
      setManualOpen(false);
      setQuery("");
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
    deferredStatus.current = null;
    setLoading(true); setReady(false); setTesting(null); setTestingNode(null); setSelecting(null);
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
      if (key === session.current) return;
      // Android switching to another Otter node restarts the core inside proxy_select.
      // Let the in-flight RPC settle first so its confirmation or error is never swallowed.
      if (selection.current?.request === requestId.current && selection.current.inRpc) {
        deferredStatus.current = status;
        return;
      }
      // Remember the event immediately, including while its list request is pending.
      session.current = key;
      void load(status);
    });
    void load();
    return () => {
      alive = false;
      requestId.current++;
      selection.current = null;
      deferredStatus.current = null;
      stops.forEach((stop) => stop());
    };
  }, []);

  const busy = loading || testing !== null || testingNode !== null || selecting !== null;
  const canSelect = ready && !busy;

  const select = async (node: ProxyNode) => {
    if (!canSelect || node.selectable === false || pending.current) return;
    const request = ++requestId.current;
    pending.current = true;
    deferredStatus.current = null;
    selection.current = { request, name: node.name, inRpc: true };
    setSelecting(nodeKey(node.group, node.name)); setError(null); setMessage("正在切换至 " + node.name + "…");
    try {
      await api.proxySelect(node.group, node.name);
      if (selection.current?.request === request) selection.current.inRpc = false;
      if (request !== requestId.current) return;
      deferredStatus.current = null;
      try {
        const confirmed = await readNodes(request);
        if (request !== requestId.current || !confirmed) return;
        if (!confirmed.nodes.some((n) => n.group === node.group && n.name === node.name && n.selected)) {
          setMessage(null); setError("节点切换已提交，但未确认所选节点，请刷新后重试。");
        } else {
          setManualOpen(false);
          setMessage(confirmed.running ? "已切换至 " + node.name : "已预选 " + node.name + "，下次启动生效。");
        }
      } catch (e) {
        if (request === requestId.current) {
          setReady(false); setNodes([]); setTested(new Set()); setMessage(null);
          setError("节点切换已提交，但代理列表读取失败：" + redactSensitiveUrls(String(e)));
        }
      }
    } catch (e) {
      if (selection.current?.request === request) selection.current.inRpc = false;
      if (request === requestId.current) {
        setMessage(null);
        setError("节点选择失败：" + redactSensitiveUrls(String(e)));
        const changed = deferredStatus.current;
        deferredStatus.current = null;
        if (changed && sessionKey(changed) !== session.current) {
          try { await readNodes(request, changed); }
          catch { /* keep the primary selection failure visible */ }
        }
      }
    } finally {
      if (request === requestId.current) {
        pending.current = false;
        selection.current = null;
        deferredStatus.current = null;
        setSelecting(null);
      }
    }
  };

  const groups = useMemo(() => Array.from(new Set(nodes.map((n) => n.group))).sort((a, b) => {
    if (a === PRIMARY_GROUP) return -1;
    if (b === PRIMARY_GROUP) return 1;
    return Number(nodes.some((n) => n.group === b && n.selectable !== false))
      - Number(nodes.some((n) => n.group === a && n.selectable !== false));
  }), [nodes]);
  const realNodes = useMemo(() => new Set(nodes.filter(isTestable).map((n) => n.name)), [nodes]);
  const primaryGroup = useMemo(() => (groups.includes(PRIMARY_GROUP)
    ? PRIMARY_GROUP
    : groups.find((g) => nodes.some((n) => n.group === g && n.selectable !== false)) ?? null), [groups, nodes]);
  const primaryMembers = useMemo(() => (primaryGroup ? nodes.filter((n) => n.group === primaryGroup) : []), [nodes, primaryGroup]);
  const autoEntry = useMemo(() => primaryMembers.find((n) => n.name === AUTO_GROUP) ?? null, [primaryMembers]);
  const manualRows = useMemo(() => primaryMembers.filter((n) => n.name !== AUTO_GROUP), [primaryMembers]);
  const selectedMember = useMemo(() => primaryMembers.find((n) => n.selected) ?? null, [primaryMembers]);
  const backendIsAuto = Boolean(autoEntry && selectedMember?.name === autoEntry.name);
  const backendIsManual = Boolean(selectedMember && (!autoEntry || selectedMember.name !== autoEntry.name));
  const activeMode: "auto" | "manual" = backendIsAuto && !manualOpen ? "auto" : "manual";

  const autoGroupMembers = useMemo(() => nodes.filter((n) => n.group === AUTO_GROUP), [nodes]);
  const autoPickedNode = useMemo(() => autoGroupMembers.find((n) => n.selected) ?? null, [autoGroupMembers]);
  const autoPickedPrimary = useMemo(() => (autoPickedNode
    ? primaryMembers.find((n) => n.name === autoPickedNode.name) ?? null
    : null), [autoPickedNode, primaryMembers]);
  const autoPickedDelay = autoPickedPrimary ? autoPickedPrimary.delay : (autoPickedNode?.delay ?? null);
  const autoPickedTested = autoPickedPrimary
    ? tested.has(nodeKey(autoPickedPrimary.group, autoPickedPrimary.name))
    : (autoPickedNode ? tested.has(nodeKey(autoPickedNode.group, autoPickedNode.name)) : false);
  const bestMeasured = useMemo(() => manualRows
    .filter((n) => isTestable(n) && n.delay != null)
    .reduce<ProxyNode | null>((best, n) => (!best || n.delay! < best.delay! ? n : best), null), [manualRows]);

  const primaryHasTestable = useMemo(() => primaryMembers.some(isTestable), [primaryMembers]);
  const extraGroups = useMemo(() => (primaryGroup
    ? groups.filter((g) => g !== primaryGroup && g !== AUTO_GROUP)
    : groups), [groups, primaryGroup]);

  const autoSwitching = Boolean(autoEntry && selecting === nodeKey(autoEntry.group, autoEntry.name));
  const manualSwitching = Boolean(
    selecting
    && (!autoEntry || selecting !== nodeKey(autoEntry.group, autoEntry.name))
    && primaryMembers.some((n) => nodeKey(n.group, n.name) === selecting),
  );

  const needle = query.trim().toLowerCase();
  const visibleManualRows = useMemo(() => manualRows
    .map((node, index) => ({ node, index }))
    .filter(({ node }) => {
      if (!needle) return true;
      const hay = (node.name + " " + node.kind + (isOtterNode(node) ? " otter" : "")).toLowerCase();
      return hay.includes(needle);
    })
    .sort((a, b) => {
      if (sortMode !== "delay") return a.index - b.index;
      const ad = a.node.delay;
      const bd = b.node.delay;
      if (ad != null && bd != null) return ad !== bd ? ad - bd : a.index - b.index;
      if (ad != null) return -1;
      if (bd != null) return 1;
      return a.index - b.index;
    })
    .map(({ node }) => node), [manualRows, needle, sortMode]);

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

  const testOne = async (node: ProxyNode) => {
    if (!canSelect || !isTestable(node) || pending.current) return;
    const key = nodeKey(node.group, node.name);
    const request = ++requestId.current;
    pending.current = true;
    setTestingNode(key); setError(null); setMessage(null);
    measurements.current.set(key, { kind: node.kind, delay: null, tested: false });
    setTested((prev) => {
      const next = new Set(prev);
      next.delete(key);
      return next;
    });
    setNodes((prev) => prev.map((n) => nodeKey(n.group, n.name) === key ? { ...n, delay: null } : n));
    try {
      const delay = await api.proxyDelayOne(node.group, node.name);
      if (request !== requestId.current) return;
      measurements.current.set(key, { kind: node.kind, delay, tested: true });
      setTested((prev) => new Set([...prev, key]));
      setNodes((prev) => prev.map((n) => nodeKey(n.group, n.name) === key ? { ...n, delay } : n));
    } catch (e) {
      if (request === requestId.current) setError("节点测速失败：" + redactSensitiveUrls(String(e)));
    } finally {
      if (request === requestId.current) { pending.current = false; setTestingNode(null); }
    }
  };

  const chooseAuto = () => {
    if (!canSelect || !autoEntry) return;
    if (backendIsAuto) {
      setManualOpen(false);
      setError(null);
      return;
    }
    void select(autoEntry);
  };

  const chooseManual = () => {
    if (!canSelect) return;
    if (backendIsAuto) setManualOpen(true);
    setError(null);
  };

  const renderNodeCard = (n: ProxyNode) => {
    const key = nodeKey(n.group, n.name);
    const isRowSelecting = selecting === key;
    const isRowTesting = testingNode === key;
    const testable = isTestable(n);
    const otter = isOtterNode(n);
    return (
      <div key={key} className={"proxy-node-card" + (n.selected ? " selected" : "")}>
        <button
          type="button"
          className="proxy-node-main"
          aria-label={"选择节点 " + n.name + "（" + n.group + "）"}
          aria-pressed={n.selected}
          aria-busy={isRowSelecting}
          disabled={!canSelect || n.selectable === false}
          title={n.selectable === false ? "此组自动选择，请在「节点选择」组切换" : undefined}
          onClick={() => void select(n)}
        >
          <div className="proxy-node-card-top">
            <span className="dot" style={{ background: n.selected ? "var(--accent)" : "var(--card-border)" }} />
            <span className="name">{n.name}</span>
            {isRowSelecting
              ? <span className="tag">切换中…</span>
              : n.selected
                ? <span className="tag">{running ? "当前" : "下次启动"}</span>
                : null}
          </div>
          <div className="proxy-node-card-meta">
            <span className="meta">{n.kind}</span>
            {otter ? <span className="tag otter">Otter</span> : null}
            <span className="grow" />
            <span className="delay" style={{ color: delayColor(n.delay) }}>
              {isRowTesting ? "测速中…" : delayText(n.delay, tested.has(key))}
            </span>
          </div>
        </button>
        {testable ? (
          <button
            type="button"
            className="proxy-node-ping"
            aria-label={"测速 " + n.name}
            title="测试此节点延迟"
            disabled={!canSelect || isRowTesting}
            onClick={() => void testOne(n)}
          >
            {isRowTesting ? "…" : Icons.pulse}
          </button>
        ) : null}
      </div>
    );
  };

  return (
    <div style={{ display: "grid", gap: 12 }}>
      <Card>
        <div className="proxies-head">
          <div className="grow">
            <div className="card-title">代理组</div>
            <div className="hint">{realNodes.size} 节点 · {running ? "内核运行中" : "内核未运行（可预选，下次启动生效）"}</div>
          </div>
          <div className="proxies-actions">
            {primaryGroup ? (
              <button
                type="button"
                className="btn ghost"
                disabled={!canSelect || !primaryHasTestable}
                onClick={() => void testAll(primaryGroup)}
              >
                {testing === primaryGroup ? "测速中…" : "延迟测试"}
              </button>
            ) : null}
            <button type="button" className="btn" onClick={() => void load()} disabled={busy}>{loading ? "读取中…" : "刷新"}</button>
          </div>
        </div>
      </Card>

      {error ? <div className="notice error" role="alert">{error}</div> : null}
      {message ? <div className="notice" role="status">{message}</div> : null}
      {groups.length === 0 && ready && !loading ? (
        <Card><div className="empty">{running ? "运行中的内核未返回代理节点，请检查配置后刷新。" : "还没有可用节点。请到「订阅」页导入并「启用」配置；已有订阅可先更新后重试。"}</div></Card>
      ) : null}

      {primaryGroup && primaryMembers.length > 0 ? (
        <>
          <div className="proxy-mode-grid" role="group" aria-label="代理模式">
            <button
              type="button"
              className={"card proxy-mode-card" + (activeMode === "auto" ? " active" : "")}
              aria-pressed={activeMode === "auto"}
              aria-busy={autoSwitching}
              disabled={!canSelect || !autoEntry}
              onClick={chooseAuto}
            >
              <div className="proxy-mode-top">
                <span className={"icon-badge proxy-mode-icon" + (activeMode === "auto" ? " active" : "")}>{Icons.bolt}</span>
                <span className="proxy-mode-title">自动</span>
                <span className="grow" />
                {autoSwitching
                  ? <span className="tag">切换中…</span>
                  : backendIsAuto && activeMode === "auto"
                    ? <span className="tag">{running ? "当前" : "下次启动"}</span>
                    : backendIsAuto
                      ? <span className="tag muted">{running ? "生效中" : "已预选"}</span>
                      : null}
              </div>
              <div className="proxy-mode-desc">
                {!autoEntry
                  ? "当前配置无自动分组"
                  : running
                    ? autoPickedNode
                      ? "自动测速择优 · 当前优选"
                      : "自动测速择优 · 内核自动择优"
                    : "自动测速择优 · 启动后自动选择低延迟节点"}
              </div>
              <div className="proxy-mode-foot">
                <span className="proxy-mode-current">
                  {!autoEntry
                    ? "暂不可用"
                    : running && autoPickedNode
                      ? autoPickedNode.name
                      : !running && bestMeasured
                        ? "当前最低：" + bestMeasured.name
                        : "URLTest 自动测速"}
                </span>
                {running && autoPickedNode && (autoPickedDelay != null || autoPickedTested) ? (
                  <span className="delay" style={{ color: delayColor(autoPickedDelay) }}>
                    {autoPickedDelay != null ? autoPickedDelay + " ms" : "超时"}
                  </span>
                ) : !running && bestMeasured ? (
                  <span className="delay" style={{ color: delayColor(bestMeasured.delay) }}>
                    {bestMeasured.delay} ms
                  </span>
                ) : null}
              </div>
            </button>

            <button
              type="button"
              className={"card proxy-mode-card" + (activeMode === "manual" ? " active" : "")}
              aria-pressed={activeMode === "manual"}
              aria-busy={manualSwitching}
              disabled={!canSelect}
              onClick={chooseManual}
            >
              <div className="proxy-mode-top">
                <span className={"icon-badge proxy-mode-icon" + (activeMode === "manual" ? " active" : "")}>{Icons.sliders}</span>
                <span className="proxy-mode-title">手动</span>
                <span className="grow" />
                {manualSwitching
                  ? <span className="tag">切换中…</span>
                  : backendIsManual
                    ? <span className="tag">{running ? "已启用" : "已预选"}</span>
                    : activeMode === "manual"
                      ? <span className="tag muted">待选节点</span>
                      : null}
              </div>
              <div className="proxy-mode-desc">
                {backendIsManual && selectedMember
                  ? "手动指定出口 · 当前节点"
                  : activeMode === "manual"
                    ? "点击下方列表选择具体节点"
                    : "手动指定出口 · 点击展开具体节点"}
              </div>
              <div className="proxy-mode-foot">
                <span className="proxy-mode-current">
                  {backendIsManual && selectedMember
                    ? selectedMember.name
                    : manualRows.length + " 个可选节点"}
                </span>
                {backendIsManual && selectedMember
                  && (selectedMember.delay != null || tested.has(nodeKey(selectedMember.group, selectedMember.name))) ? (
                    <span className="delay" style={{ color: delayColor(selectedMember.delay) }}>
                      {selectedMember.delay != null ? selectedMember.delay + " ms" : "超时"}
                    </span>
                  ) : null}
              </div>
            </button>
          </div>

          {activeMode === "manual" ? (
            <Card>
              <div className="proxy-manual-toolbar">
                <div className="proxy-manual-heading">
                  <span className="card-title">可选节点</span>
                  <span className="hint">
                    {needle ? `${visibleManualRows.length} / ${manualRows.length} 项` : `${manualRows.length} 项`}
                  </span>
                </div>
                <div className="proxy-manual-controls">
                  <input
                    className="input proxy-search"
                    aria-label="搜索节点"
                    placeholder="搜索节点或协议"
                    value={query}
                    onChange={(e) => setQuery(e.target.value)}
                  />
                  <Segmented<SortMode>
                    value={sortMode}
                    onChange={setSortMode}
                    options={[
                      { value: "default", label: "默认" },
                      { value: "delay", label: "延迟升序" },
                    ]}
                  />
                </div>
              </div>
              {backendIsAuto ? (
                <div className="hint" style={{ marginBottom: 8 }}>当前仍为自动模式，请选择一个节点以切换到手动模式。</div>
              ) : null}
              {manualRows.length === 0 ? (
                <div className="empty">当前配置没有可手动选择的节点</div>
              ) : visibleManualRows.length === 0 ? (
                <div className="empty">未找到匹配的节点</div>
              ) : (
                <div className="proxy-node-grid">
                  {visibleManualRows.map(renderNodeCard)}
                </div>
              )}
            </Card>
          ) : null}
        </>
      ) : null}

      {extraGroups.map((g) => (
        <Card key={g}>
          <div className="card-head">
            <span className="card-title">{g}</span>
            <span className="grow" />
            <button
              type="button"
              className="btn ghost"
              disabled={!canSelect || !nodes.some((n) => n.group === g && isTestable(n))}
              onClick={() => void testAll(g)}
            >
              {testing === g ? "测速中…" : "延迟测试"}
            </button>
          </div>
          {nodes.filter((n) => n.group === g).every((n) => n.selectable === false)
            ? <div className="hint">自动组由内核管理，请在「节点选择」组手动切换节点。</div>
            : null}
          <div className="proxy-node-grid">
            {nodes.filter((n) => n.group === g).map(renderNodeCard)}
          </div>
        </Card>
      ))}
    </div>
  );
}
