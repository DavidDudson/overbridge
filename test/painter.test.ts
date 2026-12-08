import { describe, expect, test } from "bun:test";
import { createPainter, SYNC_BEGIN, SYNC_END } from "../src/painter";
import { frame } from "../src/term";

const rows = (n: number, change: Record<number, string> = {}) => Array.from({ length: n }, (_, y) => change[y] ?? `row ${y}`.padEnd(10));

function painterWith(opts = {}) {
  const written: string[] = [];
  const painter = createPainter((t) => void written.push(t), opts);

  return { written, painter };
}

describe("row-level diff", () => {
  test("the first frame goes out whole, in synchronized output", () => {
    const { written, painter } = painterWith();
    const f = frame(rows(3), 3, 10);
    painter.paint(f);
    expect(written).toEqual([`${SYNC_BEGIN}${f}${SYNC_END}`]);
  });

  test("one changed row writes only that row, with no sync markers", () => {
    const { written, painter } = painterWith();
    painter.paint(frame(rows(5), 5, 10));
    painter.paint(frame(rows(5, { 2: "changed   " }), 5, 10));
    expect(written[1]).toBe("\x1b[3;1Hchanged   ");
  });

  test("several changed rows are written together inside one sync pair", () => {
    const { written, painter } = painterWith();
    painter.paint(frame(rows(5), 5, 10));
    painter.paint(frame(rows(5, { 1: "a         ", 4: "b         " }), 5, 10));
    expect(written[1]).toBe(`${SYNC_BEGIN}\x1b[2;1Ha         \x1b[5;1Hb         ${SYNC_END}`);
  });

  test("an identical frame writes nothing and counts as skipped", () => {
    const { written, painter } = painterWith();
    const f = frame(rows(3), 3, 10);
    painter.paint(f);
    painter.paint(f);
    expect(written).toHaveLength(1);
    expect(painter.stats()).toMatchObject({ frames: 2, skipped: 1, writes: 1 });
  });

  test("invalidate sends the next frame in full, even unchanged", () => {
    const { written, painter } = painterWith();
    const f = frame(rows(3), 3, 10);
    painter.paint(f);
    painter.invalidate();
    painter.paint(f);
    expect(written).toHaveLength(2);
    expect(written[1]).toContain("\x1b[1;1H");
    expect(written[1]).toContain("\x1b[3;1H");
  });

  test("a frame with a different row count is written in full", () => {
    const { written, painter } = painterWith();
    painter.paint(frame(rows(3), 3, 10));
    painter.paint(frame(rows(4), 4, 10));
    expect(written[1]).toContain("\x1b[4;1H");
    expect(written[1]).toContain("\x1b[1;1H");
  });

  test("sync false never wraps", () => {
    const { written, painter } = painterWith({ sync: false });
    const f = frame(rows(3), 3, 10);
    painter.paint(f);
    expect(written).toEqual([f]);
  });

  test("text that is not rows is compared whole and written as is", () => {
    const { written, painter } = painterWith();
    painter.paint("one");
    painter.paint("one");
    painter.paint("two");
    expect(written).toEqual(["one", "two"]);
  });

  test("a repeated row number is compared whole, so no row is lost", () => {
    const { written, painter } = painterWith({ sync: false });
    const f = "\x1b[1;1Ha\x1b[1;1Hb";
    painter.paint(f);
    painter.paint("\x1b[1;1Ha\x1b[1;1Hc");
    expect(written).toEqual([f, "\x1b[1;1Ha\x1b[1;1Hc"]);
  });

  test("bytes written shrink to the changed row", () => {
    const { painter } = painterWith();
    painter.paint(frame(rows(40), 40, 28));
    const before = painter.stats().bytes;
    painter.paint(frame(rows(40, { 5: "elapsed 1s" }), 40, 28));
    expect(painter.stats().bytes - before).toBeLessThan(30);
  });
});

describe("healing and the switch", () => {
  test("a full frame goes out once healMs has passed, so a row something else overwrote is restored", () => {
    let nowMs = 1_000_000;
    const written: string[] = [];
    const painter = createPainter((t) => void written.push(t), { sync: false, healMs: 30_000, now: () => nowMs });
    painter.paint(frame(rows(3), 3, 10));
    nowMs += 29_000;
    painter.paint(frame(rows(3, { 1: "x         " }), 3, 10));
    expect(written[1]).toBe("\x1b[2;1Hx         ");
    nowMs += 2_000;
    painter.paint(frame(rows(3, { 1: "y         " }), 3, 10));
    expect(written[2]).toContain("\x1b[1;1H");
    expect(written[2]).toContain("\x1b[3;1H");
  });

  test("rowDiff false writes whole frames, as before", () => {
    const written: string[] = [];
    const painter = createPainter((t) => void written.push(t), { rowDiff: false });
    const a = frame(rows(3), 3, 10);
    const b = frame(rows(3, { 1: "x         " }), 3, 10);
    painter.paint(a);
    painter.paint(b);
    expect(written).toEqual([a, b]);
  });
});

describe("a write that throws", () => {
  test("never escapes paint, reports to onError, and the next frame is written in full", () => {
    const errors: unknown[] = [];
    let fail = true;
    const written: string[] = [];

    const painter = createPainter(
      (t) => {
        if (fail) throw new Error("EPIPE");
        written.push(t);
      },
      { sync: false, onError: (e) => errors.push(e) },
    );

    const f = frame(rows(3), 3, 10);
    expect(() => painter.paint(f)).not.toThrow();
    expect(errors).toHaveLength(1);
    expect(painter.stats().errors).toBe(1);
    fail = false;
    painter.paint(f);
    expect(written).toEqual([f]);
  });

  test("a throwing error hook and a throwing frame hook do not escape either", () => {
    const painter = createPainter(
      () => {
        throw new Error("x");
      },
      {
        onError: () => {
          throw new Error("y");
        },
        onFrame: () => {
          throw new Error("z");
        },
      },
    );

    expect(() => painter.paint("a")).not.toThrow();
  });

  test("onFrame reports bytes and rows", () => {
    const seen: { bytes: number; rows: number; totalRows: number; ok: boolean }[] = [];
    const painter = createPainter(() => {}, { sync: false, onFrame: (f) => seen.push(f) });
    painter.paint(frame(rows(3), 3, 10));
    painter.paint(frame(rows(3, { 0: "x         " }), 3, 10));
    expect(seen.map((s) => [s.rows, s.totalRows, s.ok])).toEqual([
      [3, 3, true],
      [1, 3, true],
    ]);
  });
});

describe("odd sizes", () => {
  test("a zero-row and a one-column frame paint without throwing", () => {
    const { painter } = painterWith();
    expect(() => painter.paint(frame([], 0, 0))).not.toThrow();
    expect(() => painter.paint(frame(["x"], 1, 1))).not.toThrow();
    expect(() => painter.paint(frame(["x"], 1, 1))).not.toThrow();
  });
});
