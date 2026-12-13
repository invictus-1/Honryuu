// Presses buttons in a "testing" build through its debug port.
// node drive.mjs "<javascript>" [picture.png]
const [, , code, shot] = process.argv;
const t = (await (await fetch("http://127.0.0.1:9377/json")).json()).find(t => t.type === "page");
const ws = new WebSocket(t.webSocketDebuggerUrl);
await new Promise((ok, no) => { ws.onopen = ok; ws.onerror = no; });
let n = 0;
const wait = new Map();
ws.onmessage = m => { const d = JSON.parse(m.data); wait.get(d.id)?.(d); };
const call = (method, params = {}) => new Promise(ok => { wait.set(++n, ok); ws.send(JSON.stringify({ id: n, method, params })); });
if (code) {
  const r = await call("Runtime.evaluate", { expression: code, awaitPromise: true, returnByValue: true, replMode: true });
  const e = r.result?.exceptionDetails;
  console.log(e ? "FAILED " + (e.exception?.description || JSON.stringify(e.exception?.value) || e.text) : JSON.stringify(r.result?.result?.value));
}
if (shot) {
  const r = await call("Page.captureScreenshot", { format: "png" });
  (await import("node:fs")).writeFileSync(shot, Buffer.from(r.result.data, "base64"));
}
ws.close();
