// 用 WebView2 的 CDP 模拟手机尺寸截图:node scripts/mobile_shot.mjs <out.png> [port] [w] [h] [dpr]
import { writeFileSync } from "node:fs";

const out = process.argv[2] || "mobile.png";
const port = process.argv[3] || "9412";
const width = Number(process.argv[4] || 412);
const height = Number(process.argv[5] || 892);
const dpr = Number(process.argv[6] || 2);

const targets = await (await fetch(`http://127.0.0.1:${port}/json/list`)).json();
const page = targets.find((t) => t.type === "page");
if (!page) { console.error("no page target"); process.exit(1); }
const ws = new WebSocket(page.webSocketDebuggerUrl);
let id = 0;
const pending = new Map();
const send = (method, params = {}) => new Promise((res, rej) => {
  const mid = ++id;
  pending.set(mid, { res, rej });
  ws.send(JSON.stringify({ id: mid, method, params }));
});
await new Promise((r) => ws.addEventListener("open", r));
ws.addEventListener("message", (e) => {
  const m = JSON.parse(e.data);
  if (m.id && pending.has(m.id)) {
    const { res, rej } = pending.get(m.id);
    pending.delete(m.id);
    if (m.error) rej(new Error(JSON.stringify(m.error))); else res(m.result);
  }
});
await send("Page.enable");
await send("Emulation.setDeviceMetricsOverride", { width, height, deviceScaleFactor: dpr, mobile: true });
await new Promise((r) => setTimeout(r, 900));
const shot = await send("Page.captureScreenshot", { format: "png", captureBeyondViewport: false });
writeFileSync(out, Buffer.from(shot.data, "base64"));
await send("Emulation.clearDeviceMetricsOverride");
console.log("SAVED " + out + " bytes=" + shot.data.length + " " + width + "x" + height + "@" + dpr);
ws.close();
