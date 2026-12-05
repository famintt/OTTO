import { memo, useEffect, useRef } from "react";

export function Card(props: { className?: string; children: React.ReactNode }) {
  return <div className={"card " + (props.className ?? "")}>{props.children}</div>;
}

export function CardHead(props: { icon?: React.ReactNode; title: string; right?: React.ReactNode }) {
  return (
    <div className="card-head">
      {props.icon ? <span className="icon-badge">{props.icon}</span> : null}
      <span className="card-title">{props.title}</span>
      <span className="grow" />
      {props.right}
    </div>
  );
}

export function Toggle(props: { on: boolean; onChange?: (v: boolean) => void; disabled?: boolean; label?: string }) {
  const disabled = props.disabled;
  return (
    <button
      type="button"
      aria-pressed={props.on}
      aria-label={props.label}
      disabled={disabled}
      className={"toggle" + (props.on ? " on" : "") + (disabled ? " disabled" : "")}
      onClick={() => { if (!disabled) props.onChange?.(!props.on); }}
    />
  );
}

export function Segmented<T extends string>(props: { value: T; options: { value: T; label: string }[]; onChange?: (v: T) => void; disabled?: boolean }) {
  return (
    <div className="segmented">
      {props.options.map((o) => (
        <button key={o.value} type="button" disabled={props.disabled} className={o.value === props.value ? "on" : ""} onClick={() => props.onChange?.(o.value)}>
          {o.label}
        </button>
      ))}
    </div>
  );
}

export function StatCard(props: { icon?: React.ReactNode; label: string; value: React.ReactNode; sub?: React.ReactNode; className?: string; onClick?: () => void }) {
  return (
    <div className={"card " + (props.className ?? "")} onClick={props.onClick} style={props.onClick ? { cursor: "pointer" } : undefined}>
      <div className="stat-label">
        {props.icon ? <span className="icon-badge">{props.icon}</span> : null}
        {props.label}
      </div>
      <div className="stat-value">{props.value}</div>
      {props.sub ? <div className="stat-sub">{props.sub}</div> : null}
    </div>
  );
}

/** 60-point canvas sparkline with area fill; two series. */
export const Sparkline = memo(function Sparkline(props: { up: number[]; down: number[]; height?: number }) {
  const ref = useRef<HTMLCanvasElement | null>(null);
  useEffect(() => {
    if (typeof document !== "undefined" && document.hidden) return;
    const cv = ref.current;
    if (!cv) return;
    const dpr = window.devicePixelRatio || 1;
    const w = cv.clientWidth;
    const h = cv.clientHeight || props.height || 92;
    if (w <= 0 || h <= 0) return;
    cv.width = Math.max(1, Math.floor(w * dpr));
    cv.height = Math.max(1, Math.floor(h * dpr));
    const ctx = cv.getContext("2d");
    if (!ctx) return;
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    ctx.clearRect(0, 0, w, h);
    const css = getComputedStyle(document.documentElement);
    const upColor = css.getPropertyValue("--speed-up").trim() || "#39c5bb";
    const downColor = css.getPropertyValue("--speed-down").trim() || "#7c8cff";
    const max = Math.max(1, ...props.up, ...props.down);
    const pad = 4;
    // 网格基线,空数据时也有结构感
    const grid = css.getPropertyValue("--card-border").trim() || "rgba(0,0,0,0.08)";
    ctx.save();
    ctx.setLineDash([3, 5]);
    ctx.lineWidth = 1;
    ctx.strokeStyle = grid;
    for (const f of [0.25, 0.5, 0.75]) {
      const y = pad + f * (h - pad * 2);
      ctx.beginPath();
      ctx.moveTo(pad, y);
      ctx.lineTo(w - pad, y);
      ctx.stroke();
    }
    ctx.restore();
    const draw = (data: number[], color: string, fill: string) => {
      if (data.length < 2) return;
      const step = (w - pad * 2) / Math.max(1, data.length - 1);
      ctx.beginPath();
      data.forEach((v, i) => {
        const x = pad + i * step;
        const y = h - pad - (v / max) * (h - pad * 2);
        if (i === 0) ctx.moveTo(x, y); else ctx.lineTo(x, y);
      });
      ctx.strokeStyle = color;
      ctx.lineWidth = 1.8;
      ctx.lineJoin = "round";
      ctx.stroke();
      ctx.lineTo(pad + (data.length - 1) * step, h);
      ctx.lineTo(pad, h);
      ctx.closePath();
      const grad = ctx.createLinearGradient(0, 0, 0, h);
      grad.addColorStop(0, fill);
      grad.addColorStop(1, "transparent");
      ctx.fillStyle = grad;
      ctx.fill();
    };
    draw(props.down, downColor, "rgba(124,140,255,0.20)");
    draw(props.up, upColor, "rgba(57,197,187,0.22)");
  }, [props.up, props.down, props.height]);
  return <canvas ref={ref} className="spark-wrap" style={{ width: "100%", height: props.height ?? 92, display: "block" }} />;
});

