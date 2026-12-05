import { useEffect, useMemo, useRef, useState } from "react";
import { api, fmtBytes, type Connection } from "../ipc";
import { Card } from "../components/ui";
import { redactSensitiveUrls } from "../privacy";
import { startVisibleInterval } from "../visibility";

const MAX_VISIBLE_CONNECTIONS = 300;

export default function Connections(props: { running?: boolean } = {}) {
  const coreRunning = props.running !== false;
  const [rows, setRows] = useState<Connection[]>([]);
  const [q, setQ] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [closingId, setClosingId] = useState<string | null>(null);
  const [closingAll, setClosingAll] = useState(false);
  const aliveRef = useRef(true);
  const seqRef = useRef(0);

  const refresh = async () => {
    const id = ++seqRef.current;
    try {
      const r = await api.connections();
      if (aliveRef.current && id === seqRef.current) { setRows(r); setError(null); }
    } catch (e) {
      if (aliveRef.current && id === seqRef.current) { setRows([]); setError("连接读取失败：" + redactSensitiveUrls(String(e))); }
    }
  };

  useEffect(() => {
    aliveRef.current = true;
    if (!coreRunning) {
      seqRef.current++;
      setRows([]);
      setError(null);
      setClosingId(null);
      setClosingAll(false);
      return () => { aliveRef.current = false; };
    }
    const stopPoll = startVisibleInterval(() => { void refresh(); }, 2000);
    return () => { aliveRef.current = false; stopPoll(); };
  }, [coreRunning]);

  const closeOne = async (conn: Connection) => {
    if (!coreRunning || closingAll || closingId !== null) return;
    setClosingId(conn.id);
    setError(null);
    try {
      await api.connectionClose(conn.id);
      if (aliveRef.current) await refresh();
    } catch (e) {
      if (aliveRef.current) setError("断开连接失败：" + redactSensitiveUrls(String(e)));
    } finally {
      if (aliveRef.current) setClosingId(null);
    }
  };

  const closeAll = async () => {
    if (!coreRunning || closingAll || closingId !== null || rows.length === 0) return;
    setClosingAll(true);
    setError(null);
    try {
      await api.connectionsCloseAll();
      if (aliveRef.current) await refresh();
    } catch (e) {
      if (aliveRef.current) setError("断开全部连接失败：" + redactSensitiveUrls(String(e)));
    } finally {
      if (aliveRef.current) setClosingAll(false);
    }
  };

  const view = useMemo(() => {
    const needle = q.trim().toLowerCase();
    return needle ? rows.filter((r) => (r.host + r.rule + r.chain).toLowerCase().includes(needle)) : rows;
  }, [rows, q]);
  const visibleRows = useMemo(() => view.slice(0, MAX_VISIBLE_CONNECTIONS), [view]);

  return (
    <Card>
      <div className="card-head" style={{ flexWrap: "wrap" }}>
        <span className="card-title">连接</span>
        <span className="hint">{!coreRunning ? "内核未运行" : error ? "读取失败" : rows.length + " 条"}</span>
        <span className="grow" />
        <input className="input" style={{ width: "min(220px, 100%)" }} placeholder="搜索主机 / 规则 / 链路" value={q} onChange={(e) => setQ(e.target.value)} />
        <button
          type="button"
          className="btn ghost danger"
          disabled={!coreRunning || rows.length === 0 || closingAll || closingId !== null}
          onClick={() => void closeAll()}
        >
          {closingAll ? "断开中…" : "全部断开"}
        </button>
      </div>
      {!coreRunning ? <div className="empty">内核未运行，启动内核后可查看活动连接</div> : error ? <div className="notice error" role="alert">{error}（将自动重试）</div> : view.length === 0 ? <div className="empty">暂无活动连接</div> : (
        <div className="list">
          {visibleRows.map((r) => (
            <div key={r.id} className="row">
              <div className="grow">
                <div className="name">{r.host}</div>
                <div className="meta">{r.rule} → {r.chain}</div>
              </div>
              <span className="delay">↑ {fmtBytes(r.up).v}{fmtBytes(r.up).unit}</span>
              <span className="delay">↓ {fmtBytes(r.down).v}{fmtBytes(r.down).unit}</span>
              <button
                type="button"
                className="btn ghost danger"
                style={{ padding: "4px 8px" }}
                aria-label={"断开连接 " + r.host}
                disabled={closingAll || closingId !== null}
                onClick={() => void closeOne(r)}
              >
                {closingId === r.id ? "断开中…" : "关闭"}
              </button>
            </div>
          ))}
          {view.length > MAX_VISIBLE_CONNECTIONS ? (
            <div className="hint" style={{ padding: "8px 8px 2px" }}>
              仅显示前 {MAX_VISIBLE_CONNECTIONS} / {view.length} 条，请使用搜索缩小范围
            </div>
          ) : null}
        </div>
      )}
    </Card>
  );
}
