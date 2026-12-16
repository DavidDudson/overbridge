import { afterAll, beforeAll, describe, expect, test } from "bun:test";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { Bindings } from "../src/binding-types";
import { bindingConflicts, bindingEntries, bindingEnv, bindingFault, bindingFor, bindingLegend, bindingLines, branchNamesItem, keyOwner, newConflicts, paneBindings, prTarget, runOutcome, sendTargetOf, sendTextOf, sidebarTarget, ticketTarget, workspaceForItem } from "../src/bindings";
import { type BindingRunDeps, bindingSource, hasBindingsBlock, runBinding, spawnBounded } from "../src/bindings-run";
import { TIMED_OUT_CODE } from "../src/bounded";
import { helpGroups } from "../src/help-keys";
import { promptLine } from "../src/prompt";
import * as sidebarKeys from "../src/sidebar-keys";

const BINDINGS: Bindings = {
  sidebar: { N: { label: "note", prompt: "Note", run: 'my-notes set "$OVERBRIDGE_INPUT"' }, p: { label: "shadowed", run: "x" } },
  tickets: { T: { label: "ticket sync", send: "/ticket-sync", to: "@root" } },
  prs: { m: { label: "mine", run: "x" }, C: { label: "copy link", run: "printf %s \"$OVERBRIDGE_PR_URL\"" } },
};

describe("keyOwner", () => {
  test("digits and the pane's own keys are taken; other keys are free", () => {
    expect(keyOwner("sidebar", "1")).toBe("a number key");
    expect(keyOwner("sidebar", "p")).toBe("the Stats tab");
    expect(keyOwner("sidebar", "n")).toBe("new workspace");
    expect(keyOwner("sidebar", "P")).toBeUndefined();
    expect(keyOwner("tickets", "x")).toBe("silence");
    expect(keyOwner("tickets", "T")).toBeUndefined();
    expect(keyOwner("prs", "m")).toBe("merge");
    expect(keyOwner("prs", "W")).toBe("wake workspace");
    expect(keyOwner("prs", "P")).toBe("post");
    expect(keyOwner("prs", "C")).toBeUndefined();
  });

  test("every key constant of the sidebar, and its moves, has an owner, so a new one can never be shadowed by a binding", () => {
    const constants = Object.entries(sidebarKeys).filter(([name]) => name.endsWith("_KEY"));

    expect(constants.map(([name]) => name)).toContain("GROUP_KEY");

    for (const [name, key] of constants) expect(`${name} ${keyOwner("sidebar", String(key)) === undefined ? "free" : "owned"}`).toBe(`${name} owned`);

    for (const key of ["j", "k", "h", "l", "q"]) expect(keyOwner("sidebar", key)).toBeDefined();
    expect(keyOwner("sidebar", "b")).toBe("group by decorator / lanes");
  });

  test("a key of a pane's other view is taken too, so a binding never shadows it there", () => {
    // `v` switches Tickets to its frozen view, and `z` thaws there
    expect(keyOwner("tickets", "v")).toBe("view");
    expect(keyOwner("tickets", "z")).toBe("freeze");
  });
});

