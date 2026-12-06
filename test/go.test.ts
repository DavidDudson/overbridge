import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { go, pickGo, tablessHint } from "../src/go";
import { focusClaude, hasAgentPane } from "../src/panes";
import { holderNote, type State, withState } from "../src/state";
import { tmuxMux } from "../src/mux";
import type { RunResult } from "../src/util";

const ok = (stdout = ""): RunResult => ({ ok: true, code: 0, stdout, stderr: "" });
const failed = (stderr = ""): RunResult => ({ ok: false, code: 1, stdout: "", stderr });

describe("a workspace with no tab", () => {
  const created = "2026-12-01T00:00:00.000Z";
  const removing = { since: created, pid: process.pid };

  test("go names why a workspace state holds has no tab, and what opens it", () => {
    expect(tablessHint("w", { w: { created, repos: {} } })).toBe(": w has no tab; `overbridge tab w` opens it");
    expect(tablessHint("w", { w: { created, repos: {}, iceboxed: { since: created } } })).toContain("overbridge thaw w");
    expect(tablessHint("w", { w: { created, repos: {}, removing } })).toBe(": w is being removed");
    expect(tablessHint("w", {})).toBe("");
  });

  test("a claim refusal says when the holder is being removed", () => {
    const s: State = { version: 1, workspaces: { w: { created, repos: {}, removing }, v: { created, repos: {} } } };
    expect(holderNote(s, "w")).toContain("w is being removed");
    expect(holderNote(s, "v")).toBe("");
  });
});

describe("pickGo", () => {
  const tabs = ["@root", "a", "b"];
  test("a number picks a workspace by the sidebar's 1-based order; orchestration tabs have no number", () => {
    expect(pickGo(tabs, "a", "1", 1)).toEqual({ tab: "a" });
    expect(pickGo(tabs, "a", "2", 1)).toEqual({ tab: "b" });
  });
  test("a number past the end, or zero, names the workspace count", () => {
    expect(pickGo(tabs, "a", "3", 1)).toEqual({ error: "no workspace 3: 2 workspaces" });
    expect(pickGo(tabs, "a", "0", 1)).toEqual({ error: "no workspace 0: 2 workspaces" });
    expect(pickGo(["a"], "a", "2")).toEqual({ error: "no workspace 2: 1 workspace" });
  });
  test("a name picks that tab; root reaches @root", () => {
    expect(pickGo(tabs, "a", "b")).toEqual({ tab: "b" });
    expect(pickGo(tabs, "a", "@root")).toEqual({ tab: "@root" });
    expect(pickGo(tabs, "a", "root")).toEqual({ tab: "@root" });
    expect(pickGo(tabs, "a", "zzz")).toEqual({ error: "no tab 'zzz'" });
  });
  test("next and prev step from the current tab, wrapping", () => {
    expect(pickGo(tabs, "a", "next")).toEqual({ tab: "b" });
    expect(pickGo(tabs, "b", "next")).toEqual({ tab: "@root" });
    expect(pickGo(tabs, "@root", "prev")).toEqual({ tab: "b" });
    expect(pickGo(tabs, "b", "prev")).toEqual({ tab: "a" });
  });
  test("next and prev need a current tab and another to go to", () => {
    expect(pickGo(tabs, undefined, "next")).toEqual({ error: "not on a tab" });
    expect(pickGo(tabs, "gone", "prev")).toEqual({ error: "not on a tab" });
    expect(pickGo(["a"], "a", "next")).toEqual({ error: "only one tab" });
  });
});

describe("tmux session", () => {
  test("every call targets the session by name, inside or outside tmux", () => {
    for (const env of [{}, { TMUX: "0" }]) {
      const calls: string[][] = [];
      const mux = tmuxMux((cmd) => (calls.push(cmd), ok()), { session: "s", env });
      mux.tabs();
      mux.sessionExists("s");
      expect(calls.map((c) => c.slice(0, 4))).toEqual([
        ["tmux", "list-windows", "-t", "=s"],
        ["tmux", "has-session", "-t", "=s"],
      ]);
    }
  });
});

const SEP = "|||";

/** A fake tmux with `tabs` open (window ids `@<index>`), `current` focused and `panes` listed; `goes` is whether select-window succeeds. */
const fakeTmux = (tabs: string[], current: string | undefined, panes: { id: string; tab: string; title: string }[] = [], goes = true) => {
  const calls: string[][] = [];

  const exec = (cmd: string[]): RunResult => {
    calls.push(cmd);
    const action = cmd[1];

    if (action === "list-windows") return ok(tabs.map((n, i) => `@${i}${SEP}${n}`).join("\n"));

    if (action === "display-message") return current === undefined ? failed() : ok(current);

    if (action === "list-panes") return ok(panes.map((p) => [p.id, p.tab, p.title, "0"].join(SEP)).join("\n"));

    if (action === "select-window") return goes ? ok() : failed("no such tab");

    return ok();
  };

  const actions = () => calls.map((c) => (c[1] === "select-window" || c[1] === "select-pane" ? `${c[1]} ${c[3]}` : c[1]!));

  return { calls, exec, mux: tmuxMux(exec, { session: "s", env: { TMUX: "0" } }), actions };
};

