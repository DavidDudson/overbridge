import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { go, pickGo } from "../src/go";
import { focusClaude } from "../src/panes";
import { withState } from "../src/state";
import { tmuxMux } from "../src/mux";
import type { RunResult } from "../src/util";

const ok = (stdout = ""): RunResult => ({ ok: true, code: 0, stdout, stderr: "" });
const failed = (stderr = ""): RunResult => ({ ok: false, code: 1, stdout: "", stderr });

describe("pickGo", () => {
  const tabs = ["@root", "a", "b"];
  test("a number picks by the sidebar's 1-based order", () => {
    expect(pickGo(tabs, "a", "1")).toEqual({ tab: "@root" });
    expect(pickGo(tabs, "a", "3")).toEqual({ tab: "b" });
  });
  test("a number past the end, or zero, names the count", () => {
    expect(pickGo(tabs, "a", "4")).toEqual({ error: "no tab 4: 3 tabs" });
    expect(pickGo(tabs, "a", "0")).toEqual({ error: "no tab 0: 3 tabs" });
    expect(pickGo(["a"], "a", "2")).toEqual({ error: "no tab 2: 1 tab" });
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
    const z = fakeTmux(["@root", "@work", "@prs", "@reviews", "@perf", "@checks", "@frozen", "@explore", "b", "a"], "a", [claudePane("b", 9)]);
    expect(go("9", z.mux)).toBe("→ b");
    expect(z.actions()).toEqual(["list-windows", "display-message", "list-windows", "select-window @8", "list-panes", "select-window %9", "select-pane %9"]);
  });
  test("numbers follow the sidebar: orchestration tabs first, then workspaces in tab order", () => {
    const z = fakeTmux(["@root", "@work", "@prs", "@reviews", "@perf", "@checks", "@frozen", "@explore", "b", "a"], "a");
    expect(go("1", z.mux)).toBe("→ @root");
    expect(go("2", z.mux)).toBe("→ @work");
    expect(go("5", z.mux)).toBe("→ @perf");
    expect(go("perf", z.mux)).toBe("→ @perf");
    expect(go("6", z.mux)).toBe("→ @checks");
    expect(go("7", z.mux)).toBe("→ @frozen");
    expect(go("8", z.mux)).toBe("→ @explore");
    expect(go("10", z.mux)).toBe("→ a");
    expect(go("next", z.mux)).toBe("→ @root");
    expect(go("prev", z.mux)).toBe("→ b");
  });
  test("the switch stands when the tab has no claude pane", () => {
    const z = fakeTmux(["@root", "@work", "@prs", "@reviews", "@perf", "@checks", "@frozen", "@explore", "a", "b"], "a");
    expect(go("b", z.mux)).toBe("→ b");
    expect(z.actions()).toEqual(["list-windows", "display-message", "list-windows", "select-window @9", "list-panes"]);
  });
  test("a bad target or a failed switch is an error", () => {
    expect(() => go("11", fakeTmux(["@root", "@work", "@prs", "@reviews", "@perf", "@checks", "@frozen", "@explore", "a", "b"], "a").mux)).toThrow("no tab 11: 10 tabs");
    expect(() => go("next", fakeTmux(["@root", "@work", "@prs", "@reviews", "@perf", "@checks", "@frozen", "@explore", "a", "b"], undefined).mux)).toThrow("not on a tab");
    expect(() => go("b", fakeTmux(["@root", "@work", "@prs", "@reviews", "@perf", "@checks", "@frozen", "@explore", "a", "b"], "a", [], false).mux)).toThrow("could not switch to b: no such tab");
  });
});