describe("bindingConflicts and paneBindings", () => {
  test("each clash is named with what owns the key; the pane keeps only the free keys, in config order", () => {
    expect(bindingConflicts(BINDINGS)).toEqual(["bindings.sidebar.p: 'p' is taken by the Stats tab in the sidebar", "bindings.prs.m: 'm' is taken by merge in the Pull Requests pane"]);
    expect(paneBindings(BINDINGS, "sidebar").map((b) => b.key)).toEqual(["N"]);
    expect(paneBindings(BINDINGS, "prs").map((b) => b.key)).toEqual(["C"]);
    expect(paneBindings(undefined, "tickets")).toEqual([]);
    expect(bindingConflicts(undefined)).toEqual([]);
  });

  test("a binding is found by its key, and lists as a legend and help entries", () => {
    const sidebar = paneBindings(BINDINGS, "sidebar");
    expect(bindingFor(sidebar, "N")?.label).toBe("note");
    expect(bindingFor(sidebar, "p")).toBeUndefined();
    expect(bindingLegend(paneBindings(BINDINGS, "prs"))).toBe("C copy link");
    expect(bindingLegend([])).toBe("");
    expect(bindingEntries(sidebar)).toEqual([{ key: "N", word: "note" }]);
  });

  test("overbridge keys lists every binding and marks a clash as ignored", () => {
    expect(bindingLines(BINDINGS)).toEqual([
      "bindings (root config.yml):",
      '  sidebar  N  note             run: my-notes set "$OVERBRIDGE_INPUT" (asks: Note)',
      "  sidebar  p  shadowed         ignored: 'p' is taken by the Stats tab",
      "  tickets  T  ticket sync      send: /ticket-sync → @root",
      "  prs      m  mine             ignored: 'm' is taken by merge",
      '  prs      C  copy link        run: printf %s "$OVERBRIDGE_PR_URL"',
    ]);
    expect(bindingLines(undefined)).toEqual([]);
    expect(bindingLines({})).toEqual([]);
  });

  test("a clash already in the file is not new; one an edit adds is", () => {
    const before: Bindings = { sidebar: { b: { label: "old", run: "x" } } };
    const after: Bindings = { sidebar: { b: { label: "old", run: "x" } }, prs: { m: { label: "mine", run: "x" } } };

    expect(newConflicts(before, before)).toEqual([]);
    expect(newConflicts(before, after)).toEqual(["bindings.prs.m: 'm' is taken by merge in the Pull Requests pane"]);
    expect(newConflicts(undefined, before)).toEqual(["bindings.sidebar.b: 'b' is taken by group by decorator / lanes in the sidebar"]);
  });

  test("a load error is one line that names the file, never its absolute path", () => {
    expect(bindingFault("/home/u/ob/config.yml:\n  bindings.sidebar.N: unknown key 'lable'\n  watch: bad", "/home/u/ob/config.yml")).toBe("bindings not loaded: config.yml:; bindings.sidebar.N: unknown key 'lable'; watch: bad");
  });
});

describe("what each pane's binding acts on", () => {
  test("the sidebar's own tab and its ticket; a ticket with its link and repo; a PR with its number, link and owner/name", () => {
    expect(bindingEnv(sidebarTarget("ENG-7", "ENG-7"))).toEqual({ OVERBRIDGE_NAME: "ENG-7", OVERBRIDGE_ITEM: "ENG-7" });
    expect(bindingEnv(sidebarTarget("scratch"))).toEqual({ OVERBRIDGE_NAME: "scratch" });
    expect(bindingEnv(ticketTarget({ id: "ENG-7", url: "https://j/ENG-7", repo: "web" }))).toEqual({ OVERBRIDGE_ITEM: "ENG-7", OVERBRIDGE_ITEM_URL: "https://j/ENG-7", OVERBRIDGE_REPO: "web" });
    expect(bindingEnv(ticketTarget({ id: "ENG-7", url: "u", repo: "web" }, "ENG-7")).OVERBRIDGE_NAME).toBe("ENG-7");
    expect(bindingEnv(prTarget({ number: 42, url: "https://g/o/r/pull/42", repo: "o/r" }))).toEqual({ OVERBRIDGE_PR: "42", OVERBRIDGE_PR_URL: "https://g/o/r/pull/42", OVERBRIDGE_REPO: "o/r" });
    expect(bindingEnv(prTarget({ number: 42, url: "u", repo: "o/r" }, "review-r-42")).OVERBRIDGE_NAME).toBe("review-r-42");
  });
});

