import { useEffect, useState } from "react";
import { api } from "../ipc";
import { Card } from "../components/ui";
import { redactSensitiveUrls } from "../privacy";

export default function Rules() {
  const [rows, setRows] = useState<string[]>([]);
  const [q, setQ] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [loading, setLoading] = useState(true);

  const load = async () => {
    setLoading(true); setError(null);
    try { setRows(await api.rules()); }
    catch (e) { setRows([]); setError("规则读取失败：" + redactSensitiveUrls(String(e))); }
    finally { setLoading(false); }
  };
  useEffect(() => { void load(); }, []);
  const view = rows.filter((r) => (q ? r.toLowerCase().includes(q.toLowerCase()) : true));

  return (
    <Card>
      <div className="card-head">
        <span className="card-title">规则</span><span className="hint">{error ? "读取失败" : rows.length + " 条"}</span>
        <span className="grow" />
        <input className="input" style={{ width: 240 }} placeholder="搜索规则" value={q} onChange={(e) => setQ(e.target.value)} />
        <button className="btn" disabled={loading} onClick={() => void load()}>{loading ? "读取中…" : "刷新规则"}</button>
      </div>
      {error ? <div className="notice error" role="alert">{error}</div> : loading ? <div className="empty" role="status">规则加载中…</div> : view.length === 0 ? <div className="empty">内核未运行或暂无规则</div> : (
        <div className="list">
          {view.slice(0, 400).map((r, i) => (
            <div key={i} className="row"><span className="mono">{r}</span></div>
          ))}
        </div>
      )}
    </Card>
  );
}
