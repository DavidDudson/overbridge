import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { agentStateFile, agentStatePath, clearSubagent, clearSubagents, EndReason, listSubagents, markSubagent, readAgentState, runningSubagents, STALE_MS, SUBAGENT_MAX_MS } from "../src/agent-state";
import { clearCompact, COMPACT_MARKER_MS, markCompact, nextState, recordState, takeCompactRestart } from "../src/agent-hook";
import { limitColor, limitRows, readLimits, timeLeft, WEEK_SECS } from "../src/limits";
import { landingTab, pickNext } from "../src/next";
import { tmuxMux } from "../src/mux";
import { diffLesskey, findPane, pagerEnv, openDiffOverlay, renderDiff, togglePane } from "../src/panes";
import { fit, textWidth } from "../src/term";
import { withState } from "../src/state";

describe("landingTab", () => {
  const list = [{ tab: "@root" }, { tab: "a" }, { tab: "b", state: "done" as const }, { tab: "c" }];
  test("the tab the user came from wins while it is still listed", () => {
    expect(landingTab(list, "a", "c")).toBe("c");
    expect(landingTab(list, "a", "gone")).toBe("b");
  });
  test("then the next tab needing attention", () => {
    expect(landingTab(list, "c")).toBe("b");
  });
  test("then the tab after the removed one, else the one before", () => {
    const quiet = list.map(({ tab }) => ({ tab }));
    expect(landingTab(quiet, "a")).toBe("b");
    expect(landingTab(quiet, "c")).toBe("b");
    expect(landingTab([{ tab: "only" }], "only")).toBeUndefined();
  });
});

describe("pickNext", () => {
  const list = [
    { tab: "a", state: "done" as const },
    { tab: "b", state: "waiting" as const },
    { tab: "c", state: "bg" as const },
    { tab: "d", state: "waiting" as const },
    { tab: "e", state: "busy" as const },
  ];

  test("waiting beats done beats background, cycling from the current tab", () => {
    expect(pickNext(list, "a")).toBe("b");
    expect(pickNext(list, "b")).toBe("d");
    expect(pickNext(list, "d")).toBe("b");
  });
  test("with no waiting tab, finished comes next, then background", () => {
    expect(pickNext(list.filter((e) => e.state !== "waiting"), "e")).toBe("a");
    expect(pickNext(list.filter((e) => e.state === "bg" || e.state === "busy"), "e")).toBe("c");
  });
  test("an orchestration tab is picked like any workspace", () => {
    expect(pickNext([{ tab: "@root", state: "waiting" }, { tab: "a", state: "done" }], "a")).toBe("@root");
  });
  test("never picks the current tab, and nothing waiting is undefined", () => {
    expect(pickNext([{ tab: "a", state: "waiting" }], "a")).toBeUndefined();
    expect(pickNext([{ tab: "a", state: "busy" }, { tab: "b" }], undefined)).toBeUndefined();
  });
});

describe("term width", () => {
  test("emoji take two columns", () => {
    expect(textWidth("🟢 ab")).toBe(5);
    expect(textWidth("✅")).toBe(2);
    expect(fit("🟢🟢🟢", 5)).toBe("🟢🟢…");
  });

  test("Nerd Font glyphs take one column", () => {
    expect(textWidth("󰗠 ab")).toBe(4);
    expect(fit("󰗠󰗠󰗠󰗠", 3)).toBe("󰗠󰗠…");
    expect(textWidth(String.fromCodePoint(0xe000, 0xf8ff, 0xf0000))).toBe(3);
    expect(textWidth(fit("🟢🟢🟢", 5))).toBe(5);
  });
});

