import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { withState } from "../src/state";
import { tmuxConf } from "../src/tmux-layout";
import { NO_SNAPSHOT_ENV, snapshotTurn } from "../src/turn-snapshot";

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
  /** The turn start the snapshot wrote: `{ at, trees }`, or undefined when none is recorded. */

  const readTurnSnapshot = (metaDir: string, ws: string): { at: number; trees: Record<string, string> } | undefined => {
    try {
      return JSON.parse(readFileSync(join(metaDir, "turn", `${ws}.json`), "utf8"));
    } catch {
      return undefined;
    }
  };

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

  test("a snapshot records each repo's tree and leaves the repo's own index alone", () => {
    writeFileSync(join(dir(), "new.txt"), "hi\n");
    snapshotTurn(meta(), "w1", 5);
    const snap = readTurnSnapshot(meta(), "w1");
    expect(snap?.at).toBe(5);
    expect(Object.keys(snap?.trees ?? {})).toEqual(["r"]);
    expect(git(dir(), "status", "--porcelain").stdout.toString()).toBe("?? new.txt\n");
    expect(readFileSync(join(dir(), "a.txt"), "utf8")).toBe("one\ntwo\nthree\n");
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
});
