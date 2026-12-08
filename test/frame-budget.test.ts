import { describe, expect, test } from "bun:test";
import { type Clock, coalesce, debounce, FRAME_MS, onResize, RESIZE_QUIET_MS } from "../src/frame-budget";

/** A fake clock: timers fire in order as `advance` moves time. */
function fakeClock(): Clock & { advance(ms: number): void; pending(): number } {
  let nowMs = 1_000;
  let seq = 0;
  const timers = new Map<number, { at: number; fn: () => void }>();

  return {
    now: () => nowMs,
    setTimer(fn, ms) {
      timers.set(++seq, { at: nowMs + ms, fn });

      return seq;
    },
    clearTimer: (h) => void timers.delete(h),
    pending: () => timers.size,
    advance(ms) {
      const end = nowMs + ms;

      for (;;) {
        const next = [...timers].filter(([, t]) => t.at <= end).sort((a, b) => a[1].at - b[1].at)[0];

        if (!next) break;
        timers.delete(next[0]);
        nowMs = next[1].at;
        next[1].fn();
      }

      nowMs = end;
    },
  };
}

describe("coalesce", () => {
  test("the first request runs at once", () => {
    const clock = fakeClock();
    let runs = 0;
    coalesce(() => runs++, FRAME_MS, clock).request();
    expect(runs).toBe(1);
  });

  test("a burst inside the budget makes one trailing run", () => {
    const clock = fakeClock();
    let runs = 0;
    const paced = coalesce(() => runs++, 100, clock);
    paced.request();

    for (let i = 0; i < 50; i++) {
      clock.advance(1);
      paced.request();
    }

    expect(runs).toBe(1);
    clock.advance(100);
    expect(runs).toBe(2);
    clock.advance(1_000);
    expect(runs).toBe(2);
  });

  test("a minute of events every 10ms runs at most 1000 / budget times a second", () => {
    const clock = fakeClock();
    let runs = 0;
    const paced = coalesce(() => runs++, 100, clock);

    for (let i = 0; i < 6_000; i++) {
      paced.request();
      clock.advance(10);
    }

    clock.advance(200);
    expect(runs).toBeLessThanOrEqual(605);
    expect(runs).toBeGreaterThanOrEqual(595);
  });

  test("a request after the budget has passed runs at once again", () => {
    const clock = fakeClock();
    let runs = 0;
    const paced = coalesce(() => runs++, 100, clock);
    paced.request();
    clock.advance(150);
    paced.request();
    expect(runs).toBe(2);
  });

  test("cancel drops a waiting run", () => {
    const clock = fakeClock();
    let runs = 0;
    const paced = coalesce(() => runs++, 100, clock);
    paced.request();
    paced.request();
    paced.cancel();
    clock.advance(500);
    expect(runs).toBe(1);
    expect(clock.pending()).toBe(0);
  });
});

describe("debounce", () => {
  test("a burst makes one run after it goes quiet", () => {
    const clock = fakeClock();
    let runs = 0;
    const d = debounce(() => runs++, 40, clock);

    for (let i = 0; i < 50; i++) {
      d.request();
      clock.advance(10);
    }

    expect(runs).toBe(0);
    clock.advance(40);
    expect(runs).toBe(1);
  });
});

describe("onResize", () => {
  const fakeOut = () => {
    const handlers = new Set<() => void>();

    return {
      on: (_: "resize", fn: () => void) => void handlers.add(fn),
      off: (_: "resize", fn: () => void) => void handlers.delete(fn),
      emit: () => handlers.forEach((h) => h()),
      count: () => handlers.size,
    };
  };

  test("a SIGWINCH storm invalidates every time but redraws once", () => {
    const clock = fakeClock();
    const out = fakeOut();
    let invalidated = 0;
    let drawn = 0;
    onResize(out, () => drawn++, () => invalidated++, clock);

    for (let i = 0; i < 100; i++) {
      out.emit();
      clock.advance(5);
    }

    expect(invalidated).toBe(100);
    expect(drawn).toBe(0);
    clock.advance(RESIZE_QUIET_MS);
    expect(drawn).toBe(1);
  });

  test("stop removes the handler and drops a waiting redraw", () => {
    const clock = fakeClock();
    const out = fakeOut();
    let drawn = 0;
    const stop = onResize(out, () => drawn++, undefined, clock);
    out.emit();
    stop();
    clock.advance(1_000);
    expect(drawn).toBe(0);
    expect(out.count()).toBe(0);
  });
});