describe("what a binding is told and does", () => {
  test("the env holds the row's facts and the prompt's text, and leaves out what is unknown", () => {
    expect(bindingEnv({ name: "ENG-1", item: "ENG-1", pr: 42, prUrl: "https://x/42" }, "after NNI")).toEqual({
      OVERBRIDGE_NAME: "ENG-1",
      OVERBRIDGE_ITEM: "ENG-1",
      OVERBRIDGE_PR: "42",
      OVERBRIDGE_PR_URL: "https://x/42",
      OVERBRIDGE_INPUT: "after NNI",
    });
    expect(bindingEnv({ repo: "app", item: "" })).toEqual({ OVERBRIDGE_REPO: "app" });
  });

  test("send types its text with the prompt's after a space, on one line, to `to` or else the row's workspace", () => {
    expect(sendTextOf({ label: "l", send: "/pickup" }, "#12\nnow")).toBe("/pickup #12 now");
    expect(sendTextOf({ label: "l", send: "/ticket-sync" })).toBe("/ticket-sync");
    expect(sendTargetOf({ label: "l", send: "x", to: "@root" }, { name: "ENG-1" })).toBe("@root");
    expect(sendTargetOf({ label: "l", send: "x" }, { name: "ENG-1" })).toBe("ENG-1");
    expect(sendTargetOf({ label: "l", send: "x" }, {})).toBeUndefined();
  });

  test("the footer after a run: done, stopped at the limit, or the first line of its error", () => {
    expect(runOutcome("note", { code: 0, stderr: "" })).toEqual({ ok: true, message: "note: done" });
    expect(runOutcome("note", { code: TIMED_OUT_CODE, stderr: "" }, 30_000)).toEqual({ ok: false, message: "note: stopped after 30 s" });
    expect(runOutcome("note", { code: 2, stderr: "\n  no such workspace\nmore\n" })).toEqual({ ok: false, message: "note: no such workspace" });
    expect(runOutcome("note", { code: 3, stderr: "" })).toEqual({ ok: false, message: "note: exit code 3" });
  });

  test.each<[string, string, boolean]>([
    ["feat/12-title", "12", true],
    ["12", "12", true],
    ["12-title", "12", true],
    ["task#12-x", "12", true],
    ["feat/123-title", "12", false],
    ["feat/112-title", "12", false],
    ["feat/v12-title", "12", false],
    ["feat/ENG-12-title", "ENG-12", true],
    ["feat/eng-12-title", "ENG-12", true],
    ["ENG-12", "ENG-12", true],
    ["feat/ENG-123-title", "ENG-12", false],
    ["feat/XENG-12", "ENG-12", false],
    ["feat/ENG-12x", "ENG-12", true],
  ])("branch %p names %p: %p", (branch, id, names) => {
    // a GitHub number at the start or after / or #, then - or the end; any other id as a whole word, its digits not run on
    expect(branchNamesItem(branch, id)).toBe(names);
  });

  test("the workspace holding a ticket: a key in any repo, a GitHub number only in its own repo", () => {
    const claims = [
      { ws: "a", repo: "web", branch: "feat/ENG-7-x" },
      { ws: "b", repo: "api", branch: "12-y" },
    ];

    expect(workspaceForItem(claims, "ENG-7", ["ENG"])).toBe("a");
    expect(workspaceForItem(claims, "12", ["api"])).toBe("b");
    expect(workspaceForItem(claims, "12", ["web"])).toBeUndefined();
  });
});

