/**
 * Render benchmark: tmux spawns, bytes and draws per scenario, on fake clocks and a fake tmux. Run with
 * `bun test/bench/render-bench.ts`; it prints one JSON object. Uses only what the panes use, so the same script
 * measures a branch before and after a change.
 */
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { type MuxExec, tmuxMux } from "../../src/mux";
import { readView, shouldPoll } from "../../src/mux-view";
import { createPainter } from "../../src/painter";
import { type Clock, coalesce, onResize } from "../../src/frame-budget";
import { frame } from "../../src/term";

const START_MS = 1_800_000_000_000;
const TABS = 21;

/** A fake tmux: counts each spawn by subcommand and answers the two reads a view needs. */
function fakeTmux(tabs: string[], focused: string) {
  const calls: Record<string, number> = {};

  const exec: MuxExec = (cmd) => {
    const sub = cmd[1] ?? "?";

    calls[sub] = (calls[sub] ?? 0) + 1;

    if (cmd.includes("list-windows")) return { ok: true, stdout: tabs.map((n, i) => `@${i}|||${n}|||${n === focused ? 1 : 0}`).join("\n") };

    if (cmd.includes("display-message")) return { ok: true, stdout: `${focused}\n` };

    return { ok: false, stdout: "" };
  };

  return { exec, calls };
}

/** Every sidebar (one per tab) ticks once a second for a minute, as `sidebar.ts` does: each reads the shared view. */
function viewPolling(seconds: number) {
  const dir = mkdtempSync(join(tmpdir(), "overbridge-bench-"));
  const tabs = Array.from({ length: TABS }, (_, i) => `ws${i}`);
  const tmux = fakeTmux(tabs, "ws0");
  const mux = tmuxMux(tmux.exec, { session: "bench", env: {} });
  let gathers = 0;
  const lastGather = new Map<string, number>();

  for (let s = 0; s < seconds; s++) {
    const nowMs = START_MS + s * 1_000;

    for (const tab of tabs) {
      const view = readView({ dir, nowMs, mux });

      if (shouldPoll(tab, view, lastGather.get(tab) ?? 0, nowMs)) {
        gathers++;
        lastGather.set(tab, nowMs);
      }
    }
  }

  rmSync(dir, { recursive: true, force: true });
  const spawns = Object.values(tmux.calls).reduce((a, b) => a + b, 0);

  return { seconds, panes: TABS, tmuxSpawns: spawns, bySubcommand: tmux.calls, spawnsPerMinute: Math.round((spawns * 60) / seconds), gathers };
}

/** A sidebar-sized frame where one row (a timer) changes each second, for a minute. */
function paintBytes(seconds: number) {
  const width = 28;
  const height = 40;
  let bytes = 0;
  let writes = 0;

  const painter = createPainter((text) => {
    bytes += text.length;
    writes++;
  });

  for (let s = 0; s < seconds; s++) {
    const rows = Array.from({ length: height }, (_, y) => (y === 5 ? `\x1b[33m${String(s).padStart(4)}s elapsed\x1b[0m`.padEnd(width) : `row ${y} workspace card text`.padEnd(width)));
    painter.paint(frame(rows, height, width));
  }

  return { seconds, frames: seconds, writes, bytes, bytesPerFrame: Math.round(bytes / Math.max(1, writes)) };
}

/** A fake clock whose timers fire as time advances. */
function fakeClock() {
  let nowMs = 1_000;
  let seq = 0;
  const timers = new Map<number, { at: number; fn: () => void }>();

  const clock: Clock = {
    now: () => nowMs,
    setTimer(fn, ms) {
      timers.set(++seq, { at: nowMs + ms, fn });

      return seq;
    },
    clearTimer: (h) => void timers.delete(h),
  };

  const advance = (ms: number) => {
    const end = nowMs + ms;

    for (;;) {
      const next = [...timers].filter(([, t]) => t.at <= end).sort((a, b) => a[1].at - b[1].at)[0];

      if (!next) break;
      timers.delete(next[0]);
      nowMs = next[1].at;
      next[1].fn();
    }

    nowMs = end;
  };

  return { clock, advance };
}

/** 100 SIGWINCH events 5ms apart: the draws the paced handler makes, against one draw per event when a pane redraws on each. */
function resizeStorm() {
  const { clock, advance } = fakeClock();
  const handlers = new Set<() => void>();
  const out = { on: (_: "resize", fn: () => void) => void handlers.add(fn), off: (_: "resize", fn: () => void) => void handlers.delete(fn) };
  let draws = 0;
  onResize(out, () => draws++, undefined, clock);

  for (let i = 0; i < 100; i++) {
    handlers.forEach((h) => h());
    advance(5);
  }

  advance(1_000);

  return { events: 100, drawsUnpaced: 100, drawsPaced: draws };
}

/** 20 sidebars' worth of cache-change events landing in 100ms, each asking the sidebar to gather and paint. */
function eventBurst() {
  const { clock, advance } = fakeClock();
  let gathers = 0;
  const paced = coalesce(() => gathers++, 100, clock);

  for (let i = 0; i < 20; i++) {
    paced.request();
    advance(5);
  }

  advance(1_000);

  return { events: 20, gathersUnpaced: 20, gathersPaced: gathers };
}

console.log(JSON.stringify({ viewPolling: viewPolling(60), paintBytes: paintBytes(60), resizeStorm: resizeStorm(), eventBurst: eventBurst() }, null, 2));
