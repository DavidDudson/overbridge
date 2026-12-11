import { describe, expect, test } from "bun:test";
import { type Chunk, chunkKey, ChunkKind, errorChunk } from "../src/local-review-chunks";
import type { RiskMark } from "../src/state";
import { ChunkAction, chunkScreen, type ChunkCtx, type ChunkUi, initialChunkUi, notesIn, stepChunks } from "../src/local-review-chunk-ui";

const strip = (s: string) => s.replace(/\x1b\[[0-9;]*m/g, "");

const chunk = (file: string, n: number, start = 1): Chunk => ({
  repo: "app",
  file,
  kind: ChunkKind.Hunk,
  header: `@@ -${start},${n} +${start},${n} @@`,
  lines: Array.from({ length: n }, (_, i) => `+line ${i + 1}`),
  newStart: start,
  newEnd: start + n - 1,
});

const chunks = [chunk("a.ts", 3), chunk("a.ts", 10, 40), chunk("b.ts", 2)];
const ctx: ChunkCtx = { chunks, risks: [{ repo: "app", file: "b.ts", why: "touches auth" }], height: 4 };
const noted = (s: ChunkUi) => notesIn(s, chunks).map((n) => [chunks.indexOf(n.chunk), n.note]);
const key = (k: string) => ({ kind: "key" as const, key: k });

const run = (keys: readonly string[], from: ChunkUi = initialChunkUi()) => keys.reduce((s, k) => stepChunks(s, key(k), ctx).state, from);

describe("stepping through chunks", () => {
  test("] and [ move a chunk at a time and stop at the ends", () => {
    expect(run(["]"]).at).toBe(1);
    expect(run(["]", "]", "]"]).at).toBe(2);
    expect(run(["["]).at).toBe(0);
  });

  test("scrolling past a chunk's end moves on to the next one, and back past its start to the previous one's end", () => {
    const second = run(["j"]);
    expect(second).toMatchObject({ at: 1, top: 0 });

    const down = stepChunks(second, { kind: "wheel", lines: 3 }, ctx).state;
    expect(down).toMatchObject({ at: 1, top: 3 });

    const back = run(["k"], { ...second, top: 0 });
    expect(back).toMatchObject({ at: 0, top: 0 });

    const fromThird = run(["k"], { ...initialChunkUi(), at: 2 });
    expect(fromThird).toMatchObject({ at: 1, top: 6 });
  });

  test("} and { jump to the chunks the agent marked risky, wrapping round", () => {
    expect(run(["}"]).at).toBe(2);
    expect(run(["{"]).at).toBe(2);

    const first: RiskMark = { repo: "app", file: "a.ts", lines: [1, 1], why: "first" };
    const two = { ...ctx, risks: [...ctx.risks, first] };
    const step = (s: ChunkUi, k: string) => stepChunks(s, key(k), two).state;
    expect(step({ ...initialChunkUi(), at: 2 }, "}").at).toBe(0);
    expect(step(initialChunkUi(), "{").at).toBe(2);
  });

  test("paging still moves when the body is one row high", () => {
    expect(stepChunks({ ...initialChunkUi(), at: 1 }, key("pgdn"), { ...ctx, height: 1 }).state.top).toBe(1);
  });

  test("with no risk marks the jump says so", () => {
    const step = stepChunks(initialChunkUi(), key("}"), { ...ctx, risks: [] });
    expect(step.notice).toContain("no chunk");
  });
});

describe("notes", () => {
  const typed = (text: string) => [..."c", ...text.split(""), "enter"];

  test("c opens the text box on the chunk, Enter keeps the note, Esc drops what was typed", () => {
    expect(noted(run(["]", ...typed("use a map")]))).toEqual([[1, "use a map"]]);

    const cancelled = run(["c", "x", "escape"]);
    expect(cancelled.notes.size).toBe(0);
  });

  test("q typed in the box is text, not a way out", () => {
    expect(noted(run(typed("q")))).toEqual([[0, "q"]]);
  });

  test("an empty Enter clears the chunk's note", () => {
    expect(run(["c", "backspace", "\x7f", "enter"], run(typed("x"))).notes.size).toBe(0);
  });

  test("s sends the notes, and with none says how to add one", () => {
    expect(stepChunks(run(typed("x")), key("s"), ctx).action).toBe(ChunkAction.Send);
    expect(stepChunks(initialChunkUi(), key("s"), ctx)).toMatchObject({ action: ChunkAction.None, notice: expect.stringContaining("c adds one") });
  });
});

describe("approve", () => {
  test("y approves a review with no unsent notes", () => {
    expect(stepChunks(initialChunkUi(), key("y"), ctx).action).toBe(ChunkAction.Approve);
  });

  test("y is refused while part of the diff failed to load, and no note goes on the failed part", () => {
    const failed = { ...ctx, chunks: [...chunks, errorChunk("lib", "could not diff lib")] };
    expect(stepChunks(initialChunkUi(), key("y"), failed)).toMatchObject({ action: ChunkAction.None, notice: expect.stringContaining("did not load") });
    expect(stepChunks({ ...initialChunkUi(), at: 3 }, key("c"), failed).state.mode).toBe("review");
  });

  test("a C1 control character typed into the note is dropped", () => {
    expect(noted(run(["c", "a", "\x9b", "b", "enter"]))).toEqual([[0, "ab"]]);
  });

  test("y with an unsent note is refused with a notice", () => {
    const step = stepChunks(run([..."cx", "enter"]), key("y"), ctx);
    expect(step.action).toBe(ChunkAction.None);
    expect(step.notice).toContain("1 unsent note");
  });

  test("q goes back to the list and r reloads", () => {
    expect(stepChunks(initialChunkUi(), key("q"), ctx).action).toBe(ChunkAction.Back);
    expect(stepChunks(initialChunkUi(), key("r"), ctx).action).toBe(ChunkAction.Reload);
  });
});

describe("the screen", () => {
  const head = { ws: "w1", summary: "adds the review" };

  test("shows the place, the hunk and its lines, with the counts in the title", () => {
    const text = chunkScreen(initialChunkUi(), ctx, head, { rows: 10, cols: 100 }).map(strip);
    expect(text[0]).toContain("chunk 1 of 3 · 1 risky · 0 notes");
    expect(text[1]).toContain("app/a.ts @@ -1,3 +1,3 @@");
    expect(text).toContain("+line 1");
    expect(text).toHaveLength(10);
  });

  test("a risky chunk shows why, and a noted chunk shows the note", () => {
    const state = { ...initialChunkUi(new Map([[chunkKey(chunks[2]!), "split this"]])), at: 2 };
    const text = chunkScreen(state, ctx, head, { rows: 10, cols: 100 }).map(strip).join("\n");
    expect(text).toContain("⚠ risk: touches auth");
    expect(text).toContain("✎ note: split this");
  });

  test("control characters from the diff or the agent are drawn as dots", () => {
    const evil = { ...ctx, chunks: [{ ...chunk("a.ts", 1), lines: ["+ok\x1b]0;x\x07"] }], risks: [{ repo: "app", file: "a.ts", why: "bad\x1b[2J" }] };
    const text = chunkScreen(initialChunkUi(), evil, head, { rows: 10, cols: 100 }).join("\n");
    expect(text).not.toContain("\x1b]0");
    expect(text).not.toContain("\x1b[2J");
  });

  test("no chunks says there is nothing committed to review", () => {
    expect(strip(chunkScreen(initialChunkUi(), { chunks: [], risks: [] }, head, { rows: 6, cols: 80 }).join("\n"))).toContain("no committed changes");
  });
});
