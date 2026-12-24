import { spawn } from "node:child_process";
import { writeFileSync } from "node:fs";
export const D = process.env.OUT;
export const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
export async function browser(url, w = 1440, h = 900, mobile = false) {
  const p = spawn("google-chrome", ["--headless=new", "--remote-debugging-port=0", `--user-data-dir=${process.env.CHROME_DIR}`, "--no-first-run", ...(process.env.DSF ? [`--force-device-scale-factor=${process.env.DSF}`] : []), "--enable-unsafe-swiftshader", "about:blank"], { stdio: ["ignore", "ignore", "pipe"] });
  const end = await new Promise((r) => { let s = ""; p.stderr.on("data", (d) => { s += d; const m = /ws:\/\/\S+/.exec(s); if (m) r(m[0]); }); });
  const port = new URL(end).port;
  const [t] = (await (await fetch(`http://127.0.0.1:${port}/json`)).json()).filter((x) => x.type === "page");
  const ws = new WebSocket(t.webSocketDebuggerUrl);
  await new Promise((r) => (ws.onopen = r));
  let id = 0; const wait = new Map(); const b = { errors: [], sent: [] };
  ws.onmessage = (m) => {
    const d = JSON.parse(m.data);
    if (d.id) { wait.get(d.id)?.(d); wait.delete(d.id); }
    else if (d.method === "Runtime.exceptionThrown") b.errors.push(d.params.exceptionDetails.exception?.description ?? d.params.exceptionDetails.text);
    else if (d.method === "Log.entryAdded" && d.params.entry.level === "error") b.errors.push(d.params.entry.text + " " + (d.params.entry.url ?? ""));
    else if (d.method === "Runtime.consoleAPICalled" && d.params.type === "error") b.errors.push(d.params.args.map((a) => a.value ?? a.description).join(" "));
    else if (d.method === "Network.webSocketFrameSent") b.sent.push(d.params.response);
  };
  b.cmd = (method, params = {}) => new Promise((r) => { wait.set(++id, r); ws.send(JSON.stringify({ id, method, params })); });
  for (const x of ["Runtime", "Log", "Page", "Network"]) await b.cmd(`${x}.enable`);
  b.size = (w, h, mobile = false) => Promise.all([b.cmd("Emulation.setDeviceMetricsOverride", { width: w, height: h, deviceScaleFactor: mobile ? 3 : 1, mobile }), b.cmd("Emulation.setTouchEmulationEnabled", { enabled: mobile })]);
  b.eval = async (e) => { const r = await b.cmd("Runtime.evaluate", { expression: e, awaitPromise: true, returnByValue: true, userGesture: true }); if (r.result.exceptionDetails) throw new Error(r.result.exceptionDetails.exception?.description); return r.result.result.value; };
  b.until = async (e, what = e) => { for (let i = 0; i < 150; i++) { if (await b.eval(e)) return; await sleep(100); } throw new Error("timed out: " + what); };
  b.shot = async (n) => writeFileSync(`${D}/${n}.png`, Buffer.from((await b.cmd("Page.captureScreenshot")).result.data, "base64"));
  b.type = (text) => b.cmd("Input.insertText", { text });
  b.key = async (key, code, vk, mod = 0, text) => { await b.cmd("Input.dispatchKeyEvent", { type: text ? "keyDown" : "rawKeyDown", key, code, windowsVirtualKeyCode: vk, modifiers: mod, text }); await b.cmd("Input.dispatchKeyEvent", { type: "keyUp", key, code, windowsVirtualKeyCode: vk, modifiers: mod }); };
  b.click = (sel) => b.eval(`(()=>{const e=document.querySelector(${JSON.stringify(sel)});if(!e)throw new Error("no "+${JSON.stringify(sel)});e.click()})()`);
  b.close = async () => { await b.cmd("Browser.close"); await new Promise((r) => (p.exitCode === null ? p.on("exit", r) : r())); };
  await b.size(w, h, mobile); await b.cmd("Page.navigate", { url }); 
  return b;
}
