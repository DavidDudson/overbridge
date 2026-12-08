import { describe, expect, test } from "bun:test";
import { BlockVerdict, blockerOf, blockRefusal, blockVerdict, blockCallerRefusal, mergedPrompt, resolveBlocked, type ResolveDeps } from "../src/block";
import { CleanupCause, CleanupOutcome, type CleanupRecord } from "../src/cleanup-log";
import { frozenRows } from "../src/frozen";
import { type Blocked, blockedLabel, IceboxReason, type WorkspaceBlocked, iceboxLabel, iceboxReason, type State, type WorkspaceState } from "../src/state";

const SINCE = "2026-01-01T00:00:00.000Z";
const T0 = Date.parse(SINCE);
const blocked: WorkspaceBlocked = { on: { ws: "api", repo: "app", branch: "feat/api", pr: 7 } };

const ws = (extra: Partial<WorkspaceState> = {}): WorkspaceState => ({ created: SINCE, repos: { app: { branch: "feat/x" } }, ...extra });
const frozen = (b?: Blocked): WorkspaceState => ws({ iceboxed: { since: SINCE, blocked: b } });

// SAFETY: these tests read only `workspaces` and `cleanups`; the other State fields are never touched.
const stateOf = (workspaces: Record<string, WorkspaceState>, cleanups?: CleanupRecord[]): State => ({ workspaces, cleanups }) as State;
const removal = (cause: CleanupCause, atMs = T0 + 1000, outcome: CleanupOutcome = CleanupOutcome.Removed): CleanupRecord => ({ ws: "api", label: "api", atMs, outcome, cause });

describe("blockVerdict", () => {
  const facts = (over: Partial<Parameters<typeof blockVerdict>[1]> = {}) => ({ present: true, merged: false, cleanups: [], since: SINCE, ...over });

  test("waits while the blocker is open", () => {
    expect(blockVerdict(blocked, facts()).verdict).toBe(BlockVerdict.Wait);
  });
  test("thaws when the blocker's PRs merged", () => {
    expect(blockVerdict(blocked, facts({ merged: true })).verdict).toBe(BlockVerdict.Merged);
  });
  test("a blocker the merged-PR sweep removed merged", () => {
    expect(blockVerdict(blocked, facts({ present: false, cleanups: [removal(CleanupCause.Merged)] })).verdict).toBe(BlockVerdict.Merged);
  });
  test("a blocker removed any other way is surfaced, not revived", () => {
    for (const cause of [CleanupCause.Cleanup, CleanupCause.Kill, CleanupCause.Watching, CleanupCause.SessionEnded]) {
      const v = blockVerdict(blocked, facts({ present: false, cleanups: [removal(cause)] }));
      expect(v.verdict).toBe(BlockVerdict.Gone);
      expect(v.why).toContain(cause);
    }
  });
  test("a blocker with no recorded removal is gone, not merged", () => {
    expect(blockVerdict(blocked, facts({ present: false })).verdict).toBe(BlockVerdict.Gone);
  });
  test("ignores a merged removal from before the block and a failed one", () => {
    expect(blockVerdict(blocked, facts({ present: false, cleanups: [removal(CleanupCause.Merged, T0 - 1)] })).verdict).toBe(BlockVerdict.Gone);
    expect(blockVerdict(blocked, facts({ present: false, cleanups: [removal(CleanupCause.Merged, T0 + 1, CleanupOutcome.Failed)] })).verdict).toBe(BlockVerdict.Gone);
  });
});

describe("blockRefusal", () => {
  const s = stateOf({ a: ws(), b: ws(), c: frozen({ on: { ws: "a" } }) });

  test("allows a plain block", () => expect(blockRefusal(s, "b", "a")).toBeUndefined());
  test("refuses itself, a missing blocker and orchestration tabs", () => {
    expect(blockRefusal(s, "a", "a")).toContain("itself");
    expect(blockRefusal(s, "a", "nope")).toContain("no workspace");
    expect(blockRefusal(s, "a", "@root")).toContain("orchestration");
  });
  test("refuses a blocker being removed", () => {
    const removing = stateOf({ a: ws(), b: ws({ removing: { since: new Date().toISOString() } }) });
    expect(blockRefusal(removing, "a", "b")).toContain("being removed");
  });
  test("refuses a cycle, direct or through a chain", () => {
    expect(blockRefusal(s, "a", "c")).toContain("cycle");
    const chain = stateOf({ a: ws(), b: frozen({ on: { ws: "a" } }), c: frozen({ on: { ws: "b" } }) });
    expect(blockRefusal(chain, "a", "c")).toContain("cycle");
    expect(blockRefusal(chain, "c", "a")).toBeUndefined();
  });
});