describe("limits", () => {
  const now = Date.UTC(2026, 10, 8) ;
  const secs = now / 1000;
  test("colour by projected usage at reset", () => {
    // half way through the week
    const reset = secs + WEEK_SECS / 2;
    expect(limitColor({ pct: 30, resetsAt: reset }, WEEK_SECS, secs)).toBe("green");
    expect(limitColor({ pct: 45, resetsAt: reset }, WEEK_SECS, secs)).toBe("yellow");
    expect(limitColor({ pct: 55, resetsAt: reset }, WEEK_SECS, secs)).toBe("red");
    expect(limitColor({ pct: 91, resetsAt: secs + WEEK_SECS }, WEEK_SECS, secs)).toBe("red");
  });
  test("time left", () => {
    expect(timeLeft(2 * 3600 + 10 * 60)).toBe("2h10m");
    expect(timeLeft(3 * 86400 + 4 * 3600)).toBe("3d4h");
  });
  test("rows show both limits, and a dash when unknown or stale", () => {
    const l = { at: now, fiveHour: { pct: 42, resetsAt: secs + 7800 }, weekly: { pct: 12, resetsAt: secs + 3 * 86400 } };
    const rows = limitRows(l, 30, now);
    expect(rows[0]).toContain("󰔟 Hourly 42% 2h10m");
    expect(rows[1]).toContain("󰃭 Weekly 12% 3d0h");
    expect(limitRows(undefined, 30, now).join("")).toContain("–");
    expect(limitRows({ ...l, at: now - 7 * 3600_000 }, 30, now).join("")).not.toContain("42%");
  });
});

describe("agent state with background tasks", () => {
  let tmp: string;
  const saved = process.env.OVERBRIDGE_ROOT;
  beforeEach(() => {
    tmp = realpathSync(mkdtempSync(join(tmpdir(), "overbridge-bg-")));
    process.env.OVERBRIDGE_ROOT = tmp;
    mkdirSync(join(tmp, ".overbridge"), { recursive: true });
  });
  afterEach(() => {
    saved === undefined ? delete process.env.OVERBRIDGE_ROOT : (process.env.OVERBRIDGE_ROOT = saved);
    rmSync(tmp, { recursive: true, force: true });
  });
  test("done reads as bg while a recorded background shell lives", () => {
    recordState(join(tmp, ".overbridge"), "w1", "done", Date.now(), [4242]);
    expect(readAgentState("w1", Date.now(), () => true)).toBe("bg");
    expect(readAgentState("w1", Date.now(), () => false)).toBe("done");
  });
  test("done without background shells stays done", () => {
    recordState(join(tmp, ".overbridge"), "w1", "done");
    expect(readAgentState("w1", Date.now(), () => true)).toBe("done");
    writeFileSync(agentStateFile("w1"), JSON.stringify({ state: "busy", at: Date.now(), bg: [1] }));
    expect(readAgentState("w1", Date.now(), () => true)).toBe("busy");
  });
});