const claudePane = (tab: string, id: number) => ({ id: `%${id}`, tab, title: `${tab} · claude` });

describe("hasAgentPane", () => {
  test("needs the tab and its claude pane in a session; outside one it cannot tell, so it says yes", () => {
    expect(hasAgentPane("a", fakeTmux(["a"], "a", [claudePane("a", 4)]).mux)).toBe(true);
    expect(hasAgentPane("a", fakeTmux(["a"], "a", [{ id: "%5", tab: "a", title: "a · terminal" }]).mux)).toBe(false);
    expect(hasAgentPane("a", fakeTmux(["b"], "b", [claudePane("a", 4)]).mux)).toBe(false);
    expect(hasAgentPane("a", tmuxMux(() => ok(), { session: "s", env: {} }))).toBe(true);
  });
});

describe("focusClaude", () => {
  test("focuses the tab's claude pane", () => {
    const z = fakeTmux([], undefined, [claudePane("a", 4), claudePane("b", 7)]);
    expect(focusClaude("b", z.mux)).toBe(true);
    expect(z.actions()).toEqual(["list-panes", "select-window %7", "select-pane %7"]);
  });
  test("false, and no focus call, when the tab has none or the list is unreadable", () => {
    const z = fakeTmux([], undefined, [claudePane("a", 4)]);
    expect(focusClaude("b", z.mux)).toBe(false);
    expect(z.actions()).toEqual(["list-panes"]);
    const broken = (cmd: string[]) => (cmd[1] === "list-panes" ? ok("{nope") : z.exec(cmd));
    expect(focusClaude("a", tmuxMux(broken, { session: "s", env: { TMUX: "0" } }))).toBe(false);
  });
});

describe("go", () => {
  let tmp: string;
  const savedRoot = process.env.OVERBRIDGE_ROOT;
  beforeEach(() => {
    tmp = mkdtempSync(join(tmpdir(), "overbridge-go-"));
    process.env.OVERBRIDGE_ROOT = tmp;
    withState((s) => {
      s.workspaces.a = { created: "now", repos: {} };
      s.workspaces.b = { created: "now", repos: {} };
    });
  });
  afterEach(() => {
    savedRoot === undefined ? delete process.env.OVERBRIDGE_ROOT : (process.env.OVERBRIDGE_ROOT = savedRoot);
    rmSync(tmp, { recursive: true, force: true });
  });

  test("switches tab and lands on its claude pane", () => {
    const z = fakeTmux(["@root", "@work", "@prs", "@reviews", "@perf", "@explore", "b", "a"], "a", [claudePane("b", 9)]);
    expect(go("1", z.mux)).toBe("→ b");
    expect(z.actions()).toEqual(["list-windows", "display-message", "list-windows", "select-window @6", "list-panes", "select-window %9", "select-pane %9"]);
  });
  test("numbers count the workspaces in tab order; orchestration tabs go by name", () => {
    const z = fakeTmux(["@root", "@work", "@prs", "@reviews", "@perf", "@explore", "b", "a"], "a");
    expect(go("1", z.mux)).toBe("→ b");
    expect(go("2", z.mux)).toBe("→ a");
    expect(go("root", z.mux)).toBe("→ @root");
    expect(go("perf", z.mux)).toBe("→ @perf");
    expect(go("explore", z.mux)).toBe("→ @explore");
    expect(go("next", z.mux)).toBe("→ @root");
    expect(go("prev", z.mux)).toBe("→ b");
  });
  test("the switch stands when the tab has no claude pane", () => {
    const z = fakeTmux(["@root", "@work", "@prs", "@reviews", "@perf", "@explore", "a", "b"], "a");
    expect(go("b", z.mux)).toBe("→ b");
    expect(z.actions()).toEqual(["list-windows", "display-message", "list-windows", "select-window @7", "list-panes"]);
  });
  test("a bad target or a failed switch is an error", () => {
    expect(() => go("11", fakeTmux(["@root", "@work", "@prs", "@reviews", "@perf", "@explore", "a", "b"], "a").mux)).toThrow("no workspace 11: 2 workspaces");
    expect(() => go("next", fakeTmux(["@root", "@work", "@prs", "@reviews", "@perf", "@explore", "a", "b"], undefined).mux)).toThrow("not on a tab");
    expect(() => go("b", fakeTmux(["@root", "@work", "@prs", "@reviews", "@perf", "@explore", "a", "b"], "a", [], false).mux)).toThrow("could not switch to b: no such tab");
  });
});
