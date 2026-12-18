
import { spawn } from "node:child_process";
import { readdirSync, readFileSync } from "node:fs";
const prof = process.argv[2];
const port = 9333;
const t0 = performance.now();
const child = spawn("chromium", ["--headless=new", "--remote-debugging-port=" + port, "--user-data-dir=" + prof, "--no-first-run", "--no-default-browser-check", "--window-size=1200,900", "about:blank"], { stdio: "ignore" });
const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));
function tree(): number[] {
  const out: number[] = [];
  for (const d of readdirSync("/proc")) {
    if (!/^\d+$/.test(d)) continue;
    try { if (readFileSync("/proc/" + d + "/cmdline", "utf8").includes(prof)) out.push(+d); } catch {}
  }
  return out;
}
function ticks(pids: number[]) { let t = 0; for (const p of pids) { try { const s = readFileSync("/proc/" + p + "/stat", "utf8"); const f = s.slice(s.lastIndexOf(")") + 2).split(" "); t += +f[11] + +f[12]; } catch {} } return t; }
function pss(pids: number[]) { let k = 0; for (const p of pids) { try { const m = /Pss:\s+(\d+)/.exec(readFileSync("/proc/" + p + "/smaps_rollup", "utf8")); if (m) k += +m[1]; } catch {} } return k / 1024; }
let list: any;
for (let i = 0; i < 100; i++) { try { list = await (await fetch("http://127.0.0.1:" + port + "/json/list")).json(); if (list.length) break; } catch {} await sleep(50); }
const ready = performance.now() - t0;
const ws = new WebSocket(list.find((t: any) => t.type === "page").webSocketDebuggerUrl);
await new Promise((r) => (ws.onopen = r as any));
let id = 0; const pending = new Map<number, (v: any) => void>(); let frames = 0, bytes = 0, firstFrame = 0, startedAt = 0;
ws.onmessage = (ev) => {
  const m = JSON.parse(ev.data as string);
  if (m.id && pending.has(m.id)) { pending.get(m.id)!(m.result); pending.delete(m.id); }
  if (m.method === "Page.screencastFrame") {
    if (!firstFrame) firstFrame = performance.now() - startedAt;
    frames++; bytes += m.params.data.length * 0.75;
    send("Page.screencastFrameAck", { sessionId: m.params.sessionId });
  }
};
function send(method: string, params: any = {}) { return new Promise<any>((r) => { const i = ++id; pending.set(i, r); ws.send(JSON.stringify({ id: i, method, params })); }); }
const html = "<body style='font:20px monospace'><div id=a></div><script>let n=0;setInterval(()=>{document.getElementById('a').textContent='tick '+(n++)+' '+'x'.repeat(200)},100)</script>";
await send("Page.enable");
await send("Page.navigate", { url: "data:text/html," + encodeURIComponent(html) });
await sleep(1500);
const pids = tree();
const res: any = { ready_ms: Math.round(ready), procs: pids.length, pss_mb_idle: Math.round(pss(pids)) };
let c0 = ticks(pids); await sleep(10000); res.idle_cpu_pct = ((ticks(tree()) - c0) / 100 / 10) * 100;
c0 = ticks(tree()); startedAt = performance.now();
await send("Page.startScreencast", { format: "jpeg", quality: 70, maxWidth: 1200, maxHeight: 900, everyNthFrame: 1 });
await sleep(10000);
res.screencast_cpu_pct_total = ((ticks(tree()) - c0) / 100 / 10) * 100;
res.fps = frames / 10; res.kb_per_s = Math.round(bytes / 1024 / 10); res.first_frame_ms = Math.round(firstFrame); res.pss_mb_screencast = Math.round(pss(tree()));
await send("Page.stopScreencast");
console.log(JSON.stringify(res));
child.kill("SIGTERM"); await sleep(500); for (const p of tree()) { try { process.kill(p, "SIGKILL"); } catch {} }
process.exit(0);
