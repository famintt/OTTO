import { useEffect, useMemo, useRef, useState } from "react";
import { api, on, fmtBytes, fmtDuration, type CoreStatus, type Mode, type Snapshot, type Settings, type ProxyNode } from "../ipc";
import { Card, CardHead, Icons, Ring, Segmented, Sparkline, StatCard, Toggle } from "../components/ui";
import { redactSensitiveUrls } from "../privacy";

const SAMPLES = 60;
const isGroup = (node: ProxyNode) => ["selector", "urltest", "fallback", "loadbalance", "relay"].includes(node.kind.toLowerCase().replace(/-/g, ""));
const isTestable = (node: ProxyNode) => !isGroup(node) && !["direct", "reject", "rejectdrop", "pass"].includes(node.kind.toLowerCase().replace(/-/g, ""))
  && !["DIRECT", "REJECT"].includes(node.name);
const EMPTY: Snapshot = { up_speed: 0, down_speed: 0, up_total: 0, down_total: 0, conn_count: 0, mem_bytes: 0, started_at: 0 };

export default function Home(props: { status: CoreStatus | null; mode: Mode; onMode: (m: Mode) => void; busy?: boolean }) {
  const running = props.status?.running ?? false;
  const [snap, setSnap] = useState<Snapshot>(EMPTY);
  const [sysProxy, setSysProxy] = useState(false);
  const [tun, setTun] = useState(false);
  const [ups, setUps] = useState<number[]>([]);
  const [downs, setDowns] = useState<number[]>([]);
  const [delay, setDelay] = useState<{ label: string; target?: string }>({ label: "未测试" });
  const [testing, setTesting] = useState(false);
  const [changing, setChanging] = useState(false);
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
    if (saved.revision !== settingsRevision.current && (fromEvent || settingsRevision.current >= 0)) resetDelay();
    settingsRevision.current = saved.revision;
    setSysProxy(saved.sys_proxy); setTun(saved.tun); setSettingsLoaded(true);
  };
  const [lanIp, setLanIp] = useState("—");
  const timer = useRef<number | null>(null);

  useEffect(() => {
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
    void tick();
    timer.current = window.setInterval(tick, 1000);
    return () => { alive = false; if (timer.current) window.clearInterval(timer.current); };
  }, []);

  useEffect(() => {
    let alive = true;
    void api.settingsGet().then((s) => {
      if (alive) applySettings(s);
    }).catch((e) => { if (alive) setError("设置读取失败：" + redactSensitiveUrls(String(e))); });
    return () => { alive = false; };
  }, [running]);
  useEffect(() => {
    let alive = true;
    let stop: (() => void) | null = null;
    void on<Settings>("core://settings", (saved) => { if (alive) applySettings(saved, true); }).then((unlisten) => {
      if (alive) stop = unlisten; else unlisten?.();
    }).catch((e) => { if (alive) setError("设置状态订阅失败：" + redactSensitiveUrls(String(e))); });
    return () => { alive = false; stop?.(); };
  }, []);
  useEffect(() => { void api.lanIp().then(setLanIp).catch(() => {}); }, []);
  useEffect(() => {
    resetDelay();
    return () => { delayRequest.current++; };
  }, [running, props.status?.pid, props.status?.ctl_port, props.mode]);

  const change = async (kind: "sysproxy" | "tun", value: boolean) => {
    if (pending.current) return;
    pending.current = true;
    setChanging(true); setError(null);
    try {
      if (kind === "sysproxy") {
        await api.sysProxy(value);
        setSysProxy(value);
      } else {
        const current = await api.settingsGet();
        // settings_set owns the reload and returns the applied Settings revision.
        const saved = await api.settingsSet({ ...current, tun: value });
        applySettings(saved);
      }
    } catch (e) {
      setError((kind === "tun" ? "TUN 设置失败：" : "系统代理操作失败：") + redactSensitiveUrls(String(e)));
    } finally { pending.current = false; setChanging(false); }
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
      let target = nodes.find((n) => n.group === "节点选择" && n.selected) ?? nodes.find((n) => n.selected);
      const visited = new Set<string>();
      while (target && isGroup(target) && !visited.has(target.name)) {
        visited.add(target.name);
        const members = nodes.filter((n) => n.group === target!.name);
        target = members.find((n) => n.selected) ?? (!running ? members.find(isTestable) : undefined);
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
  const mem = fmtBytes(snap.mem_bytes);
  const trafficPercent = useMemo(() => (total > 0 ? Math.min(1, snap.down_total / total) : 0), [total, snap.down_total]);
  const isAndroid = typeof navigator !== "undefined" && /Android/i.test(navigator.userAgent);
  const isMobile = typeof navigator !== "undefined" && /Android|iPhone|iPad/i.test(navigator.userAgent);
  const vpnActive = props.status?.vpn_active === true;
  const controlsBusy = changing || props.busy === true;

  return (
    <div className="grid-home">
      {error ? <div className="notice error span-12" role="alert">{error}</div> : null}
      <Card className="span-8 speed">
        <CardHead icon={Icons.speed} title="网络速度" right={<span className="hint">{running ? "实时 · 60s" : "内核未运行"}</span>} />
        <div className="speed-row">
          <div className="speed-value speed-up">↑ {up.v}<small>{up.unit}</small></div>
          <div className="speed-value speed-down">↓ {down.v}<small>{down.unit}</small></div>
        </div>
        <Sparkline up={ups.length ? ups : new Array(SAMPLES).fill(0)} down={downs.length ? downs : new Array(SAMPLES).fill(0)} />
      </Card>

      <div className="span-4 stack-2">
        <Card className="tight">
          <div className="toggle-row">
            <div className="grow">
              <div className="card-title">系统代理</div>
              <div className="hint">{isMobile ? "请查看下方 VPN 运行状态" : sysProxy ? "已启用系统代理" : "未接管"}</div>
            </div>
            <Toggle
              label="系统代理"
              on={sysProxy}
              disabled={controlsBusy || !settingsLoaded || isMobile || (!running && !sysProxy)}
              onChange={(v) => void change("sysproxy", v)}
            />
          </div>
        </Card>
        <Card className="tight">
          <div className="toggle-row">
            <div className="grow">
              <div className="card-title">{isAndroid ? "VPN / 虚拟网卡" : "虚拟网卡"}</div>
              <div className="hint">
                {isAndroid
                  ? vpnActive ? "VPN 服务已建立" : tun ? "VPN 未建立（设置已启用）" : "VPN 未建立"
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
          <Ring percent={trafficPercent} label={total ? fmtBytes(total).v : "0"} />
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