describe("runBinding", () => {
  const fake = (over: Partial<BindingRunDeps> = {}) => {
    const spawned: Array<{ cmd: string[]; env: Record<string, string>; ms: number }> = [];
    const typed: Array<[string, string]> = [];
    const calls = { spawned, typed };

    const deps: BindingRunDeps = {
      spawn: async (cmd, env, ms) => {
        calls.spawned.push({ cmd, env, ms });

        return { code: 0, stderr: "" };
      },
      type: (target, text) => {
        calls.typed.push([target, text]);
      },
      iceboxed: () => false,
      agentState: () => "idle",
      baseEnv: () => ({ OVERBRIDGE_ROOT: "/ob", OVERBRIDGE_SELF: "overbridge" }),
      ...over,
    };

    return { calls, deps };
  };

  test("run is a bounded sh -c child told the root, the row and the input", async () => {
    const { calls, deps } = fake();
    const outcome = await runBinding({ key: "N", label: "note", run: "my-notes" }, { name: "ENG-1" }, "hi", deps);
    expect(outcome).toEqual({ ok: true, message: "note: done" });
    expect(calls.spawned).toEqual([{ cmd: ["sh", "-c", "my-notes"], env: { OVERBRIDGE_ROOT: "/ob", OVERBRIDGE_SELF: "overbridge", OVERBRIDGE_NAME: "ENG-1", OVERBRIDGE_INPUT: "hi" }, ms: 30_000 }]);
  });

  test("a prompt's answer is trimmed once, and an empty one does nothing, for run and send alike", async () => {
    const { calls, deps } = fake();
    expect(await runBinding({ key: "N", label: "note", prompt: "Note", run: "my-notes" }, { name: "ENG-1" }, "  hi  ", deps)).toEqual({ ok: true, message: "note: done" });
    expect(calls.spawned[0]?.env.OVERBRIDGE_INPUT).toBe("hi");
    expect(await runBinding({ key: "N", label: "note", prompt: "Note", run: "my-notes" }, { name: "ENG-1" }, "   ", deps)).toEqual({ ok: false, message: "note: nothing typed, so nothing done" });
    expect(await runBinding({ key: "S", label: "say", prompt: "Say", send: "/say" }, { name: "ENG-1" }, "", deps)).toEqual({ ok: false, message: "say: nothing typed, so nothing done" });
    expect(calls.spawned).toHaveLength(1);
    expect(calls.typed).toEqual([]);
  });

  test("a run that cannot start says why", async () => {
    const { deps } = fake({ spawn: () => Promise.reject(new Error("no sh")) });
    expect(await runBinding({ key: "N", label: "note", run: "x" }, {}, undefined, deps)).toEqual({ ok: false, message: "note: no sh" });
  });

  test("send types into its target", async () => {
    const { calls, deps } = fake();
    expect(await runBinding({ key: "T", label: "sync", send: "/ticket-sync", to: "@root" }, { item: "ENG-1" }, undefined, deps)).toEqual({ ok: true, message: "sync: sent to @root" });
    expect(calls.typed).toEqual([["@root", "/ticket-sync"]]);
  });

  test("send refuses a leading !, a row no workspace holds, an iceboxed target, and reports a failed type", async () => {
    const { calls, deps } = fake({ iceboxed: (t) => t === "ENG-2" });
    expect((await runBinding({ key: "S", label: "s", send: "x" }, {}, undefined, deps)).message).toBe("s: no workspace holds this row; set `to` on the binding");
    expect((await runBinding({ key: "S", label: "s", send: "x" }, { name: "ENG-2" }, undefined, deps)).message).toBe("s: ENG-2 is iceboxed, so no agent is running; thaw it first");
    expect((await runBinding({ key: "S", label: "s", send: " " }, { name: "ENG-1" }, "!rm -rf", deps)).message).toBe("s: refused, text starting with '!' would run a shell command outside the guard");
    expect(calls.typed).toEqual([]);

    const asking = fake({ agentState: (t) => (t === "@root" ? "waiting" : "idle") });
    expect(await runBinding({ key: "T", label: "sync", send: "/ticket-sync", to: "@root" }, {}, undefined, asking.deps)).toEqual({ ok: false, message: "sync: @root is asking you something; answer it there first" });
    expect(asking.calls.typed).toEqual([]);

    const broken = fake({
      type: () => {
        throw new Error("ENG-1 has no running agent pane in this tmux session");
      },
    });

    expect(await runBinding({ key: "S", label: "s", send: "x" }, { name: "ENG-1" }, undefined, broken.deps)).toEqual({ ok: false, message: "s: ENG-1 has no running agent pane in this tmux session" });
  });
});

