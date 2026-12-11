import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { existsSync, mkdirSync, mkdtempSync, rmSync, utimesSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { tmuxMux } from "../src/mux";
import { ensureOrchestrationTabs, QUICK_EXIT_MS, REOPEN_LOCK_STALE_MS, reopenLockPath, restartAfter, retiredMarkerPath } from "../src/orchestration-keep";

let tmp: string;
const savedRoot = process.env.OVERBRIDGE_ROOT;

beforeEach(() => {
  tmp = mkdtempSync(join(tmpdir(), "overbridge-keep-"));
  process.env.OVERBRIDGE_ROOT = tmp;
});

afterEach(() => {
  savedRoot === undefined ? delete process.env.OVERBRIDGE_ROOT : (process.env.OVERBRIDGE_ROOT = savedRoot);
  rmSync(tmp, { recursive: true, force: true });
});

/** A fake tmux: `tabs` is its window list (names), which `new-window` appends to and `swap-window` reorders. */
function fakeTmux(initial: string[], focused = initial.at(-1) ?? "") {
  const wins = initial.map((name, i) => ({ id: `@${i + 1}`, name }));
  const calls: string[][] = [];
  const state = { focused };
  let next = initial.length + 1;
  const byId = (id: string) => wins.findIndex((w) => w.id === id);

  const one = (cmd: string[]) => {
    calls.push(cmd);
    const [, action, ...args] = cmd;
    const flag = (f: string) => args[args.indexOf(f) + 1] ?? "";

    if (action === "list-windows") {
      return { ok: true, stdout: wins.map((w) => `${w.id}|||${w.name}`).join("\n") };
    }

    if (action === "display-message") {
      return { ok: true, stdout: state.focused };
    }

    if (action === "new-window") {
      const w = { id: `@${next++}`, name: flag("-n") };

      wins.push(w);

      return { ok: true, stdout: w.id };
    }

    if (action === "swap-window") {
      const i = byId(flag("-s"));
      const j = byId(flag("-t"));

      [wins[i], wins[j]] = [wins[j]!, wins[i]!];
    }

    if (action === "select-window") {
      state.focused = wins[byId(flag("-t"))]!.name;
    }

    return { ok: true, stdout: "" };
  };

  // a chained call (`a ; b`) is run as the separate commands tmux makes of it
  const exec = (cmd: string[]) => {
    const parts: string[][] = [["tmux"]];

    for (const w of cmd.slice(1)) w === ";" ? parts.push(["tmux"]) : parts.at(-1)!.push(w);

    return parts.reduce<{ ok: boolean; stdout: string }>((_, c) => one(c), { ok: true, stdout: "" });
  };

  return {
    get tabs() {
      return wins.map((w) => w.name);
    },
    calls,
    state,
    exec,
  };
}

const deps = (exec: ReturnType<typeof fakeTmux>["exec"]) => ({ mux: tmuxMux(exec, { session: "s", env: { TMUX: "1" } }), sleep: () => {} });
const opened = (calls: string[][]) => calls.filter((c) => c[1] === "new-window").length;

describe("ensureOrchestrationTabs", () => {
  test("a closed @root tab reopens at the front and focus returns to the tab the user was on", () => {
    const z = fakeTmux(["@work", "@prs", "@requests", "@local-review", "@perf", "@explore", "w1", "w2"], "w2");
    expect(ensureOrchestrationTabs(z.tabs, deps(z.exec))).toEqual(["@root"]);
    expect(z.tabs).toEqual(["@root", "@work", "@prs", "@requests", "@local-review", "@perf", "@explore", "w1", "w2"]);
    expect(z.state.focused).toBe("w2");
    expect(existsSync(reopenLockPath("@root"))).toBe(false);
  });

  test("does nothing when the tab is there, or outside tmux", () => {
    const z = fakeTmux(["@root", "@work", "@prs", "@requests", "@local-review", "@perf", "@explore", "w1"]);
    expect(ensureOrchestrationTabs(z.tabs, deps(z.exec))).toEqual([]);
    expect(ensureOrchestrationTabs([], deps(z.exec))).toEqual([]);
    expect(z.calls).toEqual([]);
  });

  test("two sidebars noticing at once open one copy: the second re-checks under the lock", () => {
    const z = fakeTmux(["@work", "@prs", "@requests", "@local-review", "@perf", "@explore", "w1"]);
    const stale = [...z.tabs];
    ensureOrchestrationTabs(stale, deps(z.exec));
    ensureOrchestrationTabs(stale, deps(z.exec));
    expect(opened(z.calls)).toBe(1);
    expect(z.tabs.filter((t) => t === "@root")).toHaveLength(1);
  });

  test("a live lock held by another sidebar means hands off", () => {
    const z = fakeTmux(["@work", "@prs", "@requests", "@local-review", "@perf", "@explore", "w1"]);
    mkdirSync(dirname(reopenLockPath("@root")), { recursive: true });
    writeFileSync(reopenLockPath("@root"), "");
    expect(ensureOrchestrationTabs(z.tabs, deps(z.exec))).toEqual([]);
    expect(z.calls).toEqual([]);
  });

  test("closes a tab an older build opened that no longer exists, once per root", () => {
    const z = fakeTmux(["@root", "@work", "@prs", "@reviews", "@requests", "@local-review", "@perf", "@checks", "@frozen", "@explore", "w1"]);
    expect(ensureOrchestrationTabs(z.tabs, deps(z.exec))).toEqual([]);
    expect(z.calls.filter((c) => c[1] === "kill-window").map((c) => c.at(-1))).toEqual(["@8", "@9", "@4"]);
    expect(opened(z.calls)).toBe(0);
    expect(existsSync(retiredMarkerPath("@checks"))).toBe(true);

    // a sidebar on the older build reopened them: this build leaves them be
    const again = fakeTmux(["@root", "@work", "@prs", "@reviews", "@requests", "@local-review", "@perf", "@checks", "@frozen", "@explore", "w1"]);
    ensureOrchestrationTabs(again.tabs, deps(again.exec));
    expect(again.calls.filter((c) => c[1] === "kill-window")).toEqual([]);
  });

  test("a stale lock from a dead sidebar is taken over", () => {
    const z = fakeTmux(["@work", "@prs", "@requests", "@local-review", "@perf", "@explore", "w1"]);
    mkdirSync(dirname(reopenLockPath("@root")), { recursive: true });
    writeFileSync(reopenLockPath("@root"), "");
    const old = (Date.now() - REOPEN_LOCK_STALE_MS - 1_000) / 1_000;
    utimesSync(reopenLockPath("@root"), old, old);
    expect(ensureOrchestrationTabs(z.tabs, deps(z.exec))).toEqual(["@root"]);
  });
});

describe("restartAfter", () => {
  test("a session that ran a while restarts at once and resets the streak", () => {
    expect(restartAfter(QUICK_EXIT_MS * 10, 7)).toEqual({ streak: 0, delayMs: 0 });
  });

  test("quick exits restart at once, then back off doubling up to 30s", () => {
    expect(restartAfter(10, 0)).toEqual({ streak: 1, delayMs: 0 });
    expect(restartAfter(10, 1)).toEqual({ streak: 2, delayMs: 0 });
    expect(restartAfter(10, 2)).toEqual({ streak: 3, delayMs: 1_000 });
    expect(restartAfter(10, 3)).toEqual({ streak: 4, delayMs: 2_000 });
    expect(restartAfter(10, 20).delayMs).toBe(30_000);
  });
});
