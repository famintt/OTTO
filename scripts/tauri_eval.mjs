// 连接正在运行的 Tauri (WebView2) 页面,执行 JS 表达式并打印结果/控制台输出
// 用法: node scripts/tauri_eval.mjs "expression" [waitMs] [port]
const [expr, waitMs = "0", port = "9412"] = process.argv.slice(2);
const list = await (await fetch(`http://127.0.0.1:${port}/json/list`)).json();
const page = list.find((t) => t.type === "page");
if (!page) throw new Error("no page target");
const ws = new WebSocket(page.webSocketDebuggerUrl);
let id = 0;
const pending = new Map();
const logs = [];
await new Promise((r) => (ws.onopen = r));
ws.onmessage = (e) => {
  const msg = JSON.parse(e.data);
  if (msg.id && pending.has(msg.id)) { pending.get(msg.id)(msg); pending.delete(msg.id); return; }
  if (msg.method === "Runtime.consoleAPICalled") {
    logs.push(`[console.${msg.params.type}] ` + msg.params.args.map((a) => a.value ?? a.description ?? a.type).join(" "));
  }
  if (msg.method === "Runtime.exceptionThrown") {
    logs.push("[exception] " + (msg.params.exceptionDetails.exception?.description ?? msg.params.exceptionDetails.text));
  }
};
const send = (method, params = {}) =>
  new Promise((res) => { const i = ++id; pending.set(i, res); ws.send(JSON.stringify({ id: i, method, params })); });

await send("Runtime.enable");
const r = await send("Runtime.evaluate", { expression: expr, awaitPromise: true, returnByValue: true });
if (Number(waitMs) > 0) await new Promise((res) => setTimeout(res, Number(waitMs)));
if (r.result?.exceptionDetails) console.log("EXCEPTION:", JSON.stringify(r.result.exceptionDetails).slice(0, 600));
else console.log("RESULT:", JSON.stringify(r.result?.result?.value ?? r.result?.result));
if (logs.length) console.log("LOGS:\n" + logs.join("\n"));
ws.close();
