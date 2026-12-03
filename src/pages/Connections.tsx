import { useEffect, useState } from "react";
import { api, fmtBytes, type Connection } from "../ipc";
import { Card } from "../components/ui";

export default function Connections() {
  const [rows, setRows] = useState<Connection[]>([]);
  const [q, setQ] = useState("");

  useEffect(() => {
    let alive = true;
    const tick = async () => { try { const r = await api.connections(); if (alive) setRows(r); } catch { if (alive) setRows([]); } };
    void tick();
    const t = window.setInterval(tick, 2000);
    return () => { alive = false; window.clearInterval(t); };
  }, []);

  const view = rows.filter((r) => (q ? (r.host + r.rule + r.chain).toLowerCase().includes(q.toLowerCase()) : true));

  return (
    <Card>
      <div className="card-head">
        <span className="card-title">连接</span>
        <span className="hint">{rows.length} 条</span>
        <span className="grow" />
        <input className="input" style={{ width: 220 }} placeholder="搜索主机 / 规则 / 链路" value={q} onChange={(e) => setQ(e.target.value)} />
      </div>
      {view.length === 0 ? <div className="empty">暂无活动连接</div> : (
        <div className="list">
          {view.map((r) => (
            <div key={r.id} className="row">
              <div className="grow">
                <div className="name">{r.host}</div>
                <div className="meta">{r.rule} → {r.chain}</div>
              </div>
              <span className="delay">↑ {fmtBytes(r.up).v}{fmtBytes(r.up).unit}</span>
              <span className="delay">↓ {fmtBytes(r.down).v}{fmtBytes(r.down).unit}</span>
            </div>
          ))}
        </div>
      )}
    </Card>
  );
}
