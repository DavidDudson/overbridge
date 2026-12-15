import { describe, expect, test } from "bun:test";
import { AgentKind } from "../src/agent-kind";
import { check, type HookInput } from "../src/guard";
import { localReviewRisk } from "../src/commands";
import { expiryDue, localReviewRows, MAX_RISKS, parseLines, parseRisk, SUMMARY_MAX_CHARS, summaryProblem } from "../src/local-review";
import { type Chunk, ChunkKind, SHIP_PROMPT } from "../src/local-review-chunks";
import { createLocalReviewController, type ReviewDeps } from "../src/local-review-pane";
import { localReviewTick, type LocalReviewDeps } from "../src/local-review-tick";
import { renderLocalReview } from "../src/local-review-view";
import { localReviewBadgeOf } from "../src/my-badges";
import { asksToShip, SHIP_ASK_REASON } from "../src/ship-ask";
import { getWorkspace, IceboxReason, readState, ReviewStatus, type State, withState, type WorkspaceState, workspaceFault } from "../src/state";

const strip = (s: string) => s.replace(/\x1b\[[0-9;]*m/g, "");
const NOW = Date.parse("2026-12-11T12:00:00Z");
const MINUTE = 60_000;
const IDLE = 30;

const mark = { summary: "adds the local review lane", at: "2026-12-11T11:00:00Z", heads: { app: "a".repeat(40) } };

const workspace = (over: Partial<WorkspaceState> = {}): WorkspaceState => ({ created: "2026-12-01T00:00:00Z", repos: { app: { branch: "feat/1-x" } }, localReview: mark, ...over });

const stateOf = (workspaces: Record<string, WorkspaceState>): State => ({ version: 1, workspaces });

const resting = { state: "done" as const, atMs: NOW - IDLE * MINUTE };

describe("summaryProblem", () => {
  test("a one-line summary passes", () => {
    expect(summaryProblem("  adds the lane  ")).toBeUndefined();
  });

  test.each([
    [undefined, "--summary"],
    ["   ", "--summary"],
    ["one\ntwo", "one line"],
    ["ok\x1b]0;title\x07", "control characters"],
    ["x".repeat(SUMMARY_MAX_CHARS + 1), `keep it to ${SUMMARY_MAX_CHARS}`],
  ])("refuses %p", (summary, message) => {
    expect(summaryProblem(summary)).toContain(message);
  });
});

describe("expiryDue", () => {
  test("a live mark whose agent rested past the idle time expires", () => {
    expect(expiryDue({ w: workspace(), live: true, agent: resting, focused: false }, NOW, IDLE)).toBe(true);
  });

  test("one minute short of the idle time does not", () => {
    expect(expiryDue({ w: workspace(), live: true, agent: { ...resting, atMs: NOW - (IDLE - 1) * MINUTE }, focused: false }, NOW, IDLE)).toBe(false);
  });

  test.each([
    ["a stale mark", { live: false }],
    ["a focused tab", { focused: true }],
    ["a busy agent", { agent: { state: "busy" as const, atMs: NOW - IDLE * MINUTE } }],
    ["a waiting agent", { agent: { state: "waiting" as const, atMs: NOW - IDLE * MINUTE } }],
    ["an admin workspace", { w: workspace({ admin: { since: "2026-12-01T00:00:00Z" } }) }],
    ["an iceboxed workspace", { w: workspace({ iceboxed: { since: "2026-12-01T00:00:00Z" } }) }],
    ["a review environment", { w: workspace({ review: { slug: "o/r", pr: 1, status: ReviewStatus.Ready, since: "2026-12-01T00:00:00Z" } }) }],
    ["a workspace being removed", { w: workspace({ removing: { since: new Date(NOW).toISOString() } }) }],
  ])("%s stays", (_, over) => {
    expect(expiryDue({ w: workspace(), live: true, agent: resting, focused: false, ...over }, NOW, IDLE)).toBe(false);
  });
});

describe("state", () => {
  test("a local review mark is a valid record, a bad one is a fault", () => {
    expect(workspaceFault(workspace())).toBeUndefined();
    expect(workspaceFault(JSON.parse(JSON.stringify({ ...workspace(), localReview: { summary: 3 } })))).toContain("localReview");
  });

  test("risk marks are part of the record, and a bad one is a fault", () => {
    expect(workspaceFault(workspace({ localReview: { ...mark, risks: [{ repo: "app", file: "a.ts", lines: [3, 9], why: "core" }] } }))).toBeUndefined();
    expect(workspaceFault(JSON.parse(JSON.stringify(workspace({ localReview: { ...mark, risks: [{ repo: "app", file: "a.ts", lines: [9, 3], why: "core" }] } }))))).toContain("risks");
    expect(workspaceFault(JSON.parse(JSON.stringify({ ...workspace(), localReview: { ...mark, risks: [{ file: "a.ts" }] } })))).toContain("risks");
  });
});

describe("localReviewRows", () => {
  test("lists only workspaces iceboxed for local review when none is live, newest first", () => {
    const state = stateOf({
      older: workspace({ iceboxed: { since: "2026-12-10T00:00:00Z", reason: IceboxReason.LocalReview } }),
      newer: workspace({ iceboxed: { since: "2026-12-11T00:00:00Z", reason: IceboxReason.LocalReview }, localReview: { ...mark, summary: "newer work" } }),
      frozen: workspace({ iceboxed: { since: "2026-12-11T00:00:00Z", reason: IceboxReason.Frozen } }),
      live: workspace(),
    });

    expect(localReviewRows(state, () => {}, () => false)).toEqual([
      { ws: "newer", summary: "newer work", since: "2026-12-11T00:00:00Z", claims: ["app:feat/1-x"], iceboxed: true, risks: [] },
      { ws: "older", summary: mark.summary, since: "2026-12-10T00:00:00Z", claims: ["app:feat/1-x"], iceboxed: true, risks: [] },
    ]);
  });

  test("a live mark is listed too, open, with its risk marks; a frozen workspace never is", () => {
    const risks = [{ repo: "app", file: "a.ts", why: "core" }];

    const state = stateOf({
      live: workspace({ localReview: { ...mark, risks } }),
      frozen: workspace({ iceboxed: { since: "2026-12-11T00:00:00Z", reason: IceboxReason.Frozen } }),
    });

    expect(localReviewRows(state, () => {}, () => true)).toEqual([{ ws: "live", summary: mark.summary, since: mark.at, claims: ["app:feat/1-x"], iceboxed: false, risks }]);
  });
});

function tickDeps(state: State, over: Partial<LocalReviewDeps> = {}) {
  const frozen: string[] = [];
  const logged: string[] = [];
  const reported: string[] = [];

  const deps: LocalReviewDeps = {
    state: () => state,
    live: () => true,
    agent: () => resting,
    focused: () => undefined,
    idleMinutes: () => IDLE,
    freeze: async (ws) => void frozen.push(ws),
    now: () => NOW,
    log: (line) => void logged.push(line),
    report: (ws) => void reported.push(ws),
    ...over,
  };

  return { deps, frozen, logged, reported };
}

describe("localReviewTick", () => {
  test("ices each expired workspace and leaves the rest", async () => {
    const state = stateOf({ due: workspace(), unmarked: workspace({ localReview: undefined }), shown: workspace() });
    const { deps, frozen } = tickDeps(state, { focused: () => "shown" });

    expect(await localReviewTick(deps)).toEqual(["due"]);
    expect(frozen).toEqual(["due"]);
  });

  test("a workspace that cannot be iceboxed is logged and the tick goes on", async () => {
    const state = stateOf({ dirty: workspace(), clean: workspace() });

    const { deps, logged, reported } = tickDeps(state, {
      freeze: async (ws) => {
        if (ws === "dirty") {
          throw new Error("dirty has uncommitted changes in app; commit first");
        }
      },
    });

    expect(await localReviewTick(deps)).toEqual(["clean"]);
    expect(logged.join("\n")).toContain("dirty could not be iceboxed for local review: dirty has uncommitted changes");
    expect(reported).toEqual(["dirty"]);
  });
});

const noReview: ReviewDeps = { live: () => false, load: () => [], type: () => "" };

describe("the Local review pane", () => {
  const rows = [{ ws: "w1", summary: "adds the lane", since: "2026-12-11T11:00:00Z", claims: ["app:feat/1-x"], iceboxed: true, risks: [] }];

  test("draws each row with its summary and the count in the bottom border", () => {
    const two = [...rows, { ws: "w2", summary: "second", since: "2026-12-11T10:00:00Z", claims: [], iceboxed: false, risks: [] }];
    const lines = renderLocalReview(two, { selected: 0, offset: 0, height: 8, width: 70, message: "", now: NOW }).map(strip);
    expect(lines.join("\n")).toContain("Local review");
    expect(lines.join("\n")).toContain("adds the lane");
    expect(lines.at(-1)).toMatch(/[^0-9]2 awaiting/);
  });

  test("a summary with control characters is drawn without them", () => {
    const text = renderLocalReview([{ ...rows[0]!, summary: "ok\x1b]0;x\x07" }], { selected: 0, offset: 0, height: 8, width: 70, message: "", now: NOW }).join("\n");
    expect(text).not.toContain("\x1b]0");
  });

  test("an empty list says how a workspace gets there", () => {
    expect(strip(renderLocalReview([], { selected: 0, offset: 0, height: 8, width: 90, message: "", now: NOW }).join("\n"))).toContain("nothing awaits local review");
  });

  test("z thaws the selected workspace and d drops it, each in a child", async () => {
    withState((s) => {
      s.workspaces.parked = workspace({ iceboxed: { since: "2026-12-11T11:00:00Z", reason: IceboxReason.LocalReview } });
    });

    try {
      const ran: string[][] = [];
      const controller = createLocalReviewController(async (args) => (ran.push([...args]), ""), () => NOW, noReview);
      controller.reload();
      controller.key("z", () => {});
      await Bun.sleep(0);
      controller.key("d", () => {});
      await Bun.sleep(0);

      expect(ran).toEqual([
        ["thaw", "parked"],
        ["local-review", "clear", "--ws", "parked"],
      ]);
    } finally {
      withState((s) => {
        delete s.workspaces.parked;
      });
    }
  });

  test("a second key while a child runs is ignored", async () => {
    withState((s) => {
      s.workspaces.parked = workspace({ iceboxed: { since: "2026-12-11T11:00:00Z", reason: IceboxReason.LocalReview } });
    });

    try {
      const ran: string[][] = [];
      const finish: (() => void)[] = [];
      const controller = createLocalReviewController((args) => new Promise((resolve) => void (ran.push([...args]), finish.push(() => resolve("")))), () => NOW, noReview);
      controller.reload();
      controller.key("z", () => {});
      controller.key("z", () => {});
      expect(ran).toHaveLength(1);
      expect(strip(controller.lines(8, 70).join("\n"))).toContain("thawing parked");
      finish.forEach((f) => f());
      await Bun.sleep(0);
      expect(strip(controller.lines(8, 70).join("\n"))).not.toContain("thawing parked");
    } finally {
      withState((s) => {
        delete s.workspaces.parked;
      });
    }
  });
});

describe("reviewing a workspace chunk by chunk", () => {
  const hunk = (file: string): Chunk => ({ repo: "app", file, kind: ChunkKind.Hunk, header: "@@ -1,1 +1,2 @@", lines: [" a", "+b"], newStart: 1, newEnd: 2 });

  const setup = (iceboxed: boolean) => {
    // the suite shares one state file: drop workspaces another test file left, so only `parked` can be listed
    withState((s) => {
      s.workspaces = { parked: workspace(iceboxed ? { iceboxed: { since: "2026-12-11T11:00:00Z", reason: IceboxReason.LocalReview } } : {}) };
    });
    const ran: string[][] = [];
    const typed: string[] = [];
    const loaded: string[] = [];
    const deps: ReviewDeps = { live: () => !iceboxed, load: (ws) => (loaded.push(ws), [hunk("a.ts"), hunk("b.ts")]), type: (ws, text) => (typed.push(`${ws}: ${text}`), "") };
    const controller = createLocalReviewController(async (args) => (ran.push([...args]), ""), () => NOW, deps);
    controller.reload();

    return { controller, ran, typed, loaded };
  };

  const teardown = () =>
    withState((s) => {
      delete s.workspaces.parked;
    });

  const press = async (controller: ReturnType<typeof createLocalReviewController>, keys: readonly string[]) => {
    for (const k of keys) {
      controller.key(k, () => {});
      await Bun.sleep(0);
    }
  };

  test("enter opens the review on the selected workspace's branch diff, and q goes back to the list", async () => {
    const { controller, loaded } = setup(true);

    try {
      await press(controller, ["enter"]);
      expect(loaded).toEqual(["parked"]);
      expect(controller.reviewing()).toBe(true);
      expect(strip(controller.lines(10, 90).join("\n"))).toContain("chunk 1 of 2");
      await press(controller, ["q"]);
      expect(controller.reviewing()).toBe(false);
    } finally {
      teardown();
    }
  });

  test("the wheel scrolls the review", () => {
    const { controller } = setup(true);

    try {
      controller.key("enter", () => {});
      controller.input({ kind: "wheel", lines: 3 }, () => {});
      expect(strip(controller.lines(10, 90).join("\n"))).toContain("chunk 2 of 2");
    } finally {
      teardown();
    }
  });

  test("notes sent from an iceboxed workspace thaw it with the change request as its prompt", async () => {
    const { controller, ran } = setup(true);

    try {
      await press(controller, ["enter", "]", "c", ..."use a map", "enter", "s"]);
      expect(ran).toHaveLength(1);
      expect(ran[0]!.slice(0, 3)).toEqual(["thaw", "parked", "--prompt"]);
      expect(ran[0]![3]).toContain("app/b.ts @@ -1,1 +1,2 @@ [+b]: use a map");
      expect(strip(controller.lines(10, 90).join("\n"))).toContain("sent 1 note to parked");
      expect(strip(controller.lines(10, 90).join("\n"))).toContain("0 notes");
    } finally {
      teardown();
    }
  });

  test("notes on a live workspace are typed into its agent", async () => {
    const { controller, ran, typed } = setup(false);

    try {
      await press(controller, ["enter", "c", ..."why", "enter", "s"]);
      expect(ran).toEqual([]);
      expect(typed).toHaveLength(1);
      expect(typed[0]).toContain("parked: The user's local review asks for changes. (1) app/a.ts");
    } finally {
      teardown();
    }
  });

  test("a note that could not be delivered stays, with the error shown", async () => {
    withState((s) => {
      s.workspaces.parked = workspace();
    });
    const controller = createLocalReviewController(async () => "", () => NOW, { live: () => true, load: () => [hunk("a.ts")], type: () => "error: no agent pane" });

    try {
      controller.reload();
      await press(controller, ["enter", "c", "x", "enter", "s"]);
      const text = strip(controller.lines(10, 90).join("\n"));
      expect(text).toContain("error: no agent pane");
      expect(text).toContain("1 note");
    } finally {
      teardown();
    }
  });

  test("approving runs the ship step: thaw with /ship-pr when iceboxed, typed when live", async () => {
    const iced = setup(true);

    try {
      await press(iced.controller, ["enter", "y"]);
      expect(iced.ran).toEqual([["thaw", "parked", "--prompt", SHIP_PROMPT]]);
      expect(iced.controller.reviewing()).toBe(false);
      expect(strip(iced.controller.lines(10, 90).join("\n"))).toContain(`approved: parked runs ${SHIP_PROMPT}`);
    } finally {
      teardown();
    }

    const live = setup(false);

    try {
      await press(live.controller, ["enter", "y"]);
      expect(live.typed).toEqual([`parked: ${SHIP_PROMPT}`]);
    } finally {
      teardown();
    }
  });

  test("an approved review leaves the list at once, though its mark is still set", async () => {
    const { controller } = setup(false);

    try {
      await press(controller, ["enter", "y"]);
      expect(strip(controller.lines(10, 90).join("\n"))).not.toContain("adds the local review lane");
      controller.reload();
      expect(strip(controller.lines(10, 90).join("\n"))).toContain("nothing awaits local review");

      withState((s) => {
        s.workspaces.parked!.localReview = { ...mark, at: "2026-12-11T11:30:00Z" };
      });
      controller.reload();
      expect(strip(controller.lines(10, 90).join("\n"))).toContain("adds the local review lane");
    } finally {
      teardown();
    }
  });

  test("approving with an unsent note ships nothing", async () => {
    const { controller, ran } = setup(true);

    try {
      await press(controller, ["enter", "c", "x", "enter", "y"]);
      expect(ran).toEqual([]);
      expect(strip(controller.lines(10, 90).join("\n"))).toContain("1 unsent note");
    } finally {
      teardown();
    }
  });

  test("notes survive leaving the review and coming back", async () => {
    const { controller } = setup(true);

    try {
      await press(controller, ["enter", "c", "x", "enter", "q", "enter"]);
      expect(strip(controller.lines(10, 90).join("\n"))).toContain("✎ note: x");
    } finally {
      teardown();
    }
  });

  test("a second y while one is being delivered is ignored", async () => {
    withState((s) => {
      s.workspaces.parked = workspace({ iceboxed: { since: "2026-12-11T11:00:00Z", reason: IceboxReason.LocalReview } });
    });
    const ran: string[][] = [];
    const finish: (() => void)[] = [];
    const controller = createLocalReviewController((args) => new Promise((resolve) => void (ran.push([...args]), finish.push(() => resolve("")))), () => NOW, { live: () => false, load: () => [hunk("a.ts")], type: () => "" });

    try {
      controller.reload();
      controller.key("enter", () => {});
      controller.key("y", () => {});
      controller.key("y", () => {});
      expect(ran).toHaveLength(1);
      expect(strip(controller.lines(10, 90).join("\n"))).toContain("sending to parked");
      finish.forEach((f) => f());
      await Bun.sleep(0);
    } finally {
      teardown();
    }
  });

  test("once notes have thawed an iceboxed workspace, the next notes are typed into its agent", async () => {
    const { controller, ran, typed } = setup(true);

    try {
      await press(controller, ["enter", "c", "x", "enter", "s", "]", "c", "y", "enter", "s"]);
      expect(ran).toHaveLength(1);
      expect(typed).toHaveLength(1);
      expect(typed[0]).toContain("app/b.ts");
    } finally {
      teardown();
    }
  });

  test("a diff that fails to load shows why and cannot be approved", async () => {
    withState((s) => {
      s.workspaces.parked = workspace({ iceboxed: { since: "2026-12-11T11:00:00Z", reason: IceboxReason.LocalReview } });
    });
    const ran: string[][] = [];
    const controller = createLocalReviewController(async (args) => (ran.push([...args]), ""), () => NOW, { live: () => false, load: () => { throw new Error("git broke"); }, type: () => "" });

    try {
      controller.reload();
      await press(controller, ["enter", "y"]);
      expect(ran).toEqual([]);
      const text = strip(controller.lines(10, 200).join("\n"));
      expect(text).toContain("could not load the branch diff of parked");
      expect(text).toContain("did not load");
    } finally {
      teardown();
    }
  });

  test("a failed approve keeps the review open and says why", async () => {
    withState((s) => {
      s.workspaces.parked = workspace();
    });
    const controller = createLocalReviewController(async () => "", () => NOW, { live: () => true, load: () => [hunk("a.ts")], type: () => "error: no agent pane" });

    try {
      controller.reload();
      await press(controller, ["enter", "y"]);
      expect(controller.reviewing()).toBe(true);
      const text = strip(controller.lines(10, 90).join("\n"));
      expect(text).toContain("error: no agent pane");
      expect(text).not.toContain("approved");
    } finally {
      teardown();
    }
  });

  test("approve is refused when the branch moved since the review opened", async () => {
    const { controller, ran } = setup(true);

    try {
      await press(controller, ["enter"]);
      withState((s) => {
        s.workspaces.parked!.localReview = { ...mark, heads: { app: "b".repeat(40) } };
      });
      await press(controller, ["y"]);
      expect(ran).toEqual([]);
      expect(strip(controller.lines(10, 90).join("\n"))).toContain("changed since this review opened");
    } finally {
      teardown();
    }
  });

  test("z on a live workspace says it is not iceboxed and runs nothing", async () => {
    const { controller, ran } = setup(false);

    try {
      await press(controller, ["z"]);
      expect(ran).toEqual([]);
      expect(strip(controller.lines(10, 90).join("\n"))).toContain("parked is not iceboxed");
    } finally {
      teardown();
    }
  });
});

describe("risk marks", () => {
  test("parseLines takes a line or a range", () => {
    expect(parseLines("12")).toEqual([12, 12]);
    expect(parseLines(" 3-9 ")).toEqual([3, 9]);
    expect(parseLines("9-3")).toBeUndefined();
    expect(parseLines("0")).toBeUndefined();
    expect(parseLines("a-b")).toBeUndefined();
  });

  test("parseRisk needs a file, a one-line why and a claimed repo", () => {
    expect(parseRisk({ file: "a.ts", why: "core" }, ["app"], 0)).toEqual({ ok: true, risk: { repo: "app", file: "a.ts", why: "core" } });
    expect(parseRisk({ file: "a.ts", why: "core", lines: "4-8", repo: "lib" }, ["app", "lib"], 0)).toEqual({ ok: true, risk: { repo: "lib", file: "a.ts", lines: [4, 8], why: "core" } });
    expect(parseRisk({ why: "core" }, ["app"], 0)).toMatchObject({ ok: false, error: expect.stringContaining("--file") });
    expect(parseRisk({ file: "a.ts" }, ["app"], 0)).toMatchObject({ ok: false, error: expect.stringContaining("--why") });
    expect(parseRisk({ file: "a.ts", why: "a\nb" }, ["app"], 0)).toMatchObject({ ok: false, error: expect.stringContaining("one line") });
    expect(parseRisk({ file: "a.ts", why: "core" }, ["app", "lib"], 0)).toMatchObject({ ok: false, error: expect.stringContaining("--repo, one of app, lib") });
    expect(parseRisk({ file: "a.ts", why: "core", lines: "x" }, ["app"], 0)).toMatchObject({ ok: false, error: expect.stringContaining("--lines") });
    expect(parseRisk({ file: "a.ts", why: "core", repo: "lib" }, ["app"], 0)).toMatchObject({ ok: false, error: expect.stringContaining("got lib") });
    expect(parseRisk({ file: "a.ts", why: "core" }, ["app"], MAX_RISKS)).toMatchObject({ ok: false, error: expect.stringContaining("the most it takes") });
  });

  test("local-review risk is refused before the work is marked ready, and stored on the mark after", () => {
    withState((s) => {
      s.workspaces.risky = workspace({ localReview: undefined });
    });

    try {
      expect(() => localReviewRisk({ file: "a.ts", why: "core" }, "risky")).toThrow("local-review ready first");
      withState((s) => {
        s.workspaces.risky = workspace();
      });
      expect(() => localReviewRisk({ file: "a.ts", why: "core" }, "risky", () => false)).toThrow("a commit or PR cleared it");
      localReviewRisk({ file: "a.ts", lines: "3-9", why: "core" }, "risky", () => true);
      localReviewRisk({ file: "./b.ts", why: "auth" }, "risky", () => true);
      expect(getWorkspace(readState(), "risky").localReview?.risks).toEqual([
        { repo: "app", file: "a.ts", lines: [3, 9], why: "core" },
        { repo: "app", file: "b.ts", why: "auth" },
      ]);
    } finally {
      withState((s) => {
        delete s.workspaces.risky;
      });
    }
  });
});

describe("badge", () => {
  test("one icon per workspace awaiting review", () => {
    expect(localReviewBadgeOf(2).icons).toHaveLength(2);
    expect(localReviewBadgeOf(0).icons).toEqual([]);
  });
});

const ask = (question: string, header = "Next"): HookInput => ({ cwd: "/w/ws1/app", tool_name: "AskUserQuestion", tool_input: { questions: [{ question, header, options: [] }] } });
const ctx = { root: "/w", ws: "ws1", home: "/home/u", agent: AgentKind.Claude };

describe("ship questions", () => {
  test.each(["Ready to ship?", "Shall I ship now?", "The work is done. Ship it?", "Should I open a PR now?", "Ready to push this branch? Push it?", "Raise the draft PR?", "Create a pull request for review?"])("%s asks to ship", (q) => {
    expect(asksToShip(ask(q).tool_input!)).toBe(true);
  });

  test.each(["Which test framework should I use?", "Approve the plan?", "Split this item into slices?", "Which ship date fits the release?", "Which shipping provider should checkout default to?", "Should we ship the flag on for all regions?"])("%s does not", (q) => {
    expect(asksToShip(ask(q).tool_input!)).toBe(false);
  });

  test("the guard refuses a ship question while the workspace awaits no review", () => {
    expect(check(ask("Ship it?"), { ...ctx, shipAsk: true })).toBe(SHIP_ASK_REASON);
  });

  test("the guard lets it through once the work is marked, and lets other questions through", () => {
    expect(check(ask("Ship it?"), { ...ctx, shipAsk: false })).toBeUndefined();
    expect(check(ask("Ship it?"), ctx)).toBeUndefined();
    expect(check(ask("Which framework?"), { ...ctx, shipAsk: true })).toBeUndefined();
  });
});