export function Ring(props: { percent: number; size?: number; label?: string; sub?: string }) {
  const size = props.size ?? 62;
  const r = size / 2 - 4;
  const c = 2 * Math.PI * r;
  const p = Math.max(0, Math.min(1, props.percent));
  return (
    <div style={{ position: "relative", width: size, height: size }}>
      <svg className="ring" width={size} height={size}>
        <circle cx={size / 2} cy={size / 2} r={r} fill="none" stroke="var(--card-border)" strokeWidth="5" />
        <circle
          cx={size / 2} cy={size / 2} r={r} fill="none" stroke="var(--accent)" strokeWidth="5"
          strokeLinecap="round" strokeDasharray={c} strokeDashoffset={c * (1 - p)}
          style={{ transition: "stroke-dashoffset 300ms ease" }}
        />
      </svg>
      <div style={{ position: "absolute", inset: 0, display: "flex", flexDirection: "column", alignItems: "center", justifyContent: "center", lineHeight: 1.15 }}>
        <span style={{ fontSize: 11, fontWeight: 600, color: "var(--text-2)" }}>{props.label ?? ""}</span>
        {props.sub ? <span style={{ fontSize: 9.5, color: "var(--text-dim)" }}>{props.sub}</span> : null}
      </div>
    </div>
  );
}

export const Icons = {
  home: (<svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round"><path d="M3 10.5 12 3l9 7.5" /><path d="M5 9.5V21h14V9.5" /></svg>),
  proxy: (<svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round"><circle cx="12" cy="12" r="9" /><path d="M3 12h18M12 3c2.5 2.5 3.8 5.6 3.8 9S14.5 18.5 12 21c-2.5-2.5-3.8-5.6-3.8-9S9.5 5.5 12 3z" /></svg>),
  profiles: (<svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round"><path d="M4 5h16v14H4z" /><path d="M4 9h16" /></svg>),
  conn: (<svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round"><path d="M8 12h8" /><circle cx="5" cy="12" r="2.4" /><circle cx="19" cy="12" r="2.4" /></svg>),
  rules: (<svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round"><path d="M4 6h16M4 12h10M4 18h13" /></svg>),
  logs: (<svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round"><path d="M6 3h9l3 3v15H6z" /><path d="M9 9h6M9 13h6M9 17h4" /></svg>),
  settings: (<svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round"><circle cx="12" cy="12" r="3.2" /><path d="M12 3v2.2M12 18.8V21M3 12h2.2M18.8 12H21M5.6 5.6l1.6 1.6M16.8 16.8l1.6 1.6M18.4 5.6l-1.6 1.6M7.2 16.8l-1.6 1.6" /></svg>),
  speed: (<svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round"><path d="M3 17l5-6 4 3 4-7 5 5" /></svg>),
  globe: (<svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8"><circle cx="12" cy="12" r="9" /><path d="M3 12h18M12 3c2.5 3 2.5 15 0 18M12 3c-2.5 3-2.5 15 0 18" /></svg>),
  link: (<svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round"><path d="M10 13a5 5 0 0 0 7 0l2-2a5 5 0 0 0-7-7l-1 1" /><path d="M14 11a5 5 0 0 0-7 0l-2 2a5 5 0 0 0 7 7l1-1" /></svg>),
  chip: (<svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8"><rect x="7" y="7" width="10" height="10" rx="2" /><path d="M10 3v4M14 3v4M10 17v4M14 17v4M3 10h4M3 14h4M17 10h4M17 14h4" /></svg>),
  pulse: (<svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round"><path d="M3 12h4l2 6 4-14 2 8h6" /></svg>),
  clock: (<svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round"><circle cx="12" cy="12" r="9" /><path d="M12 7v5l3 2" /></svg>),
  bolt: (<svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.9" strokeLinecap="round" strokeLinejoin="round"><path d="M13 2 4.5 13.5H12L11 22l8.5-11.5H12L13 2z" /></svg>),
  sliders: (<svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.9" strokeLinecap="round" strokeLinejoin="round"><path d="M4 6h10M18 6h2M4 12h4M12 12h8M4 18h12M20 18h0" /><circle cx="16" cy="6" r="2" /><circle cx="10" cy="12" r="2" /><circle cx="18" cy="18" r="2" /></svg>),
};
