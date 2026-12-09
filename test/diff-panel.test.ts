import { describe, expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { readEdit, recordEdit, editRecord, editsPath, patchText, EDITS_MAX_BYTES } from "../src/edit-patches";
import { CLOSED, targetFromFlags, PANEL_IDLE_MS, holdsFocus, panelPath, panelStep, parsePanel, readPanel, updatePanel, type PanelTarget } from "../src/diff-panel";
import { editFile, turnTargets } from "../src/diff-panel-data";
import { loadTargets } from "../src/diff-viewer-data";
import { buildDoc } from "../src/diff-viewer-data";
import { DEFAULT_VIEW } from "../src/diff-view";
import { readCachedDiff } from "../src/turn-diff-cache";
import { endTurn, startTurn, turnAt, TURN_RING_MAX, TURN_CLOCK_SKEW_MS, readTurnRing, snapshotTurn, closeTurn, worktreeTree, type RingTurn } from "../src/turn-snapshot";

// eslint-disable-next-line no-control-regex -- stripping colour codes is the point
const strip = (s: string) => s.replace(/\x1b\[[0-9;]*m/g, "");

const edit: PanelTarget = { kind: "edit", id: "toolu_1", path: "/ws/a.ts" };
const turn: PanelTarget = { kind: "turn", at: 1_000 };

describe("panel state machine", () => {
  test("a toggle opens the panel on the target", () => {
    const s = panelStep(CLOSED, { kind: "toggle", target: edit, now: 5 });

    expect(s).toMatchObject({ open: true, target: edit, lastInputAt: 5, seq: 1 });
  });

  test("a toggle on the open target closes it", () => {
    const open = panelStep(CLOSED, { kind: "toggle", target: edit, now: 5 });

    expect(panelStep(open, { kind: "toggle", target: edit, now: 6 })).toMatchObject({ open: false, seq: 2 });
  });

  test("a toggle on another target retargets without closing", () => {
    const open = panelStep(CLOSED, { kind: "toggle", target: edit, now: 5 });
    const next = panelStep(open, { kind: "toggle", target: turn, now: 6 });

    expect(next).toMatchObject({ open: true, target: turn, seq: 2 });
  });

  test("another edit is another target, and a turn compares by its start", () => {
    const open = panelStep(CLOSED, { kind: "toggle", target: edit, now: 5 });

    expect(panelStep(open, { kind: "toggle", target: { ...edit, id: "toolu_2" }, now: 6 })).toMatchObject({ open: true });
    expect(panelStep(panelStep(CLOSED, { kind: "toggle", target: turn, now: 1 }), { kind: "toggle", target: { kind: "turn", at: 1_000 }, now: 2 }).open).toBe(false);
  });

  test("close shuts an open panel and leaves a closed one alone", () => {
    const open = panelStep(CLOSED, { kind: "toggle", target: edit, now: 5 });

    expect(panelStep(open, { kind: "close" }).open).toBe(false);
    expect(panelStep(CLOSED, { kind: "close" })).toBe(CLOSED);
  });

  test("it closes itself after the idle time, and a key starts the count again", () => {
    const open = panelStep(CLOSED, { kind: "toggle", target: edit, now: 0 });

    expect(panelStep(open, { kind: "tick", now: PANEL_IDLE_MS - 1 }).open).toBe(true);
    expect(panelStep(open, { kind: "tick", now: PANEL_IDLE_MS }).open).toBe(false);

    const typed = panelStep(open, { kind: "input", now: PANEL_IDLE_MS - 1 });

    expect(panelStep(typed, { kind: "tick", now: PANEL_IDLE_MS + 5 }).open).toBe(true);
    expect(panelStep(typed, { kind: "tick", now: 2 * PANEL_IDLE_MS }).open).toBe(false);
  });

  test("an open panel holds the agent's focus; a closed one does not", () => {
    expect(holdsFocus(panelStep(CLOSED, { kind: "toggle", target: edit, now: 0 }))).toBe(true);
    expect(holdsFocus(CLOSED)).toBe(false);
  });

  test("parse tolerates junk and round-trips both targets", () => {
    expect(parsePanel("nope")).toEqual(CLOSED);
    expect(parsePanel('{"open":true,"seq":2,"lastInputAt":3,"target":{"kind":"edit"}}')).toEqual({ open: false, seq: 2 });

    for (const target of [edit, { ...edit, turnAt: 7 }, turn]) {
      const s = panelStep(CLOSED, { kind: "toggle", target, now: 3 });

      expect(parsePanel(JSON.stringify(s))).toEqual(s);
    }
  });

  test("the file round trips, and opening or closing the panel never writes the diff view or focus files", () => {
    const meta = mkdtempSync(join(tmpdir(), "panel-"));

    try {
      mkdirSync(join(meta, "diff-view"));
      mkdirSync(join(meta, "diff-focus"));
      writeFileSync(join(meta, "diff-view", "w1.json"), '{"scope":"branch"}');
      writeFileSync(join(meta, "diff-focus", "w1.json"), '{"seq":4,"recent":["/a"]}');

      expect(updatePanel(meta, "w1", { kind: "toggle", target: edit, now: 1 }).open).toBe(true);
      expect(readPanel(meta, "w1")).toMatchObject({ open: true, target: edit });
      expect(updatePanel(meta, "w1", { kind: "close" }).open).toBe(false);
      expect(readPanel(meta, "w1").open).toBe(false);
      expect(readFileSync(panelPath(meta, "w1"), "utf8")).toContain('"open":false');
      expect(readFileSync(join(meta, "diff-view", "w1.json"), "utf8")).toBe('{"scope":"branch"}');
      expect(readFileSync(join(meta, "diff-focus", "w1.json"), "utf8")).toBe('{"seq":4,"recent":["/a"]}');
    } finally {
      rmSync(meta, { recursive: true, force: true });
    }
  });
});

describe("edit patches", () => {
  const hunk = { oldStart: 3, oldLines: 3, newStart: 3, newLines: 3, lines: [" keep", "-old", "+new", " tail"] };

  test("a structured patch becomes a unified diff the viewer parses", () => {
    const text = patchText("src/a.ts", false, [hunk])!;

    expect(text).toContain("diff --git a/src/a.ts b/src/a.ts");
    expect(text).toContain("@@ -3,3 +3,3 @@");

    const file = editFile("/ws/src/a.ts", text)!;

    expect(file.file.path).toBe("src/a.ts");
    expect(file.entry).toMatchObject({ added: 1, removed: 1 });
  });

  test("a created file with no hunks shows its whole content as added", () => {
    const text = patchText("n.ts", true, [], "one\ntwo\n")!;
    const file = editFile("/ws/n.ts", text)!;

    expect(file.file.status).toBe("added");
    expect(file.entry).toMatchObject({ added: 2, removed: 0 });
  });

  test("nothing changed means no patch", () => {
    expect(patchText("a.ts", false, [])).toBeUndefined();
    expect(editRecord("w1", "Read", "id", {}, { filePath: "/x/a.ts" })).toBeUndefined();
    expect(editRecord("w1", "Edit", undefined, {}, { filePath: "/x/a.ts", structuredPatch: [hunk] })).toBeUndefined();
  });

  test("a recorded edit is read back by its id, and the newest record of an id wins", () => {
    const meta = mkdtempSync(join(tmpdir(), "edits-"));

    try {
      recordEdit(meta, "w1", "Edit", "t1", { file_path: "/x/a.ts" }, { filePath: "/x/a.ts", structuredPatch: [hunk] });
      recordEdit(meta, "w1", "Edit", "t2", { file_path: "/x/b.ts" }, { filePath: "/x/b.ts", structuredPatch: [{ ...hunk, lines: [" k", "-a", "+b", " t"] }] });

      expect(readEdit(meta, "w1", "t1")?.path).toBe("/x/a.ts");
      expect(readEdit(meta, "w1", "t2")?.patch).toContain("-a");
      expect(readEdit(meta, "w1", "nope")).toBeUndefined();
    } finally {
      rmSync(meta, { recursive: true, force: true });
    }
  });

  test("the file is cut to its newest half past the size cap", () => {
    const meta = mkdtempSync(join(tmpdir(), "edits-"));

    try {
      const big = { ...hunk, lines: [" k", `-${"x".repeat(50_000)}`, "+y", " t"] };

      for (let i = 0; i < Math.ceil(EDITS_MAX_BYTES / 50_000) + 2; i++) recordEdit(meta, "w1", "Edit", `t${i}`, {}, { filePath: "/x/a.ts", structuredPatch: [big] });

      expect(readFileSync(editsPath(meta, "w1"), "utf8").length).toBeLessThan(EDITS_MAX_BYTES);
      expect(readEdit(meta, "w1", "t0")).toBeUndefined();
      expect(readEdit(meta, "w1", `t${Math.ceil(EDITS_MAX_BYTES / 50_000) + 1}`)).toBeDefined();
    } finally {
      rmSync(meta, { recursive: true, force: true });
    }
  });
});

describe("turn ring", () => {
  const t = (at: number, tree = "a".repeat(40)): RingTurn => ({ at, start: { r: tree } });

  test("turnAt picks the newest turn that began at or before the time", () => {
    const ring = [t(10_000), t(20_000), t(30_000)];

    expect(turnAt(ring, 25_000)?.at).toBe(20_000);
    expect(turnAt(ring, 30_000)?.at).toBe(30_000);
    expect(turnAt(ring, 5_000)).toBeUndefined();
  });

  test("the ring keeps the newest turns only", () => {
    let ring: RingTurn[] = [];

    for (let i = 0; i < TURN_RING_MAX + 3; i++) ring = startTurn(ring, i, { r: "a".repeat(40) });

    expect(ring).toHaveLength(TURN_RING_MAX);
    expect(ring[0]?.at).toBe(3);
  });

  test("a turn starting at the same time replaces its earlier record", () => {
    const ring = startTurn(startTurn([], 10, { r: "a".repeat(40) }), 10, { r: "b".repeat(40) });

    expect(ring).toEqual([{ at: 10, start: { r: "b".repeat(40) } }]);
  });

  test("only the newest open turn is closed, once", () => {
    const end = { r: "c".repeat(40) };
    const closed = endTurn([t(10), t(20)], end);

    expect(closed[0]?.end).toBeUndefined();
    expect(closed[1]?.end).toEqual(end);
    expect(endTurn(closed, { r: "d".repeat(40) })[1]?.end).toEqual(end);
  });
});

/** A repo in a workspace folder, so the snapshot and the panel read real trees. */
function repoAt(root: string) {
  const dir = join(root, "r");
  const git = (...args: string[]) => Bun.spawnSync({ cmd: ["git", "-C", dir, "-c", "user.name=t", "-c", "user.email=t@t", ...args], stdout: "pipe", stderr: "pipe" });

  mkdirSync(dir, { recursive: true });
  git("init", "-q");
  writeFileSync(join(dir, "a.txt"), "one\n");
  writeFileSync(join(dir, "b.txt"), "one\n");
  git("add", "-A");
  git("commit", "-q", "-m", "init");

  return dir;
}

describe("turn scoping", () => {
  test("a turn shows its own files and hunks, whatever a later turn changed", () => {
    const root = mkdtempSync(join(tmpdir(), "turns-"));

    try {
      const dir = repoAt(root);
      const base = worktreeTree(dir)!;

      writeFileSync(join(dir, "a.txt"), "one\ntwo\n");

      const afterOne = worktreeTree(dir)!;

      writeFileSync(join(dir, "b.txt"), "one\nthree\n");

      const afterTwo = worktreeTree(dir)!;
      const first: RingTurn = { at: 1, start: { r: base }, end: { r: afterOne } };
      const second: RingTurn = { at: 2, start: { r: afterOne }, end: { r: afterTwo } };
      const view = (turn: RingTurn) => loadTargets(turnTargets("w1", turn).map((x) => ({ ...x, dir })), true);

      expect(view(first).files.map((f) => f.file.path)).toEqual(["a.txt"]);
      expect(view(second).files.map((f) => f.file.path)).toEqual(["b.txt"]);

      const doc = buildDoc(view(first).files, { ...DEFAULT_VIEW, scope: "turn" }, 60);

      expect(strip(doc.lines.join("\n"))).toContain("two");
      expect(strip(doc.lines.join("\n"))).not.toContain("three");
    } finally {
      rmSync(root, { recursive: true, force: true });
    }
  });

  test("a turn with no end yet diffs against the worktree now", () => {
    const root = mkdtempSync(join(tmpdir(), "turns-"));

    try {
      const dir = repoAt(root);
      const base = worktreeTree(dir)!;

      writeFileSync(join(dir, "a.txt"), "changed\n");

      const [target] = turnTargets("w1", { at: 1, start: { r: base } }, () => worktreeTree(dir));

      expect(target?.target).toBe(worktreeTree(dir));
    } finally {
      rmSync(root, { recursive: true, force: true });
    }
  });
});

describe("edit scoping", () => {
  test("an edit shows only its own hunk, not the rest of the file", () => {
    const patch = patchText("a.ts", false, [{ oldStart: 10, oldLines: 3, newStart: 10, newLines: 3, lines: [" ctx", "-before", "+after", " ctx2"] }])!;
    const file = editFile("/ws/a.ts", patch)!;
    const text = strip(buildDoc([file], DEFAULT_VIEW, 80).lines.join("\n"));

    expect(text).toContain("after");
    expect(text).toContain("before");
    expect(text).not.toContain("unrelated");
    expect(file.entry).toMatchObject({ added: 1, removed: 1 });
  });
});

describe("hook records the ring", () => {
  test("a prompt starts a turn, a stop ends it, and a prompt after an interrupted turn ends that one where it began", () => {
    const root = mkdtempSync(join(tmpdir(), "hookring-"));
    const meta = join(root, "meta");
    const was = process.env.OVERBRIDGE_ROOT;

    process.env.OVERBRIDGE_ROOT = root;

    try {
      const ws = "w1";
      const dir = repoAt(join(root, ws));

      snapshotTurn(meta, ws, 100);
      writeFileSync(join(dir, "a.txt"), "turn one\n");
      closeTurn(meta, ws);

      const [first] = readTurnRing(meta, ws);

      expect(first?.at).toBe(100);
      expect(first?.end?.r).toBeDefined();
      expect(first?.end?.r).not.toBe(first?.start.r);

      // closing again changes nothing
      closeTurn(meta, ws);
      expect(readTurnRing(meta, ws)).toEqual([first!]);

      // the stop recorded when the turn ended and what it changed, and kept the diff for the viewer
      expect(first?.endedAt).toBeGreaterThan(0);
      expect(first?.files).toEqual([{ repo: "r", path: "a.txt", added: 1, deleted: 1 }]);
      expect(readCachedDiff(meta, first!.start.r!, first!.end!.r!, 3)).toContain("+turn one");

      // an interrupted turn: no stop, then the next prompt
      snapshotTurn(meta, ws, 200);
      writeFileSync(join(dir, "b.txt"), "interrupted\n");
      snapshotTurn(meta, ws, 300);

      const ring = readTurnRing(meta, ws);

      expect(ring.map((x) => x.at)).toEqual([100, 200, 300]);
      expect(ring[1]?.end?.r).toBe(ring[2]?.start.r);
    } finally {
      if (was === undefined) delete process.env.OVERBRIDGE_ROOT;
      else process.env.OVERBRIDGE_ROOT = was;

      rmSync(root, { recursive: true, force: true });
    }
  });
});

describe("flags and clocks", () => {
  test("flags name an edit, an edit in its turn, or a turn; any other mix is nothing", () => {
    expect(targetFromFlags({ edit: "t", path: "/a" })).toEqual({ kind: "edit", id: "t", path: "/a" });
    expect(targetFromFlags({ edit: "t", path: "/a", turnAt: 5 })).toEqual({ kind: "edit", id: "t", path: "/a", turnAt: 5 });
    expect(targetFromFlags({ turnAt: 5 })).toEqual({ kind: "turn", at: 5 });
    expect(targetFromFlags({ edit: "t" })).toBeUndefined();
    expect(targetFromFlags({ path: "/a", turnAt: 5 })).toBeUndefined();
    expect(targetFromFlags({})).toBeUndefined();
  });

  test("a mod clock a little behind the hook's still finds the turn, not the one before", () => {
    const ring: RingTurn[] = [{ at: 1_000, start: { r: "a".repeat(40) } }, { at: 60_000, start: { r: "b".repeat(40) } }];

    expect(turnAt(ring, 60_000 - 500)?.at).toBe(60_000);
    expect(turnAt(ring, 60_000 - TURN_CLOCK_SKEW_MS - 1)?.at).toBe(1_000);
  });
});
