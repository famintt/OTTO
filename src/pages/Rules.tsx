import { useEffect, useState } from "react";
import { api } from "../ipc";
import { Card } from "../components/ui";

export default function Rules() {
  const [rows, setRows] = useState<string[]>([]);
  const [q, setQ] = useState("");

  useEffect(() => { void api.rules().then(setRows).catch(() => setRows([])); }, []);
  const view = rows.filter((r) => (q ? r.toLowerCase().includes(q.toLowerCase()) : true));

  return (
    <Card>
      <div className="card-head">
        <span className="card-title">规则</span><span className="hint">{rows.length} 条</span>
        <span className="grow" />
        <input className="input" style={{ width: 240 }} placeholder="搜索规则" value={q} onChange={(e) => setQ(e.target.value)} />
      </div>
      {view.length === 0 ? <div className="empty">内核未运行或暂无规则</div> : (
        <div className="list">
          {view.slice(0, 400).map((r, i) => (
            <div key={i} className="row"><span className="mono">{r}</span></div>
          ))}
        </div>
      )}
    </Card>
  );
}
