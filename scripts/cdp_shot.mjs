// 用原始 CDP 抓图:node cdp_shot.mjs <url> <out.png> [width] [height] [port]
import { writeFileSync } from "node:fs";

const [url, out, w = "1200", h = "800", port = "9411", script = ""] = process.argv.slice(2);
const base = `http://127.0.0.1:${port}`;

const ver = await (await fetch(`${base}/json/version`)).json();
const ws = new WebSocket(ver.webSocketDebuggerUrl);
let id = 0;
const pending = new Map();
const waitOpen = new Promise((res, rej) => { ws.onopen = res; ws.onerror = rej; });
ws.onmessage = (ev) => {
  const msg = JSON.parse(ev.data);
  if (msg.id && pending.has(msg.id)) { pending.get(msg.id)(msg); pending.delete(msg.id); }
};
await waitOpen;
const send = (method, params = {}, sessionId) => new Promise((res) => {
  const mid = ++id;
  pending.set(mid, res);
  ws.send(JSON.stringify({ id: mid, method, params, sessionId }));
});

const tab = await (await fetch(`${base}/json/new?${encodeURI(url)}`, { method: "PUT" })).json();
const targetId = tab.id;
const { result: attached } = await send("Target.attachToTarget", { targetId, flatten: true });
const sessionId = attached.sessionId;

await send("Page.enable", {}, sessionId);
await send("Emulation.setDeviceMetricsOverride", { width: +w, height: +h, deviceScaleFactor: 1, mobile: false }, sessionId);
await send("Page.navigate", { url }, sessionId);
await new Promise((r) => setTimeout(r, 2500));
if (script) {
  await send("Runtime.evaluate", { expression: script, awaitPromise: true }, sessionId);
  await new Promise((r) => setTimeout(r, 900));
}
const { result: shot } = await send("Page.captureScreenshot", { format: "png", captureBeyondViewport: false }, sessionId);
writeFileSync(out, Buffer.from(shot.data, "base64"));
console.log(JSON.stringify({ ok: true, out, targetId }));
ws.close();
process.exit(0);
