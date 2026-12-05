import { useEffect, useMemo, useRef, useState } from "react";
import { api } from "../ipc";
import { Card } from "../components/ui";
import { redactSensitiveUrls } from "../privacy";

const MAX_VISIBLE_RULES = 400;

export default function Rules(props: { running?: boolean } = {}) {
  const coreRunning = props.running !== false;
  const [rows, setRows] = useState<string[]>([]);
  const [q, setQ] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [loading, setLoading] = useState(coreRunning);
  const requestId = useRef(0);

  const load = async () => {
    const id = ++requestId.current;
    setLoading(true); setError(null);
    try {
      const next = await api.rules();
      if (id === requestId.current) setRows(next);
    } catch (e) {
      if (id === requestId.current) { setRows([]); setError("规则读取失败：" + redactSensitiveUrls(String(e))); }
    } finally {
      if (id === requestId.current) setLoading(false);
    }
  };
  useEffect(() => {
    if (!coreRunning) {
      requestId.current++;
      setRows([]); setError(null); setLoading(false);
      return;
    }
    void load();
    return () => { requestId.current++; };
  }, [coreRunning]);
  const view = useMemo(() => {
    const needle = q.trim().toLowerCase();
    return needle ? rows.filter((r) => r.toLowerCase().includes(needle)) : rows;
  }, [rows, q]);
  const visibleRows = useMemo(() => view.slice(0, MAX_VISIBLE_RULES), [view]);

  return (
    <Card>
      <div className="card-head" style={{ flexWrap: "wrap" }}>
        <span className="card-title">规则</span><span className="hint">{!coreRunning ? "内核未运行" : error ? "读取失败" : rows.length + " 条"}</span>
        <span className="grow" />
        <input className="input" style={{ width: "min(240px, 100%)" }} placeholder="搜索规则" value={q} onChange={(e) => setQ(e.target.value)} />
        <button className="btn" disabled={loading || !coreRunning} onClick={() => void load()}>{loading ? "读取中…" : "刷新规则"}</button>
      </div>
      {!coreRunning ? <div className="empty">内核未运行或暂无规则</div> : error ? <div className="notice error" role="alert">{error}</div> : loading ? <div className="empty" role="status">规则加载中…</div> : view.length === 0 ? <div className="empty">内核未运行或暂无规则</div> : (
        <div className="list">
          {visibleRows.map((r, i) => (
            <div key={i} className="row"><span className="mono">{r}</span></div>
          ))}
          {view.length > MAX_VISIBLE_RULES ? (
            <div className="hint" style={{ padding: "8px 8px 2px" }}>
              仅显示前 {MAX_VISIBLE_RULES} / {view.length} 条，请使用搜索筛选
            </div>
          ) : null}
        </div>
      )}
    </Card>
  );
}
