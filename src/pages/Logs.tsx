import { useEffect, useMemo, useRef, useState } from "react";
import { api, on, type LogLine } from "../ipc";
import { Card } from "../components/ui";

const MAX_VISIBLE_LOGS = 400;

export default function Logs() {
  const [lines, setLines] = useState<LogLine[]>([]);
  const [level, setLevel] = useState("all");
  const [query, setQuery] = useState("");
  const [follow, setFollow] = useState(true);
  const [copied, setCopied] = useState(false);
  const box = useRef<HTMLDivElement | null>(null);
  const copyTimer = useRef<number | null>(null);

  useEffect(() => {
    let alive = true;
    void api.logs(300).then((items) => { if (alive) setLines(items); }).catch(() => { if (alive) setLines([]); });
    let un: (() => void) | null = null;
    void on<LogLine>("core://log", (l) => {
      if (alive) setLines((p) => [...p, l].slice(-1000));
    }).then((f) => {
      if (!alive) f?.();
      else un = f;
    }).catch(() => undefined);
    return () => {
      alive = false;
      un?.();
      if (copyTimer.current) window.clearTimeout(copyTimer.current);
    };
  }, []);

  const needle = query.trim().toLowerCase();
  const view = useMemo(() => lines.filter((l) => {
    if (level !== "all" && !l.level.toLowerCase().startsWith(level)) return false;
    if (!needle) return true;
    return (l.level + " " + l.msg).toLowerCase().includes(needle);
  }), [lines, level, needle]);
  const visibleLines = useMemo(() => view.slice(-MAX_VISIBLE_LOGS), [view]);

  useEffect(() => {
    if (follow && box.current) box.current.scrollTop = box.current.scrollHeight;
  }, [visibleLines, follow]);

  const copyVisible = async () => {
    if (view.length === 0) return;
    const text = view
      .map((l) => `${new Date(l.ts * 1000).toLocaleTimeString("zh-CN", { hour12: false })} [${l.level}] ${l.msg}`)
      .join("\n");
    try {
      if (navigator.clipboard && typeof navigator.clipboard.writeText === "function") {
        await navigator.clipboard.writeText(text);
      } else {
        const area = document.createElement("textarea");
        area.value = text;
        area.style.position = "fixed";
        area.style.opacity = "0";
        document.body.appendChild(area);
        area.select();
        document.execCommand?.("copy");
        document.body.removeChild(area);
      }
      setCopied(true);
      if (copyTimer.current) window.clearTimeout(copyTimer.current);
      copyTimer.current = window.setTimeout(() => setCopied(false), 1800);
    } catch { /* ignore clipboard permission error */ }
  };

  return (
    <Card>
      <div className="card-head" style={{ flexWrap: "wrap" }}>
        <span className="card-title">日志</span>
        <span className="hint">{needle || level !== "all" ? `${view.length} / ${lines.length} 行` : `${lines.length} 行`}</span>
        <span className="grow" />
        <input
          className="input"
          style={{ width: "min(200px, 100%)" }}
          aria-label="搜索日志"
          placeholder="搜索日志"
          value={query}
          onChange={(e) => setQuery(e.target.value)}
        />
        {["all", "info", "warning", "error"].map((l) => (
          <button type="button" key={l} className={"btn" + (level === l ? " primary" : " ghost")} style={{ padding: "3px 10px" }} onClick={() => setLevel(l)}>{l}</button>
        ))}
        <button type="button" className={"btn" + (follow ? " primary" : "")} style={{ padding: "3px 10px" }} onClick={() => setFollow(!follow)}>{follow ? "跟随中" : "已暂停"}</button>
        <button type="button" className="btn ghost" style={{ padding: "3px 10px" }} disabled={view.length === 0} onClick={() => void copyVisible()}>{copied ? "已复制" : "复制"}</button>
        <button type="button" className="btn ghost danger" style={{ padding: "3px 10px" }} disabled={lines.length === 0} onClick={() => setLines([])}>清空</button>
      </div>
      <div ref={box} style={{ maxHeight: "calc(100vh - 220px)", overflowY: "auto" }}>
        {view.length > MAX_VISIBLE_LOGS ? (
          <div className="hint" style={{ padding: "2px 0 6px" }}>
            仅显示最新 {MAX_VISIBLE_LOGS} / {view.length} 行，请使用搜索筛选
          </div>
        ) : null}
        {visibleLines.length === 0 ? <div className="empty">暂无日志</div> : visibleLines.map((l, i) => {
          const lv = l.level.toLowerCase();
          return (
            <div key={i} className={"log-line" + (lv.startsWith("warn") ? " warn" : lv.startsWith("err") ? " err" : "")}>
              <span className="t">{new Date(l.ts * 1000).toLocaleTimeString("zh-CN", { hour12: false })}</span>
              {l.msg}
            </div>
          );
        })}
      </div>
    </Card>
  );
}
