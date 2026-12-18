import { describe, expect, test } from "bun:test";
import { focusClaude, hasAgentPane } from "../src/panes";
import { holderNote, type State } from "../src/state";
import { tmuxMux } from "../src/mux";
import type { RunResult } from "../src/util";

const ok = (stdout = ""): RunResult => ({ ok: true, code: 0, stdout, stderr: "" });
const failed = (stderr = ""): RunResult => ({ ok: false, code: 1, stdout: "", stderr });

describe("a claim refusal", () => {
  const created = "2026-12-01T00:00:00.000Z";
  const removing = { since: created, pid: process.pid };

  test("a claim refusal says when the holder is being removed", () => {
    const s: State = { version: 1, workspaces: { w: { created, repos: {}, removing }, v: { created, repos: {} } } };
    expect(holderNote(s, "w")).toContain("w is being removed");
    expect(holderNote(s, "v")).toBe("");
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
