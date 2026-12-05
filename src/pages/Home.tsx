import { useEffect, useMemo, useRef, useState } from "react";
import { api, on, fmtBytes, fmtDuration, type CoreStatus, type Mode, type Profile, type Snapshot, type Settings, type ProxyNode } from "../ipc";
import { Card, CardHead, Icons, Ring, Segmented, Sparkline, StatCard, Toggle } from "../components/ui";
import { maskProfileName, redactSensitiveUrls } from "../privacy";
import { startVisibleInterval } from "../visibility";

const SAMPLES = 60;
const isGroup = (node: ProxyNode) => ["selector", "urltest", "fallback", "loadbalance", "relay"].includes(node.kind.toLowerCase().replace(/-/g, ""));
const isTestable = (node: ProxyNode) => !isGroup(node) && !["direct", "reject", "rejectdrop", "pass"].includes(node.kind.toLowerCase().replace(/-/g, ""))
  && !["DIRECT", "REJECT"].includes(node.name);
const EMPTY: Snapshot = { up_speed: 0, down_speed: 0, up_total: 0, down_total: 0, conn_count: 0, mem_bytes: 0, started_at: 0 };

export default function Home(props: {
  status: CoreStatus | null;
  mode: Mode;
  onMode: (m: Mode) => void;
  busy?: boolean;
  onNavigate?: (page: "proxies" | "profiles") => void;
}) {
  const running = props.status?.running ?? false;
  const [snap, setSnap] = useState<Snapshot>(EMPTY);
  const [sysProxy, setSysProxy] = useState(false);
  const [tun, setTun] = useState(false);
  const [activeProfileId, setActiveProfileId] = useState(0);
  const [profileSummary, setProfileSummary] = useState<{ name: string; count: number } | null>(null);
  const [nodeSummary, setNodeSummary] = useState<{ mode: "auto" | "manual" | "none"; label: string }>({ mode: "none", label: "未选择" });
  const [summaryVersion, setSummaryVersion] = useState(0);
  const [ups, setUps] = useState<number[]>([]);
  const [downs, setDowns] = useState<number[]>([]);
  const [delay, setDelay] = useState<{ label: string; target?: string }>({ label: "未测试" });
  const [testing, setTesting] = useState(false);
  const [changingKind, setChangingKind] = useState<"sysproxy" | "tun" | null>(null);
  const changing = changingKind !== null;
  const [settingsLoaded, setSettingsLoaded] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const pending = useRef(false);
  const delayRequest = useRef(0);
  const delayPending = useRef(false);
  const resetDelay = () => {
    delayRequest.current++;
    delayPending.current = false;
    setDelay({ label: "未测试" }); setTesting(false);
  };
  const settingsRevision = useRef(-1);
  const applySettings = (saved: Settings, fromEvent = false) => {
    if (saved.revision < settingsRevision.current) return;
    if (saved.revision !== settingsRevision.current && (fromEvent || settingsRevision.current >= 0)) {
      resetDelay();
      setSummaryVersion((v) => v + 1);
    }
    settingsRevision.current = saved.revision;
    setSysProxy(saved.sys_proxy); setTun(saved.tun); setActiveProfileId(saved.active_profile); setSettingsLoaded(true);
  };
  const [lanIp, setLanIp] = useState("—");

  useEffect(() => {
    if (!running) {
      setSnap(EMPTY);
      setUps([]);
      setDowns([]);
      return;
    }
    let alive = true;
    const tick = async () => {
      try {
        const s = await api.snapshot();
        if (!alive) return;
        setSnap(s);
        setUps((p) => [...p, s.up_speed].slice(-SAMPLES));
        setDowns((p) => [...p, s.down_speed].slice(-SAMPLES));
      } catch { /* 内核未运行 */ }
    };
    const stopPoll = startVisibleInterval(() => { void tick(); }, 1000);
    return () => { alive = false; stopPoll(); };
  }, [running, props.status?.pid]);

  useEffect(() => {
    let alive = true;
    void api.settingsGet().then((s) => {
      if (alive) applySettings(s);
    }).catch((e) => { if (alive) setError("设置读取失败：" + redactSensitiveUrls(String(e))); });
    return () => { alive = false; };
  }, []);
  useEffect(() => {
    let alive = true;
    let stop: (() => void) | null = null;
    void on<Settings>("core://settings", (saved) => { if (alive) applySettings(saved, true); }).then((unlisten) => {
      if (alive) stop = unlisten; else unlisten?.();
    }).catch((e) => { if (alive) setError("设置状态订阅失败：" + redactSensitiveUrls(String(e))); });
    return () => { alive = false; stop?.(); };
  }, []);
  useEffect(() => {
    let alive = true;
    void api.lanIp().then((ip) => { if (alive) setLanIp(ip); }).catch(() => {});
    return () => { alive = false; };
  }, []);
  useEffect(() => {
    resetDelay();
    return () => { delayRequest.current++; };
  }, [running, props.status?.pid, props.status?.ctl_port, props.mode]);

  useEffect(() => {
    let alive = true;
    const loadOverview = async () => {
      try {
        const [profilesRes, nodesRes] = await Promise.allSettled([
          api.profiles(),
          running ? api.proxies() : api.nodes(),
        ]);
        if (!alive) return;
        if (profilesRes.status === "fulfilled" && Array.isArray(profilesRes.value)) {
          const profiles = profilesRes.value as Profile[];
          const active = profiles.find((p) => p.id === activeProfileId);
          setProfileSummary(active
            ? { name: maskProfileName(active.name, active.url), count: active.node_count + (active.otter_links?.length ?? 0) }
            : null);
        }
        if (nodesRes.status === "fulfilled" && Array.isArray(nodesRes.value)) {
          const list = nodesRes.value as ProxyNode[];
          const primary = list.filter((n) => n.group === "节点选择");
          const selected = primary.find((n) => n.selected) ?? list.find((n) => n.selected);
          if (!selected) {
            setNodeSummary({ mode: "none", label: "暂无可用节点" });
          } else if (selected.name === "自动选择") {
            const autoLeaf = list.find((n) => n.group === "自动选择" && n.selected);
            setNodeSummary({
              mode: "auto",
              label: running && autoLeaf ? autoLeaf.name : running ? "自动测速择优" : "启动后自动择优",
            });
          } else {
            setNodeSummary({ mode: "manual", label: selected.name });
          }
        }
      } catch { /* ignore overview read errors */ }
    };
    void loadOverview();
    return () => { alive = false; };
  }, [running, props.status?.pid, props.status?.ctl_port, activeProfileId, summaryVersion]);

  const change = async (kind: "sysproxy" | "tun", value: boolean) => {
    if (pending.current) return;
    pending.current = true;
    setChangingKind(kind); setError(null);
    try {
      if (kind === "sysproxy") {
        await api.sysProxy(value);
        setSysProxy(value);
      } else {
        // Android 的 TUN 必须先用系统授权拿到 VpnService；不先授权就会在内核启动时被回滚
        if (value && /Android/i.test(navigator.userAgent)) await api.vpnConsent();
        const current = await api.settingsGet();
        // settings_set owns the reload and returns the applied Settings revision.
        const saved = await api.settingsSet({ ...current, tun: value });
        applySettings(saved);
      }
    } catch (e) {
      setError((kind === "tun" ? "TUN 设置失败：" : "系统代理操作失败：") + redactSensitiveUrls(String(e)));
    } finally { pending.current = false; setChangingKind(null); }
  };

  const testDelay = async () => {
    if (delayPending.current || changing || props.busy) return;
    const request = ++delayRequest.current;
    delayPending.current = true;
    setTesting(true); setDelay({ label: "检测中…" });
    try {
      if (props.mode === "direct") { setDelay({ label: "直连模式" }); return; }
      const nodes = running ? await api.proxies() : await api.nodes();
      if (request !== delayRequest.current) return;
      let target = nodes.find((n) => n.group === "节点选择" && n.selected)
        ?? nodes.find((n) => n.selected)
        ?? nodes.find((n) => n.group === "节点选择" && isTestable(n))
        ?? nodes.find(isTestable);
      let autoGroupFallback: { groupName: string; sourceGroup: string; candidates: ProxyNode[] } | null = null;
      const visited = new Set<string>();
      while (target && isGroup(target) && !visited.has(target.name)) {
        visited.add(target.name);
        const members = nodes.filter((n) => n.group === target!.name);
        const picked = members.find((n) => n.selected);
        if (picked) {
          target = picked;
          continue;
        }
        const candidates = members.length > 0
          ? members.filter(isTestable)
          : nodes.filter((n) => n.group === target!.group && isTestable(n));
        if (candidates.length > 0) {
          autoGroupFallback = {
            groupName: target.name,
            sourceGroup: members.length > 0 ? target.name : target.group,
            candidates,
          };
          break;
        }
        target = undefined;
      }
      if (autoGroupFallback) {
        const results = await api.proxyDelay(autoGroupFallback.sourceGroup);
        if (request !== delayRequest.current) return;
        const candidateNames = new Set(autoGroupFallback.candidates.map((n) => n.name));
        const matched = results.filter((n) => n.group === autoGroupFallback!.sourceGroup && candidateNames.has(n.name));
        const fastest = matched
          .filter((n) => n.delay != null)
          .reduce<ProxyNode | null>((best, n) => (!best || n.delay! < best.delay! ? n : best), null);
        const fallbackNode = fastest ?? matched[0] ?? autoGroupFallback.candidates[0];
        setDelay({
          label: matched.length === 0
            ? (autoGroupFallback.candidates.every((n) => n.kind.toLowerCase() === "socks5") ? "Otter 节点需先启动内核" : "当前节点无测试结果")
            : fastest ? fastest.delay + " ms" : "测试超时",
          target: autoGroupFallback.groupName + " · " + fallbackNode.name,
        });
        return;
      }
      if (!target) { setDelay({ label: "无当前节点" }); return; }
      if (!isTestable(target)) { setDelay({ label: "当前节点不支持测速", target: target.group + " · " + target.name }); return; }
      const results = await api.proxyDelay(target.group);
      if (request !== delayRequest.current) return;
      const tested = results.find((n) => n.group === target.group && n.name === target.name);
      setDelay({
        label: !tested
          ? (target.kind.toLowerCase() === "socks5" ? "Otter 节点需先启动内核" : "当前节点无测试结果")
          : tested.delay == null ? "测试超时" : tested.delay + " ms",
        target: target.group + " · " + target.name,
      });
    } catch (e) {
      if (request === delayRequest.current) setDelay({ label: "检测失败", target: redactSensitiveUrls(String(e)) });
    } finally { if (request === delayRequest.current) { delayPending.current = false; setTesting(false); } }
  };

  const up = fmtBytes(snap.up_speed, true);
  const down = fmtBytes(snap.down_speed, true);
  const upTotal = fmtBytes(snap.up_total);
  const downTotal = fmtBytes(snap.down_total);
  const total = snap.up_total + snap.down_total;
  const totalFmt = total ? fmtBytes(total) : { v: "0", unit: "B" };
  const mem = fmtBytes(snap.mem_bytes);
  const trafficPercent = useMemo(() => (total > 0 ? Math.min(1, snap.down_total / total) : 0), [total, snap.down_total]);
  const isAndroid = typeof navigator !== "undefined" && /Android/i.test(navigator.userAgent);
  const isMobile = typeof navigator !== "undefined" && /Android|iPhone|iPad/i.test(navigator.userAgent);
  const vpnActive = props.status?.vpn_active === true;
  const controlsBusy = changing || props.busy === true;

  return (
    <div className="grid-home">
      {error ? <div className="notice error span-12" role="alert">{error}</div> : null}
      {isAndroid && running && !vpnActive ? (
        <div className="notice span-12" role="status">
          内核已运行，但 Android VPN 隧道尚未建立，设备流量尚未被代理。请开启「VPN / 虚拟网卡」或重启内核。
        </div>
      ) : null}
      <Card className="span-12 home-overview">
        <div className="home-overview-grid">
          <div className="home-overview-item">
            <div className="stat-label"><span className="icon-badge">{Icons.profiles}</span>当前订阅</div>
            <div className="home-overview-value">{profileSummary ? profileSummary.name : "未启用订阅"}</div>
            <div className="stat-sub">{profileSummary ? `${profileSummary.count} 个节点` : "请先在订阅页导入并启用配置"}</div>
          </div>
          <div className="home-overview-item">
            <div className="stat-label"><span className="icon-badge">{Icons.proxy}</span>当前节点</div>
            <div className="home-overview-value">
              {nodeSummary.mode !== "none" ? <span className="tag" style={{ marginRight: 6 }}>{nodeSummary.mode === "auto" ? "自动" : "手动"}</span> : null}
              <span>{nodeSummary.label}</span>
            </div>
            <div className="stat-sub">{running ? "实时出站状态" : "内核未运行，可提前预选"}</div>
          </div>
          <div className="home-overview-actions">
            <button type="button" className="btn" onClick={() => props.onNavigate?.("proxies")}>切换节点</button>
            <button type="button" className="btn ghost" onClick={() => props.onNavigate?.("profiles")}>管理订阅</button>
          </div>
        </div>
      </Card>
      <Card className="span-8 speed">
        <CardHead icon={Icons.speed} title="网络速度" right={<span className="hint">{running ? "实时 · 60s" : "内核未运行"}</span>} />
        <div className="speed-row">
          <div className="speed-value speed-up">↑ {up.v}<small>{up.unit}</small></div>
          <div className="speed-value speed-down">↓ {down.v}<small>{down.unit}</small></div>
        </div>
        <Sparkline up={ups.length ? ups : new Array(SAMPLES).fill(0)} down={downs.length ? downs : new Array(SAMPLES).fill(0)} />
      </Card>

      <div className={isMobile ? "span-4" : "span-4 stack-2"}>
        {/* 安卓/iOS 没有可接管的系统代理，整块卡片只在桌面端出现 */}
        {!isMobile && (
          <Card className="tight">
            <div className="toggle-row">
              <div className="grow">
                <div className="card-title">系统代理</div>
                <div className="hint">{changingKind === "sysproxy" ? "系统代理切换中…" : sysProxy ? "已启用系统代理" : "未接管"}</div>
              </div>
              <Toggle
                label="系统代理"
                on={sysProxy}
                disabled={controlsBusy || !settingsLoaded || (!running && !sysProxy)}
                onChange={(v) => void change("sysproxy", v)}
              />
            </div>
          </Card>
        )}
        <Card className="tight">
          <div className="toggle-row">
            <div className="grow">
              <div className="card-title">{isAndroid ? "VPN / 虚拟网卡" : "虚拟网卡"}</div>
              <div className="hint">
                {changingKind === "tun"
                  ? "正在切换虚拟网卡…"
                  : isAndroid
                    ? vpnActive ? "VPN 服务已建立" : tun ? "VPN 未建立（设置已启用）" : "VPN 未建立（启动内核时将自动开启）"
                    : isMobile ? "此平台的 VPN 支持尚未验证" : tun ? running ? "TUN 已启用" : "TUN 设置已启用，启动时建立" : "TUN 设置已关闭（Windows 启用需管理员）"}
              </div>
            </div>
            <Toggle
              label="TUN 设置"
              on={tun}
              disabled={controlsBusy || !settingsLoaded || (isMobile && !isAndroid)}
              onChange={(v) => void change("tun", v)}
            />
          </div>
        </Card>
      </div>

      <Card className="span-4">
        <CardHead title="出站模式" />
        <Segmented<Mode>
          value={props.mode}
          onChange={props.onMode}
          disabled={controlsBusy}
          options={[{ value: "rule", label: "规则" }, { value: "global", label: "全局" }, { value: "direct", label: "直连" }]}
        />
      </Card>

      <StatCard className="span-4" icon={Icons.globe} label="内网 IP" value={<span className="stat-value sm">{lanIp}</span>} sub={running ? "本机局域网地址" : "内核未运行"} />

      <StatCard className="span-4" icon={Icons.link} label="活跃连接" value={<>{snap.conn_count}<span className="hint"> Connections</span></>} sub="每秒刷新" />

      <Card className="span-4">
        <CardHead title="流量统计" />
        <div className="traffic-row">
          <Ring percent={trafficPercent} label={totalFmt.v} sub={totalFmt.unit} />
          <div className="grow">
            <div className="stat-sub">↑ 上传 <b>{upTotal.v} {upTotal.unit}</b></div>
            <div className="stat-sub">↓ 下载 <b>{downTotal.v} {downTotal.unit}</b></div>
          </div>
        </div>
      </Card>

      <Card className="span-4 tight">
        <div className="stat-label"><span className="icon-badge">{Icons.pulse}</span>网络检测</div>
        <div style={{ display: "flex", alignItems: "baseline", gap: 8, marginTop: 4 }}>
          <span className="stat-value sm">{delay.label}</span>
          <span style={{ flex: 1 }} />
          <button
            className="btn ghost" style={{ padding: "2px 8px" }}
            disabled={testing || controlsBusy}
            onClick={() => void testDelay()}
          >{testing ? "检测中…" : "重新检测"}</button>
        </div>
        {delay.target ? <div className="hint" role={delay.label === "检测失败" ? "alert" : undefined} style={{ overflowWrap: "anywhere" }}>{delay.target}</div> : null}
      </Card>

      <Card className="span-4 tight">
        <div className="dual-stat">
          <div>
            <div className="stat-label"><span className="icon-badge">{Icons.chip}</span>内存信息</div>
            <div className="stat-value sm">{mem.v} <span className="hint">{mem.unit}</span></div>
            <div className="stat-sub">内核进程占用</div>
          </div>
          <div>
            <div className="stat-label"><span className="icon-badge">{Icons.clock}</span>启动时间</div>
            <div className="stat-value sm">{snap.started_at ? new Date(snap.started_at * 1000).toLocaleTimeString("zh-CN", { hour12: false }) : "--:--:--"}</div>
            <div className="stat-sub">{running ? "已运行 " + fmtDuration(props.status?.uptime_secs ?? 0) : "未启动"}</div>
          </div>
        </div>
      </Card>
    </div>
  );
}
