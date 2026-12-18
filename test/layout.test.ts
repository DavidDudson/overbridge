import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { ORCHESTRATION_TABS } from "../src/orchestration";
import { root, worktreePath, wsDir } from "../src/paths";
import { withState } from "../src/state";
import { agentDir, canResume, orchestrationTabSpec, transcriptDir, workspaceTabSpec } from "../src/layout";
import { tabFill } from "../src/tmux-layout";

const self = ["overbridge"];

let tmp: string;
const savedRoot = process.env.OVERBRIDGE_ROOT;

beforeEach(() => {
  tmp = mkdtempSync(join(tmpdir(), "overbridge-layout-"));
  process.env.OVERBRIDGE_ROOT = tmp;
});

afterEach(() => {
  savedRoot === undefined ? delete process.env.OVERBRIDGE_ROOT : (process.env.OVERBRIDGE_ROOT = savedRoot);
  rmSync(tmp, { recursive: true, force: true });
});

describe("a tab's panes", () => {
  test("the sidebar is the last pane of a tab to be split, so it ends up focused", () => {
    const cmds = tabFill("@1", workspaceTabSpec("a", self));
    expect(cmds.at(-2)![0]).toBe("split-window");
    expect(cmds.at(-1)).toEqual(["select-pane", "-t", "@1", "-T", "sidebar"]);
  });
});

describe("a single workspace tab", () => {
  test("a prompt reaches the agent after its own `--`; resuming continues the conversation first", () => {
    expect(workspaceTabSpec("ENG-1", self, { prompt: "/loop-item ENG-1" }).main.command).toEqual([...self, "claude", "ENG-1", "--", "--", "/loop-item ENG-1"]);
    const resumed = workspaceTabSpec("ENG-1", self, { prompt: "/loop-item ENG-1", resume: true });
    expect(resumed.main.command).toEqual([...self, "claude", "ENG-1", "--", "--continue", "--", "/loop-item ENG-1"]);
  });
});

describe("canResume", () => {
  const home = () => join(tmp, "home");

  test("a workspace with no conversation has nothing to continue, so its first launch must start fresh", () => {
    withState((s) => {
      s.workspaces.w1 = { created: "now", repos: { app: { branch: "b" } } };
    });
    expect(canResume("w1", home())).toBe(false);
    mkdirSync(transcriptDir(worktreePath("w1", "app"), home()), { recursive: true });
    expect(canResume("w1", home())).toBe(false);
    writeFileSync(join(transcriptDir(worktreePath("w1", "app"), home()), "s.jsonl"), "{}\n");
    expect(canResume("w1", home())).toBe(true);
  });

  test("agy starts afresh by itself, so it always may", () => {
    withState((s) => {
      s.workspaces.a = { created: "now", repos: {}, agent: "agy" };
    });
    expect(canResume("a", home())).toBe(true);
  });
});

describe("agentDir", () => {
  const home = () => join(tmp, "home");

  const transcript = (dir: string) => {
    mkdirSync(transcriptDir(dir, home()), { recursive: true });
    writeFileSync(join(transcriptDir(dir, home()), "s.jsonl"), "{}\n");
  };

  test("the workspace root with no repo", () => {
    expect(agentDir("a", [], home())).toBe(wsDir("a"));
  });

  test("the only repo's worktree", () => {
    expect(agentDir("a", ["app"], home())).toBe(worktreePath("a", "app"));
  });

  test("the first repo when there are several", () => {
    expect(agentDir("a", ["app", "lib"], home())).toBe(worktreePath("a", "app"));
  });

  test("a workspace whose only transcripts are in its root keeps the root, so --continue still resumes", () => {
    transcript(wsDir("a"));
    expect(agentDir("a", ["app"], home())).toBe(wsDir("a"));
    transcript(worktreePath("a", "app"));
    expect(agentDir("a", ["app"], home())).toBe(worktreePath("a", "app"));
  });

  test("the claude pane opens in the agent dir when one is given", () => {
    expect(workspaceTabSpec("a", self, { agentCwd: "/x/y" }).main.cwd).toBe("/x/y");
  });
});

describe("the diff pane a workspace tab opens with", () => {
  test("the spec holds a diff pane titled the way the diff button finds it", () => {
    const spec = workspaceTabSpec("w1", self);
    expect(spec.side).toEqual({
      name: "w1 · diff",
      cwd: wsDir("w1"),
      command: ["overbridge", "diff", "pane", "--ws", "w1"],
      frame: true,
    });
    expect(orchestrationTabSpec(ORCHESTRATION_TABS[0]!, self).side).toBeUndefined();
  });

  test("it is split off the agent first, then the top panel spans both; the agent and the diff get a titled border row", () => {
    const cmds = tabFill("@3", workspaceTabSpec("w1", self));
    const verbs = cmds.map((c) => `${c[0]}${c.includes("-f") ? " -f" : ""}${c.includes("-L") ? " -L" : ""}`);
    expect(verbs).toEqual(["select-pane", "set-option", "split-window", "select-pane", "set-option", "select-pane -L", "split-window", "select-pane", "set-option", "select-pane", "split-window -f", "select-pane", "split-window -f", "select-pane"]);
    expect(cmds[2]).toContain("-h");
    expect(cmds[3]).toEqual(["select-pane", "-t", "@3", "-T", "w1 · diff"]);
    expect(cmds[1]).toEqual(["set-option", "-p", "-t", "@3", "pane-border-status", "top"]);
    expect(cmds[4]).toEqual(cmds[1]);
  });

  test("the turns panel is split above the agent, small, and the agent keeps the focus", () => {
    const cmds = tabFill("@3", workspaceTabSpec("w1", self));
    const split = cmds[6]!;

    expect(split.slice(0, 7)).toEqual(["split-window", "-b", "-v", "-l", "6", "-t", "@3"]);
    expect(split.at(-1)).toContain("turns --ws w1");
    expect(cmds[7]).toEqual(["select-pane", "-t", "@3", "-T", "w1 · turns"]);
    expect(cmds[9]).toEqual(["select-pane", "-t", "@3", "-D"]);
    expect(orchestrationTabSpec(ORCHESTRATION_TABS[0]!, self).turns).toBeUndefined();
  });
});