describe("pane toggles", () => {
  let tmp: string;
  const saved = process.env.OVERBRIDGE_ROOT;
  beforeEach(() => {
    tmp = realpathSync(mkdtempSync(join(tmpdir(), "overbridge-panes-")));
    process.env.OVERBRIDGE_ROOT = tmp;
    withState((s) => {
      s.workspaces.w1 = { created: "now", repos: { r: { branch: "b" }, q: { branch: "c" } } };
    });
  });
  afterEach(() => {
    saved === undefined ? delete process.env.OVERBRIDGE_ROOT : (process.env.OVERBRIDGE_ROOT = saved);
    rmSync(tmp, { recursive: true, force: true });
  });

  /** A pane as `tmux list-panes -F` reports it. */
  type FakePane = { id: string; title: string; tab: string; exited?: boolean };

  const pane = (id: number, kind: string, extra: Partial<FakePane> = {}): FakePane => ({ id: `%${id}`, title: `w1 · ${kind}`, tab: "w1", ...extra });

  const fake = (panes: FakePane[]) => {
    const calls: string[][] = [];

    const exec = (cmd: string[]) => {
      const args = cmd.slice(1);
      calls.push(args);

      if (args[0] === "list-panes") return { ok: true, stdout: panes.map((p) => [p.id, p.tab, p.title, p.exited ? "1" : "0"].join("|||")).join("\n") };

      return { ok: true, stdout: "%9" };
    };

    return { calls, deps: { self: ["ob"], mux: tmuxMux(exec, { session: "s", env: { TMUX: "0", TMUX_PANE: "%1" } }) } };
  };

  test("findPane matches tab and title, and skips exited panes", () => {
    const panes = [
      { id: "1", title: "w1 · claude", tab: "w1", exited: false },
      { id: "2", title: "w1 · terminal", tab: "w1", exited: true },
      { id: "3", title: "w1 · terminal", tab: "w2", exited: false },
    ];

    expect(findPane(panes, "w1", "claude")?.id).toBe("1");
    expect(findPane(panes, "w1", "terminal")).toBeUndefined();
    expect(findPane(panes, "w1", "diff")).toBeUndefined();
  });

  test("terminal opens right of claude in the first repo, and closes on a second press", () => {
    const opening = fake([pane(1, "claude")]);
    expect(togglePane("w1", "terminal", opening.deps)).toBeUndefined();
    expect(opening.calls[1]!.slice(0, 8)).toEqual(["split-window", "-P", "-F", "#{pane_id}", "-t", "%1", "-h", "-c"]);
    expect(opening.calls[1]).toContain(join(tmp, "w1", "r"));
    expect(opening.calls[2]).toEqual(["select-pane", "-t", "%9", "-T", "w1 · terminal"]);

    const closing = fake([pane(1, "claude"), pane(5, "terminal")]);
    togglePane("w1", "terminal", closing.deps);
    expect(closing.calls.map((c) => c[0])).toEqual(["list-panes", "kill-pane", "select-window", "select-pane"]);
    expect(closing.calls[1]).toEqual(["kill-pane", "-t", "%5"]);
  });

  test("a terminal in a repo with a dev shell runs the user's shell through overbridge shell", () => {
    mkdirSync(join(tmp, "w1", "r"), { recursive: true });
    writeFileSync(join(tmp, "w1", "r", "overbridge.yml"), "shell: wrap\n");
    const f = fake([pane(1, "claude")]);
    togglePane("w1", "terminal", f.deps);
    const open = f.calls[1]!;
    expect(open).toContain(join(tmp, "w1", "r"));
    expect(open.at(-1)).toStartWith("ob shell r --ws w1 --");
    expect(open.at(-1)).toContain(process.env.SHELL || "sh");
  });

  test("diff opens the viewer as an overlay, even beside an open terminal, and leaves the terminal alone", () => {
    const f = fake([pane(1, "claude"), pane(5, "terminal")]);
    togglePane("w1", "diff", f.deps);
    const open = f.calls.find((c) => c[0] === "display-popup")!;
    expect(open.at(-1)).toBe("ob diff-viewer --ws w1");
    expect(f.calls.some((c) => c[0] === "kill-pane")).toBe(false);
  });

  test("claude focuses its pane, or says it is missing", () => {
    const f = fake([pane(1, "claude")]);
    togglePane("w1", "claude", f.deps);
    expect(f.calls[1]).toEqual(["select-window", "-t", "%1"]);
    expect(f.calls[2]).toEqual(["select-pane", "-t", "%1"]);
    expect(togglePane("w1", "claude", fake([]).deps)).toBe("no claude pane in this tab");
  });

  test("the diff overlay opens as a floating pane running the diff viewer", () => {
    const f = fake([pane(1, "claude")]);
    expect(openDiffOverlay("w1", f.deps)).toBeUndefined();
    const open = f.calls.find((c) => c[0] === "display-popup")!;
    expect(open).not.toContain("split-window");
    expect(open.at(-1)).toBe("ob diff-viewer --ws w1");
  });

  test("the overlay reports a pane the multiplexer would not open", () => {
    const failing = { self: ["ob"], mux: tmuxMux(() => ({ ok: false, stdout: "" }), { session: "s", env: { TMUX: "0" } }) };
    expect(openDiffOverlay("w1", failing)).toBe("could not open the diff viewer");
  });

  test("d runs the overlay command in the inline pager and quits in the overlay", () => {
    expect(diffLesskey(true)).toBe('#command\nd noaction !eval "$OVERBRIDGE_DIFF_OVERLAY"\\n\\n\n');
    expect(diffLesskey(false)).toBe("#command\nd quit\n");
  });

  test("the pager runs its ! commands in sh, whatever the login shell is", () => {
    const base = { SHELL: "/usr/bin/nu", PATH: "/bin", OVERBRIDGE_DIFF_OVERLAY: "stale" };
    const toggles = { scope: "a", mode: "b", context: "c" };

    const both = pagerEnv({ overlay: "echo hi", toggles }, base);
    expect(both.SHELL).toBe("/bin/sh");
    expect(both.PATH).toBe("/bin");
    expect(both.OVERBRIDGE_DIFF_OVERLAY).toBe("echo hi");
    expect([both.OVERBRIDGE_DIFF_SCOPE, both.OVERBRIDGE_DIFF_MODE, both.OVERBRIDGE_DIFF_CONTEXT]).toEqual(["a", "b", "c"]);

    const toggleOnly = pagerEnv({ toggles }, { SHELL: "/usr/bin/nu" });
    expect(toggleOnly.SHELL).toBe("/bin/sh");
    expect(toggleOnly.OVERBRIDGE_DIFF_OVERLAY).toBeUndefined();

    const overlayOnly = pagerEnv({ overlay: "echo hi" }, { SHELL: "/usr/bin/nu" });
    expect(overlayOnly.OVERBRIDGE_DIFF_SCOPE).toBeUndefined();

    expect(pagerEnv({}, { SHELL: "/usr/bin/nu" }).SHELL).toBe("/bin/sh");
    expect(base.SHELL).toBe("/usr/bin/nu");
  });
});

