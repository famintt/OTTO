import { useEffect, useMemo, useRef, useState } from "react";
import { api, fmtBytes, fmtDuration, type CoreStatus, type Mode, type Snapshot } from "../ipc";
import { Card, CardHead, Icons, Ring, Segmented, Sparkline, StatCard, Toggle } from "../components/ui";

const SAMPLES = 60;
const EMPTY: Snapshot = { up_speed: 0, down_speed: 0, up_total: 0, down_total: 0, conn_count: 0, mem_bytes: 0, started_at: 0 };

export default function Home(props: { status: CoreStatus | null; mode: Mode; onMode: (m: Mode) => void }) {
  const [snap, setSnap] = useState<Snapshot>(EMPTY);
  const [sysProxy, setSysProxy] = useState(false);
  const [tun, setTun] = useState(false);
  const [ups, setUps] = useState<number[]>([]);
  const [downs, setDowns] = useState<number[]>([]);
  const [delay, setDelay] = useState<number | null>(null);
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
    void api.settingsGet().then((s) => { setSysProxy(s.sys_proxy); setTun(s.tun); }).catch(() => {});
    void api.lanIp().then(setLanIp).catch(() => {});
  }, []);

  const up = fmtBytes(snap.up_speed, true);
  const down = fmtBytes(snap.down_speed, true);
  const upTotal = fmtBytes(snap.up_total);
  const downTotal = fmtBytes(snap.down_total);
  const total = snap.up_total + snap.down_total;
  const mem = fmtBytes(snap.mem_bytes);
  const trafficPercent = useMemo(() => (total > 0 ? Math.min(1, snap.down_total / total) : 0), [total, snap.down_total]);
  const running = props.status?.running ?? false;
  // 手机端没有「系统代理」概念,流量由 VPN 接管
  const isMobile = typeof navigator !== "undefined" && /Android|iPhone|iPad/i.test(navigator.userAgent);

  return (
    <div className="grid-home">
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
              <div className="hint">{isMobile ? "手机端由 VPN 接管" : sysProxy ? "已接管 Windows 代理" : "未接管"}</div>
            </div>
            <Toggle
              on={sysProxy}
              disabled={!running || isMobile}
              onChange={async (v) => {
                setSysProxy(v);
                try { await api.sysProxy(v); } catch { setSysProxy(!v); }
              }}
            />
          </div>
        </Card>
        <Card className="tight">
          <div className="toggle-row">
            <div className="grow">
              <div className="card-title">虚拟网卡</div>
              <div className="hint">
                {tun ? (isMobile ? "VPN 已接管全部流量" : "TUN 已开启(需管理员)") : "TUN 关闭"}
              </div>
            </div>
            <Toggle
              on={tun}
              disabled={!running}
              onChange={async (v) => {
                setTun(v);
                try {
                  const s = await api.settingsGet();
                  await api.settingsSet({ ...s, tun: v });
                  // 改了 tun 必须重建配置并重启内核(Android 上还会顺带申请 tun fd)
                  await api.coreRestart();
                } catch {
                  setTun(!v);
                }
              }}
            />
          </div>
        </Card>
      </div>

      <Card className="span-4">
        <CardHead title="出站模式" />
        <Segmented<Mode>
          value={props.mode}
          onChange={props.onMode}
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
          <span className="stat-value sm">{delay == null ? "未测试" : delay + " ms"}</span>
          <span style={{ flex: 1 }} />
          <button
            className="btn ghost" style={{ padding: "2px 8px" }}
            onClick={async () => {
              try { const list = await api.proxyDelay(); setDelay(list.find((n) => n.selected)?.delay ?? null); } catch { setDelay(null); }
            }}
          >重新检测</button>
        </div>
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
