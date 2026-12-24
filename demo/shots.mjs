// Takes the pictures for the README and the wiki: OUT=docs/images node demo/shots.mjs [only…]
import { mkdtempSync, rmSync } from "node:fs"; import { tmpdir } from "node:os"; import { join } from "node:path";
const dir = (process.env.CHROME_DIR = mkdtempSync(join(tmpdir(), "demo-chrome-")));
process.env.DSF = "2";
const { browser, sleep } = await import("./browser.mjs");
const only = process.argv.slice(2), want = (n) => !only.length || only.includes(n);
const base = `http://127.0.0.1:${process.env.DEMO_PORT ?? 7488}/`;
const b = await browser(base + "#/lark/terminal", 1440, 860);
const big = (w, h, mobile = false) => b.cmd("Emulation.setDeviceMetricsOverride", { width: w, height: h, deviceScaleFactor: 2, mobile });
const go = async (hash, wait = 1200) => { await b.eval(`location.hash=${JSON.stringify("#/lark/" + hash)}`); await sleep(wait); };
const shot = async (n) => { if (want(n)) { await b.shot(n); console.log(n); } };
const press = (sel, text) => b.eval(`(()=>{const e=[...document.querySelectorAll(${JSON.stringify(sel)})].find(x=>x.textContent.includes(${JSON.stringify(text)}));if(!e)throw new Error("no ${text}");e.click()})()`);
try {
  await big(1440, 860);
  await b.until(`!!document.querySelector("[name=password],#rail")`);
  await b.eval(`document.querySelector("[name=password]").focus()`); await b.type("demo demo demo"); await b.click("form button");
  await b.until(`!!document.querySelector(".ptab")`); await sleep(1500);
  console.log("tabs", await b.eval(`[...document.querySelectorAll('.ptab')].map(x=>x.textContent)`), await b.eval("location.hash"));
  await b.eval(`document.querySelectorAll('.ptab')[0].click()`); await sleep(2500); await shot("terminal");
  await go("chats"); await shot("chats");
  await go("resources", 1500); await shot("apps"); await press(".rsi", "Processor"); await sleep(1500); await shot("resources");
  await go("disk", 1000); await press(".seg button", "Analyze"); await sleep(1500);
  await b.eval(`[...document.querySelectorAll("button")].find(x=>/^(Analyze|Start|Scan)/.test(x.textContent.trim())&&!x.closest(".seg"))?.click()`); await sleep(3500); await shot("disk");
  await go("usage"); await shot("usage"); await press(".seg button", "Tokens"); await sleep(1200); await shot("tokens");
  for (const n of ["alerts", "power", "settings"]) { await go(n); await shot(n); }
  if (process.env.DEMO_DESKTOP && want("desktop")) {
    await go("remote"); await press(".rdstart .btn", "Connect"); await b.until(`document.querySelector(".rdview canvas")?.width>400`); await sleep(2500); await shot("desktop"); await go("terminal");
  }
  await b.cmd("Emulation.setTouchEmulationEnabled", { enabled: true }); await big(390, 800, true);
  await go("terminal", 1000); await b.eval(`document.querySelectorAll('.ptab')[1].click()`); await sleep(2500); await shot("phone-terminal");
  await go("chats"); await shot("phone-chats"); await go("resources", 1500); await shot("phone-resources");
} catch (e) { console.log("FAIL", e.stack); await b.shot("fail"); } finally { console.log("page errors", b.errors); await b.close(); rmSync(dir, { recursive: true, force: true }); }
process.exit();