describe("notification types", () => {
  test("only a blocking notification is waiting", () => {
    expect(nextState("Notification", undefined, "busy", undefined, { type: "permission_prompt" })).toBe("waiting");
    expect(nextState("Notification", undefined, "busy", undefined, { type: "elicitation_dialog" })).toBe("waiting");
    expect(nextState("Notification", undefined, "done", undefined, { type: "idle_prompt" })).toBeUndefined();
    expect(nextState("Notification", undefined, "bg", undefined, { type: "auth_success" })).toBeUndefined();
  });

  test("a Claude that sends no type is judged by its idle message", () => {
    expect(nextState("Notification", undefined, "done", undefined, { message: "Claude is waiting for your input" })).toBeUndefined();
    expect(nextState("Notification", undefined, "busy", undefined, { message: "Claude needs your permission to use Bash" })).toBe("waiting");
  });
});

describe("subagents", () => {
  const dir = mkdtempSync(join(tmpdir(), "overbridge-sub-"));
  const meta2 = join(dir, ".overbridge");
  const save = process.env.OVERBRIDGE_ROOT;
  beforeEach(() => {
    process.env.OVERBRIDGE_ROOT = dir;
    mkdirSync(join(meta2, "agent"), { recursive: true });
  });
  afterEach(() => {
    save === undefined ? delete process.env.OVERBRIDGE_ROOT : (process.env.OVERBRIDGE_ROOT = save);
    clearSubagents(meta2, "w1");
  });
  const put = (state: string, at: number) => writeFileSync(agentStatePath(meta2, "w1"), JSON.stringify({ state, at }));

  test("done reads as bg while a subagent runs, and as done after it stops", () => {
    put("done", Date.now());
    markSubagent(meta2, "w1", "a1");
    expect(readAgentState("w1")).toBe("bg");
    clearSubagent(meta2, "w1", "a1");
    expect(readAgentState("w1")).toBe("done");
  });

  test("a running subagent keeps a quiet busy turn from going stale", () => {
    put("busy", Date.now() - STALE_MS.busy - 1000);
    expect(readAgentState("w1")).toBeUndefined();
    markSubagent(meta2, "w1", "a1");
    expect(readAgentState("w1")).toBe("busy");
  });

  test("a leaked marker stops counting", () => {
    markSubagent(meta2, "w1", "a1");
    expect(runningSubagents(meta2, "w1", Date.now() + SUBAGENT_MAX_MS + 1)).toBe(0);
  });

  test("lists running subagents with their type; a type that is not a plain name is dropped", () => {
    markSubagent(meta2, "w1", "a1", "overbridge-review:persona-x");
    markSubagent(meta2, "w1", "a2", "bad type;rm");
    expect(listSubagents(meta2, "w1").map(({ id, type }) => ({ id, type }))).toEqual([
      { id: "a1", type: "overbridge-review:persona-x" },
      { id: "a2", type: "" },
    ]);
    expect(listSubagents(meta2, "w1", Date.now() + SUBAGENT_MAX_MS + 1)).toEqual([]);
  });
});

