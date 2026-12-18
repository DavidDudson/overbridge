import { describe, expect, test } from "bun:test";
import { prBlocked, PrBlockVerdict, prBlockVerdict, resolvePrBlockers, seenOf, type PrBlockDeps } from "../src/block-pr";
import { type GhItem, ItemKind } from "../src/gh-bulk";
import { type Blocked, blockedLabel, describeBlocker, type PrBlocked, type PrBlocker, type State, type WorkspaceState } from "../src/state";

const SINCE = "2026-01-01T00:00:00.000Z";
const ON: PrBlocker = { slug: "other/lib", pr: 40 };

/** An open, green, mergeable PR of someone else's, as the bulk read returns it. */
const item = (over: Partial<GhItem> = {}): GhItem => ({
  number: ON.pr,
  kind: ItemKind.Pr,
  repo: ON.slug,
  title: "Fix the parser",
  state: "OPEN",
  url: `https://github.com/${ON.slug}/pull/${ON.pr}`,
  labels: [],
  author: "alice",
  headSha: "h1",
  checks: "SUCCESS",
  mergeable: "MERGEABLE",
  complete: true,
  ...over,
});

const blockedOn = (over: Omit<Partial<PrBlocked>, "onPr"> = {}, on: PrBlocker = ON): PrBlocked => ({ ...over, onPr: on });
const frozen = (b: Blocked): WorkspaceState => ({ created: SINCE, repos: { app: { branch: "feat/x" } }, iceboxed: { since: SINCE, blocked: b } });

// SAFETY: these tests read only `workspaces`; the other State fields are never touched.
const stateOf = (workspaces: Record<string, WorkspaceState>): State => ({ version: 1, workspaces }) as State;

describe("prBlockVerdict", () => {
  test("waits while the PR is open and quiet, or could not be read", () => {
    expect(prBlockVerdict(blockedOn(), item()).verdict).toBe(PrBlockVerdict.Wait);
    expect(prBlockVerdict(blockedOn(), undefined).verdict).toBe(PrBlockVerdict.Wait);
  });

  test("a merge thaws; a close or a missing PR is surfaced", () => {
    expect(prBlockVerdict(blockedOn(), item({ state: "MERGED" })).verdict).toBe(PrBlockVerdict.Merged);
    expect(prBlockVerdict(blockedOn(), item({ state: "CLOSED" }))).toEqual({ verdict: PrBlockVerdict.Gone, why: "other/lib#40 was closed without merging", changes: [] });
    expect(prBlockVerdict(blockedOn(), null).verdict).toBe(PrBlockVerdict.Gone);
  });

  test("failed CI or a conflict wakes the waiter, naming what changed", () => {
    expect(prBlockVerdict(blockedOn(), item({ checks: "FAILURE" }))).toEqual({ verdict: PrBlockVerdict.Changed, why: "other/lib#40: its CI failed", changes: ["its CI failed"] });
    expect(prBlockVerdict(blockedOn(), item({ checks: "ERROR", mergeable: "CONFLICTING" })).why).toBe("other/lib#40: its CI failed and it has a merge conflict");
    expect(prBlockVerdict(blockedOn(), item({ checks: "PENDING" })).verdict).toBe(PrBlockVerdict.Wait);
  });

  test("a failure already seen at block time does not wake it; the same failure on a new head does", () => {
    const seen = blockedOn({ seen: seenOf(item({ checks: "FAILURE", mergeable: "CONFLICTING" })) });

    expect(seen.seen).toEqual({ ci: "h1", conflict: "h1" });
    expect(prBlockVerdict(seen, item({ checks: "FAILURE", mergeable: "CONFLICTING" })).verdict).toBe(PrBlockVerdict.Wait);
    expect(prBlockVerdict(seen, item({ headSha: "h2", checks: "FAILURE" })).verdict).toBe(PrBlockVerdict.Changed);
  });
});

describe("PR blocker references and refusals", () => {
  test("labels name the PR", () => {
    expect(describeBlocker(ON)).toBe("other/lib#40");
    expect(blockedOn()).not.toHaveProperty("on");
    expect(blockedLabel(blockedOn())).toBe("blocked on other/lib#40");
    expect(blockedLabel(blockedOn({ gone: { at: SINCE, why: "x" } }))).toBe("blocker other/lib#40 closed, not merged");
  });

  test("only open PR blocks are listed: workspace blocks and surfaced ones are not", () => {
    const state = stateOf({ a: frozen(blockedOn()), b: frozen({ on: { ws: "api" } }), c: frozen(blockedOn({ gone: { at: SINCE, why: "x" } })) });

    expect(prBlocked(state).map((b) => b.ws)).toEqual(["a"]);
  });
});

