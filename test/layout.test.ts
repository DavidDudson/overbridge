import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { ORCHESTRATION_TABS } from "../src/orchestration";
import { root, worktreePath, wsDir } from "../src/paths";
import { withState } from "../src/state";
import { agentDir, canResume, chooseLayout, layoutKdl, newTabKdl, orchestrationTabSpec, resumable, SIDEBAR_WIDTH, specKdl, TOP_ROWS, transcriptDir, userLayoutPath, workspaceTabSpec, zellijConfigDir } from "../src/layout";
import { tabFill } from "../src/tmux-layout";

const self = ["overbridge"];
const tabs = (kdl: string) => kdl.match(/\btab name=/g)?.length ?? 0;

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

describe("layoutKdl", () => {
  test("one tab per workspace, however many there are, after the orchestration tabs", () => {
    for (const n of [0, 1, 4, 5, 9]) expect(tabs(layoutKdl(Array.from({ length: n }, (_, i) => `w${i}`), self))).toBe(n + ORCHESTRATION_TABS.length);
  });

  test("the root orchestration tab comes first and has focus: sidebar and Claude in the root, no top panel", () => {
    const kdl = layoutKdl(["a", "b"], self);
    const [first, ...rest] = kdl.split(/\n(?=  tab )/).slice(1);
    expect(first).toStartWith('  tab name="@root" focus=true {');
    expect(first).toContain(`cwd=${JSON.stringify(root())}`);
    expect(first).toContain('args "sidebar" "--ws" "@root"');
    expect(first).toContain('args "claude" "@root"\n');
    expect(first).not.toContain('name="top"');

    for (const tab of rest) expect(tab.split("\n")[0]).not.toContain("focus=true");
  });

  test("the root tab resumes with --continue when it has a transcript", () => {
    expect(layoutKdl(["a"], self, { resume: new Set(["@root"]) })).toContain('args "claude" "@root" "--continue"');
  });

  test("every tab has sidebar, top panel, and agent in the workspace dir", () => {
    const kdl = layoutKdl(["a", "b"], self);

    for (const ws of ["a", "b"]) {
      expect(kdl).toContain(`args "sidebar" "--ws" "${ws}"`);
      expect(kdl).toContain(`args "top" "--ws" "${ws}"`);
      expect(kdl).toContain(`args "claude" "${ws}"`);
    }

    expect(kdl).toContain(`size=${SIDEBAR_WIDTH}`);
    expect(kdl).toContain(`size=${TOP_ROWS}`);
  });

  test("neither the tab bar nor the status bar plugin is loaded", () => {
    const kdl = layoutKdl(["a"], self);
    expect(kdl).not.toContain("tab-bar");
    expect(kdl).not.toContain("status-bar");
    expect(kdl).not.toContain("default_tab_template");
  });

  test("the sidebar takes focus in its tab", () => {
    expect(layoutKdl(["a"], self)).toMatch(/name="sidebar"[^\n]*focus=true/);
  });

  test("only workspaces with a transcript start the agent with --continue", () => {
    const kdl = layoutKdl(["a", "b"], self, { resume: new Set(["b"]) });
    expect(kdl).toContain('args "claude" "a"\n');
    expect(kdl).toContain('args "claude" "b" "--" "--continue"');
  });

  test("sidebar width is configurable", () => {
    expect(layoutKdl(["a"], self, { sidebarWidth: 40 })).toContain("size=40");
  });

  test("is idempotent", () => {
    expect(layoutKdl(["a", "b"], self)).toBe(layoutKdl(["a", "b"], self));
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

describe("user layout", () => {
  test("config dir: ZELLIJ_CONFIG_DIR, then XDG_CONFIG_HOME, then ~/.config", () => {
    expect(zellijConfigDir({ ZELLIJ_CONFIG_DIR: "/z" }, "/h")).toBe("/z");
    expect(zellijConfigDir({ XDG_CONFIG_HOME: "/x" }, "/h")).toBe("/x/zellij");
    expect(zellijConfigDir({}, "/h")).toBe("/h/.config/zellij");
  });

  test("a user file wins over the generated layout", () => {
    const path = join(tmp, "layouts", "overbridge.kdl");
    expect(chooseLayout(["a"], self, "zellij", "workspaces", path).source).toBe("generated");
    mkdirSync(join(tmp, "layouts"));
    writeFileSync(path, "layout {}\n");
    expect(chooseLayout(["a"], self, "zellij", "workspaces", path)).toEqual({ source: "user", path });
  });

  test("tmux has no user layout file: it always gets the generated script and its config", () => {
    const path = join(tmp, "layouts", "overbridge.kdl");
    mkdirSync(join(tmp, "layouts"), { recursive: true });
    writeFileSync(path, "layout {}\n");
    const choice = chooseLayout(["a"], self, "tmux", "workspaces", path);
    expect(choice.source).toBe("generated");

    if (choice.source === "generated") {
      expect(choice.text).toStartWith('"new-session"');
      expect(choice.conf).toContain("set -g prefix None");
    }
  });

  test("the user path is layouts/overbridge.kdl in the config dir", () => {
    expect(userLayoutPath("/z")).toBe("/z/layouts/overbridge.kdl");
  });
});

describe("newTabKdl", () => {
  test("holds exactly one tab, focused, with the same panes as the full layout", () => {
    const kdl = newTabKdl("gh-app-12", self, { focus: true });
    expect(tabs(kdl)).toBe(1);
    expect(kdl).toContain('tab name="gh-app-12" focus=true');
    expect(kdl).toContain('"sidebar" "--ws" "gh-app-12"');
    expect(kdl).not.toContain("status-bar");
  });

  test("a prompt reaches the agent after its own `--`; resuming continues the conversation first", () => {
    expect(newTabKdl("ENG-1", self, { prompt: "/start-item ENG-1" })).toContain('args "claude" "ENG-1" "--" "--" "/start-item ENG-1"');
    const resumed = newTabKdl("ENG-1", self, { prompt: "/start-item ENG-1", resume: true });
    expect(resumed).toContain('args "claude" "ENG-1" "--" "--continue" "--" "/start-item ENG-1"');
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
    const kdl = layoutKdl(["a"], self, { agentDirs: { a: worktreePath("a", "app") } });
    const tab = kdl.split(/\n(?=  tab )/).find((t) => t.startsWith('  tab name="a"'))!;
    expect(tab).toMatch(new RegExp(`name="a · claude"[^\\n]*cwd=${JSON.stringify(worktreePath("a", "app")).replace(/[/]/g, "\\/")}`));
    expect(tab).toMatch(new RegExp(`name="sidebar"[^\\n]*cwd=${JSON.stringify(wsDir("a")).replace(/[/]/g, "\\/")}`));
    expect(newTabKdl("a", self, { agentCwd: "/x/y" })).toContain('cwd="/x/y"');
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
      command: ["overbridge", "diff", "--ws", "w1", "--follow"],
      borderless: true,
      frame: { ws: "w1", kind: "diff", self },
    });
    expect(orchestrationTabSpec(ORCHESTRATION_TABS[0]!, self).side).toBeUndefined();
  });

  test("the zellij session layout leaves it out, so a tab still fits a terminal that starts at 80 columns", () => {
    const kdl = layoutKdl(["w1"], self);

    expect(kdl).toContain('name="w1 · claude"');
    expect(kdl).not.toContain("w1 · diff");
    expect(newTabKdl("w1", self)).toContain('name="w1 · diff"');
  });

  test("zellij puts it beside the agent, under the top panel", () => {
    const kdl = specKdl(workspaceTabSpec("w1", self));
    expect(kdl).toContain('args "diff" "--ws" "w1" "--follow"');
    expect(kdl.indexOf('name="top"')).toBeLessThan(kdl.indexOf('name="w1 · claude"'));
    expect(kdl.indexOf('name="w1 · claude"')).toBeLessThan(kdl.indexOf('name="w1 · diff"'));
    // sidebar | rest, claude | diff, and a left | pane | right row inside each of the two frames
    expect(kdl.match(/split_direction="vertical"/g)?.length).toBe(4);
  });

  test("zellij frames the agent and the diff in four edge panes that leave with the pane, and neither pane draws its own border", () => {
    const kdl = specKdl(workspaceTabSpec("w1", self));
    const lines = kdl.split("\n");

    for (const kind of ["claude", "diff"]) {
      for (const side of ["top", "bottom", "left", "right"]) {
        expect(lines.find((l) => l.includes(`name="w1 · ${kind} · frame ${side}"`))).toContain("size=1 borderless=true close_on_exit=true");
        expect(kdl).toContain(`args "frame-edge" "--side" "${side}" "--ws" "w1" "--kind" "${kind}" "--title" "w1 · ${kind}"`);
      }

      expect(lines.find((l) => l.includes(`name="w1 · ${kind}" `))).toContain("borderless=true");
    }
  });

  test("a tab's own panes (not the agent) get no frame edges", () => {
    const own = ORCHESTRATION_TABS.find((t) => t.pane);
    expect(specKdl(orchestrationTabSpec(own!, self))).not.toContain("frame-edge");
  });

  test("tmux splits it off the agent first, then spans the top panel across both; it gives the agent and the diff a titled border row instead of frame edges", () => {
    const cmds = tabFill("@3", workspaceTabSpec("w1", self));
    const verbs = cmds.map((c) => `${c[0]}${c.includes("-f") ? " -f" : ""}${c.includes("-L") ? " -L" : ""}`);
    expect(verbs).toEqual(["select-pane", "set-option", "split-window", "select-pane", "set-option", "select-pane -L", "split-window -f", "select-pane", "split-window -f", "select-pane"]);
    expect(cmds[2]).toContain("-h");
    expect(cmds[3]).toEqual(["select-pane", "-t", "@3", "-T", "w1 · diff"]);
    expect(cmds[1]).toEqual(["set-option", "-p", "-t", "@3", "pane-border-status", "top"]);
    expect(cmds[4]).toEqual(cmds[1]);
    expect(JSON.stringify(cmds)).not.toContain("frame-edge");
  });
});
