// Records the demo: OUT=FOLDER node demo/video.mjs, then demo.mp4 and demo.gif are in FOLDER. Needs ffmpeg.
// Run it on a fresh demo: the waiting chat is answered here.
import { execFileSync } from "node:child_process"; import { mkdtempSync, rmSync, writeFileSync } from "node:fs"; import { tmpdir } from "node:os"; import { join } from "node:path";
const dir = mkdtempSync(join(tmpdir(), "demo-video-")); process.env.CHROME_DIR = join(dir, "chrome");
const { browser, sleep } = await import("./browser.mjs");
const W = 1280, H = 760, out = process.env.OUT;
const b = await browser(`http://127.0.0.1:${process.env.DEMO_PORT ?? 7488}/#/lark/terminal`, W, H);
const press = (sel, text) => b.eval(`(()=>{const e=[...document.querySelectorAll(${JSON.stringify(sel)})].find(x=>x.textContent.includes(${JSON.stringify(text)}));if(!e)throw new Error("no ${text}");e.click()})()`);
const go = (n) => b.eval(`location.hash="#/lark/${n}"`);
const say = (text) => b.eval(`(()=>{let e=document.getElementById("demo-say");if(!e){e=document.createElement("div");e.id="demo-say";e.style.cssText="position:fixed;left:50%;bottom:52px;transform:translateX(-50%);z-index:9999;padding:12px 22px;border-radius:12px;background:#f7f8ff;color:#16161e;font:600 19px system-ui;box-shadow:0 8px 30px #000a;white-space:nowrap";document.body.append(e)}e.textContent=${JSON.stringify(text)}})()`);
const frames = []; let on = false, phone = false;
const film = async () => { while (on) { const at = Date.now(); const r = await b.cmd("Page.captureScreenshot", { format: "jpeg", quality: 92 }); if (on) frames.push([at, Buffer.from(r.result.data, "base64"), phone]); await sleep(Math.max(0, 80 - (Date.now() - at))); } };
try {
  await b.until(`!!document.querySelector("[name=password],#rail")`);
  await b.eval(`document.querySelector("[name=password]").focus()`); await b.type("demo demo demo"); await b.click("form button");
  await b.until(`document.querySelectorAll(".ptab").length>4`); await b.eval(`document.querySelectorAll('.ptab')[0].click()`); await sleep(2000);
  on = true; const filming = film();
  await say("Your tmux tabs and splits, in the browser"); await sleep(3000);
  await say("A chat waits for an answer: Ctrl+2"); await sleep(1000); await b.key("2", "Digit2", 50, 2); await sleep(2200);
  await say("Answer it. It goes on working"); await sleep(700); await b.key("Enter", "Enter", 13, 0, "\r"); await sleep(2800);
  await go("chats"); await say("All chats on all PCs"); await sleep(2600);
  await go("resources"); await sleep(300); await press(".rsi", "Processor"); await say("Processor, memory, temperatures, network"); await sleep(2600);
  await go("usage"); await say("How long the usage limits will last"); await sleep(2600);
  if (process.env.DEMO_DESKTOP) { await go("remote"); await b.until(`!!document.querySelector(".rdstart .btn")`); await press(".rdstart .btn", "Connect"); await say("The whole desktop, when a terminal is not enough"); await sleep(3600); }
  on = false; await filming;
  phone = true; await Promise.all([b.cmd("Emulation.setDeviceMetricsOverride", { width: 390, height: H, deviceScaleFactor: 1, mobile: true }), b.cmd("Emulation.setTouchEmulationEnabled", { enabled: true })]); await go("terminal"); await sleep(500); await b.eval(`document.querySelectorAll('.ptab')[1].click()`); await say("Everything on the phone too"); await sleep(3500);
  const gap = Date.now() - frames.at(-1)[0]; on = true; const again = film(); await sleep(2400); await go("chats"); await sleep(2200); on = false; await again;
  for (const f of frames) if (f[2]) f[0] -= gap;
  // The phone stands in the middle of the picture.
  for (const f of frames) if (f[2]) f[1] = execFileSync("ffmpeg", ["-v", "error", "-f", "mjpeg", "-i", "-", "-vf", `scale=-1:${H}:flags=lanczos,pad=${W}:${H}:(ow-iw)/2:0:0x2b2f45`, "-q:v", "2", "-f", "mjpeg", "-"], { input: f[1], maxBuffer: 1 << 26 });
  // One picture every 1/12 s, whatever the pace of the recording.
  const t0 = frames[0][0], total = Math.floor(((frames.at(-1)[0] - t0) / 1000) * 12); let i = 0;
  for (let n = 0; n < total; n++) { while (i + 1 < frames.length && frames[i + 1][0] - t0 <= (n * 1000) / 12) i++; writeFileSync(join(dir, `${String(n).padStart(4, "0")}.jpg`), frames[i][1]); }
  const src = ["-v", "error", "-y", "-framerate", "12", "-i", join(dir, "%04d.jpg")];
  execFileSync("ffmpeg", [...src, "-c:v", "libx264", "-pix_fmt", "yuv420p", "-crf", "20", "-movflags", "+faststart", join(out, "demo.mp4")]);
  execFileSync("ffmpeg", [...src, "-vf", "fps=8,scale=960:-1:flags=lanczos,split[a][b];[a]palettegen=max_colors=96:stats_mode=diff[p];[b][p]paletteuse=dither=none:diff_mode=rectangle", join(out, "demo.gif")]);
  console.log(frames.length, "pictures,", (total / 12).toFixed(1), "s");
} catch (e) { on = false; console.log("FAIL", e.stack); } finally { console.log("page errors", b.errors); await b.close(); rmSync(dir, { recursive: true, force: true }); }
process.exit();