describe("resolvePrBlockers", () => {
  function world(workspaces: Record<string, WorkspaceState>, items: Record<string, Record<number, GhItem | null> | undefined>) {
    const thawed: { ws: string; prompt: string }[] = [];
    const gone: string[] = [];
    const reads: { slug: string; numbers: number[] }[] = [];

    const deps: PrBlockDeps = {
      state: () => stateOf(workspaces),
      read: async (slug, numbers) => {
        reads.push({ slug, numbers });

        return items[slug];
      },
      thaw: (ws, prompt) => void thawed.push({ ws, prompt }),
      gone: (ws) => void gone.push(ws),
      log: () => undefined,
    };

    return { deps, thawed, gone, reads };
  }

  test("one read per repo; a merge thaws with merge-main, a red build thaws with what changed, a close is surfaced", async () => {
    const other = { slug: "other/lib", pr: 41 };

    const w = world(
      { a: frozen(blockedOn()), b: frozen(blockedOn({}, other)), c: frozen(blockedOn({}, { slug: "x/y", pr: 1 })), d: frozen(blockedOn({}, { slug: "x/y", pr: 2 })) },
      { "other/lib": { 40: item({ state: "MERGED" }), 41: item({ number: 41, checks: "FAILURE" }) }, "x/y": { 1: item({ state: "CLOSED" }), 2: item() } },
    );

    expect(await resolvePrBlockers(w.deps)).toEqual({ a: PrBlockVerdict.Merged, b: PrBlockVerdict.Changed, c: PrBlockVerdict.Gone, d: PrBlockVerdict.Wait });
    expect(w.reads).toEqual([
      { slug: "other/lib", numbers: [40, 41] },
      { slug: "x/y", numbers: [1, 2] },
    ]);
    expect(w.thawed.map((t) => t.ws)).toEqual(["a", "b"]);
    expect(w.thawed[0]?.prompt).toContain("has merged. Merge the latest default branch");
    expect(w.thawed[1]?.prompt).toContain("its CI failed. It is not yours to fix");
    expect(w.gone).toEqual(["c"]);
  });

  test("a failed read, or a reply that leaves the PR out, changes nothing", async () => {
    const failed = world({ a: frozen(blockedOn()) }, {});

    expect(await resolvePrBlockers(failed.deps)).toEqual({ a: PrBlockVerdict.Wait });
    expect(failed.thawed).toEqual([]);
    expect(failed.gone).toEqual([]);

    const partial = world({ a: frozen(blockedOn()) }, { "other/lib": {} });

    expect(await resolvePrBlockers(partial.deps)).toEqual({ a: PrBlockVerdict.Wait });
    expect(partial.gone).toEqual([]);
  });

  test("slugs that differ only in case share one read", async () => {
    const w = world({ a: frozen(blockedOn()), b: frozen(blockedOn({}, { slug: "Other/Lib", pr: 41 })) }, { "other/lib": { 40: item(), 41: item({ number: 41 }) } });

    expect(await resolvePrBlockers(w.deps)).toEqual({ a: PrBlockVerdict.Wait, b: PrBlockVerdict.Wait });
    expect(w.reads).toEqual([{ slug: "other/lib", numbers: [40, 41] }]);
  });

  test("a thrown read or thaw stops only its own workspaces", async () => {
    const w = world({ a: frozen(blockedOn()), b: frozen(blockedOn({}, { slug: "x/y", pr: 1 })), c: frozen(blockedOn({}, { slug: "x/y", pr: 2 })) }, { "x/y": { 1: item({ state: "MERGED" }), 2: item({ state: "MERGED" }) } });
    const read = w.deps.read;

    const deps: PrBlockDeps = {
      ...w.deps,
      read: async (slug, numbers) => {
        if (slug === "other/lib") {
          throw new Error("boom");
        }

        return read(slug, numbers);
      },
      thaw: (ws, prompt) => {
        if (ws === "b") {
          throw new Error("no tab");
        }

        w.deps.thaw(ws, prompt);
      },
    };

    expect(await resolvePrBlockers(deps)).toEqual({ a: PrBlockVerdict.Wait, b: PrBlockVerdict.Merged, c: PrBlockVerdict.Merged });
    expect(w.thawed.map((t) => t.ws)).toEqual(["c"]);
  });
});
