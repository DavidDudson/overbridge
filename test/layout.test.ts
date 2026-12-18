import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { ORCHESTRATION_TABS } from "../src/orchestration";
import { root, worktreePath, wsDir } from "../src/paths";
import { withState } from "../src/state";
import { agentDir, canResume, chooseLayout, layoutSpecs, orchestrationTabSpec, resumable, SIDEBAR_WIDTH, transcriptDir, workspaceTabSpec } from "../src/layout";
import { TOP_ROWS } from "../src/pane-widths";
import { layoutScript, tabFill } from "../src/tmux-layout";

const self = ["overbridge"];
const script = (workspaces: string[], s: string[], opts = {}) => layoutScript("s", layoutSpecs(workspaces, s, opts));
const tabs = (text: string) => text.match(/^"new-(?:session|window)"/gm)?.length ?? 0;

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

describe("layout script", () => {
  test("one tab per workspace, however many there are, after the orchestration tabs", () => {
    for (const n of [0, 1, 4, 5, 9]) expect(tabs(script(Array.from({ length: n }, (_, i) => `w${i}`), self))).toBe(n + ORCHESTRATION_TABS.length);
  });

  test("the root orchestration tab comes first and has focus: sidebar and Claude in the root, no top panel", () => {
    const [first, ...rest] = layoutSpecs(["a", "b"], self);
    expect(first!.name).toBe("@root");
    expect(first!.focus).toBe(true);
    expect(first!.main.cwd).toBe(root());
    expect(first!.sidebar.command).toEqual([...self, "sidebar", "--ws", "@root"]);
    expect(first!.main.command).toEqual([...self, "claude", "@root"]);
    expect(first!.top).toBeUndefined();

    for (const tab of rest) expect(tab.focus).toBe(false);
  });

  test("the root tab resumes with --continue when it has a transcript", () => {
    expect(layoutSpecs(["a"], self, { resume: new Set(["@root"]) })[0]!.main.command).toEqual([...self, "claude", "@root", "--continue"]);
  });

  test("every tab has sidebar, top panel, and agent in the workspace dir", () => {
    const specs = layoutSpecs(["a", "b"], self);

    for (const ws of ["a", "b"]) {
      const spec = specs.find((s) => s.name === ws)!;
      expect(spec.sidebar.command).toEqual([...self, "sidebar", "--ws", ws]);
      expect(spec.top!.command).toEqual([...self, "top", "--ws", ws]);
      expect(spec.main.command).toEqual([...self, "claude", ws]);
      expect(spec.sidebar.size).toBe(SIDEBAR_WIDTH);
      expect(spec.top!.size).toBe(TOP_ROWS);
    }
  });

  test("the first tab is created by new-session and the others by new-window, then the first is selected", () => {
    const lines = script(["a"], self).trim().split("\n");
    expect(lines[0]).toStartWith('"new-session"');
    expect(lines.filter((l) => l.startsWith('"new-window"'))).toHaveLength(ORCHESTRATION_TABS.length);
    expect(lines.at(-1)).toBe('"select-window" "-t" "s:0"');
  });

  test("the sidebar is the last pane of a tab to be split, so it ends up focused", () => {
    const cmds = tabFill("@1", workspaceTabSpec("a", self));
    expect(cmds.at(-2)![0]).toBe("split-window");
    expect(cmds.at(-1)).toEqual(["select-pane", "-t", "@1", "-T", "sidebar"]);
  });

  test("only workspaces with a transcript start the agent with --continue", () => {
    const specs = layoutSpecs(["a", "b"], self, { resume: new Set(["b"]) });
    expect(specs.find((s) => s.name === "a")!.main.command).toEqual([...self, "claude", "a"]);
    expect(specs.find((s) => s.name === "b")!.main.command).toEqual([...self, "claude", "b", "--", "--continue"]);
  });

  test("sidebar width is configurable", () => {
    expect(layoutSpecs(["a"], self, { sidebarWidth: 40 }).every((s) => s.sidebar.size === 40)).toBe(true);
  });

  test("is idempotent", () => {
    expect(script(["a", "b"], self)).toBe(script(["a", "b"], self));
  });
});

describe("transcripts", () => {
  test("resumable sees a .jsonl transcript for the workspace dir", () => {
    const home = join(tmp, "home");
    mkdirSync(transcriptDir(wsDir("a"), home), { recursive: true });
    writeFileSync(join(transcriptDir(wsDir("a"), home), "s.jsonl"), "{}\n");
    mkdirSync(transcriptDir(wsDir("b"), home), { recursive: true });
    expect([...resumable(["a", "b", "c"], home)]).toEqual(["a"]);
  });

  test("resumable sees a transcript for the root as the root orchestration tab", () => {
    const home = join(tmp, "home");
    mkdirSync(transcriptDir(root(), home), { recursive: true });
    writeFileSync(join(transcriptDir(root(), home), "s.jsonl"), "{}\n");
    expect([...resumable(["a"], home)]).toEqual(["@root"]);
  });
});

describe("chooseLayout", () => {
  test("gives the generated script and the tmux config", () => {
    const choice = chooseLayout(["a"], self, "workspaces");
    expect(choice.text).toStartWith('"new-session"');
    expect(choice.conf).toContain("set -g prefix None");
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

  test("the claude pane opens in the agent dir; sidebar and top stay in the root", () => {
    const spec = layoutSpecs(["a"], self, { agentDirs: { a: worktreePath("a", "app") } }).find((s) => s.name === "a")!;
    expect(spec.main.cwd).toBe(worktreePath("a", "app"));
    expect(spec.sidebar.cwd).toBe(wsDir("a"));
    expect(spec.top!.cwd).toBe(wsDir("a"));
    expect(workspaceTabSpec("a", self, { agentCwd: "/x/y" }).main.cwd).toBe("/x/y");
  });

  test("resumable looks in the agent dir", () => {
    transcript(worktreePath("a", "app"));
    expect([...resumable(["a"], home(), { a: worktreePath("a", "app") })]).toEqual(["a"]);
    expect([...resumable(["a"], home())]).toEqual([]);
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
