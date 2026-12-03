import { useEffect, useRef, useState } from "react";
import { api, on, type LogLine } from "../ipc";
import { Card } from "../components/ui";

export default function Logs() {
  const [lines, setLines] = useState<LogLine[]>([]);
  const [level, setLevel] = useState("all");
  const [follow, setFollow] = useState(true);
  const box = useRef<HTMLDivElement | null>(null);

  useEffect(() => {
    void api.logs(300).then(setLines).catch(() => setLines([]));
    let un: (() => void) | null = null;
    void on<LogLine>("core://log", (l) => setLines((p) => [...p, l].slice(-1000))).then((f) => { if (f) un = f; });
    return () => { if (un) un(); };
  }, []);

  useEffect(() => {
    if (follow && box.current) box.current.scrollTop = box.current.scrollHeight;
  }, [lines, follow]);

  const view = lines.filter((l) => level === "all" || l.level.toLowerCase().startsWith(level));

  return (
    <Card>
      <div className="card-head">
        <span className="card-title">日志</span><span className="hint">{lines.length} 行</span>
        <span className="grow" />
        {["all", "info", "warning", "error"].map((l) => (
          <button key={l} className={"btn" + (level === l ? " primary" : " ghost")} style={{ padding: "3px 10px" }} onClick={() => setLevel(l)}>{l}</button>
        ))}
        <button className={"btn" + (follow ? " primary" : "")} style={{ padding: "3px 10px" }} onClick={() => setFollow(!follow)}>{follow ? "跟随中" : "已暂停"}</button>
      </div>
      <div ref={box} style={{ maxHeight: "calc(100vh - 220px)", overflowY: "auto" }}>
        {view.length === 0 ? <div className="empty">暂无日志</div> : view.map((l, i) => (
          <div key={i} className={"log-line" + (l.level === "warning" ? " warn" : l.level === "error" ? " err" : "")}>
            <span className="t">{new Date(l.ts * 1000).toLocaleTimeString("zh-CN", { hour12: false })}</span>
            {l.msg}
          </div>
        ))}
      </div>
    </Card>
  );
}