describe("nextState", () => {
  test("a started or cleared session is empty; resume and compact are idle", () => {
    expect(nextState("SessionStart", "clear", undefined)).toBe("empty");
    expect(nextState("SessionStart", "startup", "done")).toBe("empty");
    expect(nextState("SessionStart", "resume", undefined)).toBe("idle");
    expect(nextState("SessionStart", "compact", undefined)).toBe("idle");
  });
  test("the idle notification does not turn empty into waiting", () => {
    expect(nextState("Notification", undefined, "empty")).toBeUndefined();
    expect(nextState("Notification", undefined, "busy")).toBe("waiting");
    expect(nextState("UserPromptSubmit", undefined, "empty")).toBe("busy");
  });
  test("a permission request waits and a failed tool carries on", () => {
    expect(nextState("PermissionRequest", undefined, "busy")).toBe("waiting");
    expect(nextState("PostToolUseFailure", undefined, "waiting")).toBe("busy");
    expect(nextState("UserPromptSubmit", undefined, "empty")).toBe("busy");
  });
  test("a session ended by /clear or /resume records nothing; any other end is end", () => {
    expect(nextState("SessionEnd", undefined, undefined, EndReason.Clear)).toBeUndefined();
    expect(nextState("SessionEnd", undefined, undefined, EndReason.Resume)).toBeUndefined();
    expect(nextState("SessionEnd", undefined, undefined, EndReason.PromptInputExit)).toBe("end");
    expect(nextState("SessionEnd", undefined, undefined, EndReason.Other)).toBe("end");
    expect(nextState("SessionEnd", undefined, undefined)).toBe("end");
  });
});

describe("auto-compact restart", () => {
  let meta: string;
  beforeEach(() => {
    meta = realpathSync(mkdtempSync(join(tmpdir(), "overbridge-compact-")));
  });
  afterEach(() => rmSync(meta, { recursive: true, force: true }));

  test("a stop right after an auto-compact is restarted, once", () => {
    markCompact(meta, "w1", 1_000);
    expect(takeCompactRestart(meta, "w1", 2_000)).toBe(true);
    expect(takeCompactRestart(meta, "w1", 2_000)).toBe(false);
  });
  test("no marker, a cleared marker or a stale one means a normal stop", () => {
    expect(takeCompactRestart(meta, "w1")).toBe(false);
    markCompact(meta, "w1", 1_000);
    clearCompact(meta, "w1");
    expect(takeCompactRestart(meta, "w1", 2_000)).toBe(false);
    markCompact(meta, "w1", 1_000);
    expect(takeCompactRestart(meta, "w1", 1_000 + COMPACT_MARKER_MS)).toBe(false);
  });
  test("markers are per workspace", () => {
    markCompact(meta, "w1", 1_000);
    expect(takeCompactRestart(meta, "w2", 1_500)).toBe(false);
    expect(takeCompactRestart(meta, "w1", 1_500)).toBe(true);
  });
});

describe("renderDiff", () => {
  let tmp: string;
  const saved = process.env.OVERBRIDGE_ROOT;
  const git = (dir: string, ...args: string[]) => Bun.spawnSync({ cmd: ["git", "-C", dir, "-c", "user.name=t", "-c", "user.email=t@t", ...args], stdout: "pipe", stderr: "pipe" });

  beforeEach(() => {
    tmp = realpathSync(mkdtempSync(join(tmpdir(), "overbridge-diff-")));
    process.env.OVERBRIDGE_ROOT = tmp;
    withState((s) => {
      s.workspaces.w1 = { created: "now", repos: { r: { branch: "b" }, q: { branch: "c" } } };
    });

    for (const repo of ["r", "q"]) {
      const dir = join(tmp, "w1", repo);
      mkdirSync(dir, { recursive: true });
      git(dir, "init", "-q");
      writeFileSync(join(dir, "a.txt"), "one\n");
      git(dir, "add", "a.txt");
      git(dir, "commit", "-qm", "init");
    }
  });
  afterEach(() => {
    saved === undefined ? delete process.env.OVERBRIDGE_ROOT : (process.env.OVERBRIDGE_ROOT = saved);
    rmSync(tmp, { recursive: true, force: true });
  });

  test("a clean tree renders nothing", () => {
    expect(renderDiff("w1", 80, "git")).toBe("");
  });

  test("a changed file shows, with a header per repo when there are several", () => {
    writeFileSync(join(tmp, "w1", "r", "a.txt"), "two\n");
    const out = renderDiff("w1", 80, "git");
    expect(out).toContain("── r ──");
    expect(out).toContain("two");
    expect(out).not.toContain("── q ──");
  });

  test("difftastic missing falls back to the plain diff instead of reading as no changes", () => {
    writeFileSync(join(tmp, "w1", "r", "a.txt"), "two\n");
    // git runs, but `difft` is not found, so diff.external fails
    expect(renderDiff("w1", 80, "difft")).toContain("two");
  });
});
