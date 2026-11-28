import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { headerLine, parseNumstat, parseView, toggled } from "../src/diff-view";
import { diffLesskey, emptyMessage, renderDiff } from "../src/panes";
import { withState } from "../src/state";
import { tmuxConf } from "../src/tmux-layout";
import { NO_SNAPSHOT_ENV, readTurnSnapshot, snapshotTurn } from "../src/turn-snapshot";

const strip = (s: string) => s.replace(/\x1b\[[0-9;]*m/g, "");

describe("diff view", () => {
  test("a file with bad or missing fields keeps the defaults: branch, focused", () => {
    expect(parseView("{}")).toEqual({ scope: "branch", mode: "focused", relaxed: false });
    expect(parseView("not json")).toEqual({ scope: "branch", mode: "focused", relaxed: false });
    expect(parseView('{"scope":"turn","mode":"full"}')).toEqual({ scope: "turn", mode: "full", relaxed: false });
  });

  test("toggling flips one switch and leaves the other", () => {
    const v = { scope: "branch", mode: "focused", relaxed: false } as const;
    expect(toggled(v, "scope")).toEqual({ scope: "turn", mode: "focused", relaxed: false });
    expect(toggled(v, "mode")).toEqual({ scope: "branch", mode: "full", relaxed: false });
  });

  test("numstat totals count files and lines, binary files adding no lines", () => {
    expect(parseNumstat("3\t1\ta.ts\n-\t-\timg.png\n10\t0\tb.ts\n")).toEqual({ files: 3, added: 13, deleted: 1 });
  });

  test("the header gives files and counts, additions green and deletions red", () => {
    const line = headerLine({ scope: "turn", mode: "focused", relaxed: false }, { files: 4, added: 68, deleted: 14 });
    expect(strip(line)).toContain("last turn · focused · 4 files +68 −14");
    expect(line).toContain("\x1b[32m+68");
    expect(line).toContain("\x1b[31m−14");
    expect(strip(headerLine({ scope: "branch", mode: "full", relaxed: false }, { files: 1, added: 1, deleted: 0 }, "r"))).toContain("r · branch · full · 1 file +1 −0");
  });
});

describe("diffLesskey toggles", () => {
  test("t and m run their commands then quit, so the loop renders again", () => {
    const keys = diffLesskey(false, true);
    expect(keys).toContain('t noaction !eval "$OVERBRIDGE_DIFF_SCOPE"\\n\\nq\n');
    expect(keys).toContain('m noaction !eval "$OVERBRIDGE_DIFF_MODE"\\n\\nq\n');
    expect(diffLesskey(false)).not.toContain("noaction !eval");
  });
});

describe("tmux wheel", () => {
  test("the wheel goes to the app when it wants the mouse, else arrows for an alternate screen, else copy mode", () => {
    const conf = tmuxConf(["overbridge"]);
    expect(conf).toContain("bind -n WheelUpPane");
    expect(conf).toContain("bind -n WheelDownPane");
    expect(conf).toContain("mouse_any_flag");
    expect(conf).toContain("alternate_on");
  });
});

describe("turn diff", () => {
  let tmp: string;
  const saved = process.env.OVERBRIDGE_ROOT;
  const git = (dir: string, ...args: string[]) => Bun.spawnSync({ cmd: ["git", "-C", dir, "-c", "user.name=t", "-c", "user.email=t@t", ...args], stdout: "pipe", stderr: "pipe" });
  const dir = () => join(tmp, "w1", "r");
  const meta = () => join(tmp, ".overbridge");
  const turn = { scope: "turn", mode: "focused", relaxed: false } as const;

  beforeEach(() => {
    tmp = realpathSync(mkdtempSync(join(tmpdir(), "overbridge-turn-")));
    process.env.OVERBRIDGE_ROOT = tmp;
    withState((s) => {
      s.workspaces.w1 = { created: "now", repos: { r: { branch: "b" } } };
    });
    mkdirSync(dir(), { recursive: true });
    git(dir(), "init", "-q");
    writeFileSync(join(dir(), "a.txt"), "one\ntwo\nthree\n");
    git(dir(), "add", "a.txt");
    git(dir(), "commit", "-qm", "init");
  });
  afterEach(() => {
    saved === undefined ? delete process.env.OVERBRIDGE_ROOT : (process.env.OVERBRIDGE_ROOT = saved);
    rmSync(tmp, { recursive: true, force: true });
  });

  test("with no snapshot the turn view is empty and says no turn was recorded", () => {
    expect(renderDiff("w1", 80, "git", false, { keep: new Set() }, turn)).toBe("");
    expect(emptyMessage("w1", turn)).toContain("no turn recorded");
  });

  test("a snapshot records each repo's tree and leaves the repo's own index alone", () => {
    writeFileSync(join(dir(), "new.txt"), "hi\n");
    snapshotTurn(meta(), "w1", 5);
    const snap = readTurnSnapshot(meta(), "w1");
    expect(snap?.at).toBe(5);
    expect(Object.keys(snap?.trees ?? {})).toEqual(["r"]);
    expect(git(dir(), "status", "--porcelain").stdout.toString()).toBe("?? new.txt\n");
    expect(readFileSync(join(dir(), "a.txt"), "utf8")).toBe("one\ntwo\nthree\n");
  });

  test("the turn view shows only what changed since the snapshot, with the counts in its header", () => {
    writeFileSync(join(dir(), "a.txt"), "ONE\ntwo\nthree\n"); // before the turn: not shown
    snapshotTurn(meta(), "w1");
    writeFileSync(join(dir(), "a.txt"), "ONE\ntwo\nthree\nfour\nfive\n");
    writeFileSync(join(dir(), "b.txt"), "new\n");

    const out = strip(renderDiff("w1", 80, "git", false, { keep: new Set() }, turn));
    expect(out).toContain("last turn · focused · 2 files +3 −0");
    expect(out).toContain("four");
    expect(out).toContain("b.txt");
    expect(out).not.toContain("-one");

    // the branch view still has the earlier edit
    const branch = strip(renderDiff("w1", 80, "git", false, { keep: new Set() }, { scope: "branch", mode: "focused", relaxed: false }));
    expect(branch).toContain("branch · focused · 1 file +3 −1");
  });

  test("a snapshot that records nothing drops the previous turn's start instead of keeping it", () => {
    snapshotTurn(meta(), "w1");
    expect(readTurnSnapshot(meta(), "w1")).toBeDefined();

    rmSync(join(dir(), ".git"), { recursive: true, force: true });
    snapshotTurn(meta(), "w1");

    expect(readTurnSnapshot(meta(), "w1")).toBeUndefined();
  });

  test("the environment switch and a spent time budget both leave the turn start unrecorded", () => {
    snapshotTurn(meta(), "w1");
    process.env[NO_SNAPSHOT_ENV] = "1";

    try {
      snapshotTurn(meta(), "w1");
    } finally {
      delete process.env[NO_SNAPSHOT_ENV];
    }

    expect(readTurnSnapshot(meta(), "w1")).toBeUndefined();

    snapshotTurn(meta(), "w1", Date.now(), -1);
    expect(readTurnSnapshot(meta(), "w1")).toBeUndefined();
  });

  test("a turn that changed nothing renders nothing", () => {
    snapshotTurn(meta(), "w1");
    expect(renderDiff("w1", 80, "git", false, { keep: new Set() }, turn)).toBe("");
    expect(emptyMessage("w1", turn)).toBe("no changes in the last turn");
  });

  test("the full mode's turn view uses the plain diff of the two trees", () => {
    snapshotTurn(meta(), "w1");
    writeFileSync(join(dir(), "a.txt"), "one\ntwo\nthree\nfour\n");
    const out = strip(renderDiff("w1", 80, "git", false, undefined, { scope: "turn", mode: "full", relaxed: false }));
    expect(out).toContain("turn · full · 1 file +1 −0");
    expect(out).toContain("+four");
  });
});