describe("bindingSource", () => {
  test("reads at creation, again only when the mtime moved, and keeps a load error as one line while the file has a block", () => {
    let stamp: number | undefined = 1;
    let loads = 0;
    let block = true;
    let next: Bindings | Error = BINDINGS;

    const source = bindingSource("/ob/config.yml", {
      load: () => {
        loads++;

        if (next instanceof Error) throw next;

        return next;
      },
      mtime: () => stamp,
      hasBlock: () => block,
    });

    expect(loads).toBe(1);
    expect(source.bindings()).toBe(BINDINGS);
    expect(source.reload()).toBeUndefined();
    expect(loads).toBe(1);

    stamp = 2;
    next = new Error("/ob/config.yml:\n  bindings: expected a mapping");
    expect(source.reload()).toBe("bindings not loaded: config.yml:; bindings: expected a mapping");
    expect(source.fault()).toBe("bindings not loaded: config.yml:; bindings: expected a mapping");
    expect(source.bindings()).toBeUndefined();
    expect(loads).toBe(2);

    // a broken config with no bindings block is not the bindings' business: the panes stay quiet about it
    stamp = 3;
    block = false;
    expect(source.reload()).toBeUndefined();
    expect(source.bindings()).toBeUndefined();

    stamp = undefined;
    expect(source.reload()).toBeUndefined();
    expect(source.bindings()).toBeUndefined();
    expect(loads).toBe(3);
  });

  test("a block is a top-level bindings key", () => {
    expect(hasBindingsBlock("version: 1\nbindings:\n  prs: {}\n")).toBe(true);
    expect(hasBindingsBlock("version: 1\ndefaults:\n  bindings: x\n")).toBe(false);
  });
});

describe("spawnBounded", () => {
  let dir = "";
  const savedRoot = process.env.OVERBRIDGE_ROOT;

  beforeAll(() => {
    dir = mkdtempSync(join(tmpdir(), "overbridge-bindings-"));
    process.env.OVERBRIDGE_ROOT = dir;
  });

  afterAll(() => {
    if (savedRoot === undefined) delete process.env.OVERBRIDGE_ROOT;
    else process.env.OVERBRIDGE_ROOT = savedRoot;
    rmSync(dir, { recursive: true, force: true });
  });

  test("a process the command leaves in the background never holds the run past its own exit", async () => {
    const started = Date.now();
    const result = await spawnBounded(["sh", "-c", "sleep 5 &"], {}, 1000);

    expect(result.code).toBe(0);
    expect(Date.now() - started).toBeLessThan(1000);
  });

  test("the limit stops a command still running, and stderr is kept", async () => {
    expect((await spawnBounded(["sh", "-c", "sleep 5"], {}, 300)).code).toBe(TIMED_OUT_CODE);
    expect(await spawnBounded(["sh", "-c", "echo nope >&2; exit 3"], {}, 5000)).toEqual({ code: 3, stderr: "nope\n" });
  });
});

describe("help and prompts", () => {
  test("the help panel lists a pane's bindings after its keys, the sidebar's in a group of their own, never a clash", () => {
    const groups = helpGroups("@work", BINDINGS);
    const tickets = groups.find((g) => g.title === "Tickets");
    expect(tickets?.entries.at(-1)).toEqual({ key: "T", word: "ticket sync" });
    expect(groups.find((g) => g.title === "Bindings")?.entries).toEqual([{ key: "N", word: "note" }]);
    expect(groups.find((g) => g.title === "Pull Requests")?.entries.some((e) => e.word === "mine")).toBe(false);
    expect(helpGroups("@work").some((g) => g.title === "Bindings")).toBe(false);
  });

  test("the Pull Requests pane's help lists its free bindings after its keys", () => {
    const prs = helpGroups("@prs", BINDINGS).find((g) => g.title === "Pull Requests");
    expect(prs?.entries.at(-1)).toEqual({ key: "C", word: "copy link" });
  });

  test("a bindings block that would not load says so at the head of the bindings group", () => {
    const bound = helpGroups("@work", BINDINGS, { fault: "bindings not loaded: config.yml:; bad" }).find((g) => g.title === "Bindings");
    expect(bound?.entries).toEqual([{ key: "!", word: "bindings not loaded: config.yml:; bad" }, { key: "N", word: "note" }]);
    expect(helpGroups("@work", undefined, { fault: "bindings not loaded: x" }).find((g) => g.title === "Bindings")?.entries).toEqual([{ key: "!", word: "bindings not loaded: x" }]);
  });

  test("a prompt draws as its question, the text and a cursor", () => {
    expect(promptLine("Note: ", { text: "after NNI", binding: "N", label: "Note" })).toBe("Note: after NNI█");
  });
});