describe("blocker details", () => {
  test("blockerOf records the single claimed branch and PR", () => {
    const s = stateOf({ api: ws({ repos: { app: { branch: "feat/api", pr: 7 } } }), two: ws({ repos: { a: { branch: "x" }, b: { branch: "y" } } }) });
    expect(blockerOf(s, "api")).toEqual({ ws: "api", repo: "app", branch: "feat/api", pr: 7 });
    expect(blockerOf(s, "two")).toEqual({ ws: "two" });
  });
  test("labels say what it waits on, or that the blocker went", () => {
    expect(blockedLabel(blocked)).toBe("blocked on api (app:feat/api #7)");
    expect(blockedLabel({ ...blocked, gone: { at: SINCE, why: "x" } })).toBe("blocker api removed, not merged");
    expect(mergedPrompt(blocked.on)).toContain("has merged");
  });
  test("the frozen view lists the block next to the claims", () => {
    const rows = frozenRows(stateOf({ plain: frozen(), waits: frozen(blocked) }));
    expect(rows.find((r) => r.ws === "plain")?.why).toBe("frozen");
    expect(rows.find((r) => r.ws === "waits")?.why).toBe("blocked on api (app:feat/api #7)");
  });
  test("iceboxLabel names the reason; an older record with no reason reads as frozen or blocked", () => {
    expect(iceboxLabel({ since: SINCE, reason: IceboxReason.Paused })).toBe("paused");
    expect(iceboxLabel({ since: SINCE })).toBe("frozen");
    expect(iceboxReason({ since: SINCE, blocked })).toBe(IceboxReason.Blocked);
    expect(iceboxLabel({ since: SINCE, reason: IceboxReason.Frozen })).toBe("frozen");
    expect(iceboxLabel({ since: SINCE, reason: IceboxReason.Blocked, blocked })).toBe("blocked on api (app:feat/api #7)");
  });
});

describe("resolveBlocked", () => {
  function run(state: State, mergedWs: string[] = []) {
    const thawed: [string, string][] = [];
    const gone: [string, string][] = [];

    const deps: ResolveDeps = {
      state: () => state,
      merged: (w) => mergedWs.includes(w),
      thaw: (w, prompt) => void thawed.push([w, prompt]),
      gone: (w, why) => void gone.push([w, why]),
    };

    return { result: resolveBlocked(deps), thawed, gone };
  }

  test("leaves a PR block to the watch", () => {
    const { result, thawed, gone } = run(stateOf({ waits: frozen({ onPr: { slug: "other/lib", pr: 40 } }) }));

    expect(result).toEqual({});
    expect(thawed).toEqual([]);
    expect(gone).toEqual([]);
  });

  test("thaws the blocked workspace with a merged note once the blocker merged", () => {
    const { result, thawed, gone } = run(stateOf({ api: ws(), waits: frozen(blocked) }), ["api"]);
    expect(result).toEqual({ waits: BlockVerdict.Merged });
    expect(thawed).toEqual([["waits", mergedPrompt(blocked.on)]]);
    expect(gone).toEqual([]);
  });
  test("leaves it frozen while the blocker is open", () => {
    const { result, thawed } = run(stateOf({ api: ws(), waits: frozen(blocked) }));
    expect(result).toEqual({ waits: BlockVerdict.Wait });
    expect(thawed).toEqual([]);
  });
  test("thaws after the blocker was cleaned up as merged", () => {
    const { thawed } = run(stateOf({ waits: frozen(blocked) }, [removal(CleanupCause.Merged)]));
    expect(thawed.map(([w]) => w)).toEqual(["waits"]);
  });
  test("surfaces a blocker removed unmerged and never thaws", () => {
    const { result, thawed, gone } = run(stateOf({ waits: frozen(blocked) }, [removal(CleanupCause.Cleanup)]));
    expect(result).toEqual({ waits: BlockVerdict.Gone });
    expect(thawed).toEqual([]);
    expect(gone[0]?.[1]).toContain("without merging");
  });
  test("skips plain icebox, already-surfaced blocks and workspaces being removed", () => {
    const surfaced: Blocked = { ...blocked, gone: { at: SINCE, why: "x" } };
    const s = stateOf({ ice: frozen(), seen: frozen(surfaced), going: { ...frozen(blocked), removing: { since: new Date().toISOString() } } });
    expect(run(s).result).toEqual({});
  });
  test("one failing thaw does not stop the rest", () => {
    const s = stateOf({ api: ws(), w1: frozen(blocked), w2: frozen(blocked) });
    const thawed: string[] = [];

    const result = resolveBlocked({
      state: () => s,
      merged: () => true,
      thaw: (w) => {
        if (w === "w1") throw new Error("no session");
        thawed.push(w);
      },
      gone: () => {},
    });

    expect(thawed).toEqual(["w2"]);
    expect(result.w1).toBe(BlockVerdict.Merged);
  });

  test("blockCallerRefusal: an agent blocks only its own workspace, the orchestrator any, a user any", () => {
    expect(blockCallerRefusal({ ws: "a", agent: true }, "a")).toBeUndefined();
    expect(blockCallerRefusal({ ws: "a", agent: true }, "b")).toContain("only its own");
    expect(blockCallerRefusal({ ws: "@root", agent: true }, "b")).toBeUndefined();
    expect(blockCallerRefusal({ agent: false }, "b")).toBeUndefined();
  });
});
