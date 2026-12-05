import { describe, expect, test } from "bun:test";
import type { PrRow } from "../src/pr-rows";
import { Triage, triage, triageLines, type TriageClaim, type TriageFacts } from "../src/pr-triage";
import { Stage } from "../src/pr-stage";
import { claimsOf, watchedIn } from "../src/pr-triage-run";
import type { Stack } from "../src/stack";
import type { WatchEntry, WorkspaceState } from "../src/state";

const SLUG = "megaport/web-monorepo";

/** A typical open PR: approved, green, mergeable, so its next step is merge. */
const prRow = (over: Partial<PrRow> = {}): PrRow => {
  const number = over.number ?? 4106;

  return {
    repo: SLUG,
    number,
    title: "ts-extensions: add collect",
    url: `https://github.com/${over.repo ?? SLUG}/pull/${number}`,
    author: "me",
    draft: false,
    updatedAt: "2026-12-01T00:00:00Z",
    mergeable: "MERGEABLE",
    mergeState: "CLEAN",
    ci: "success",
    decision: "APPROVED",
    head: "abc123",
    ...over,
  };
};

const conflicting = (over: Partial<PrRow> = {}) => prRow({ mergeable: "CONFLICTING", mergeState: "DIRTY", ...over });

const claim = (over: Partial<TriageClaim> = {}): TriageClaim => ({ ws: "ws1", slug: SLUG, prs: new Set([4106]), iceboxed: false, ...over });

const facts = (over: Partial<TriageFacts> = {}): TriageFacts => ({
  claims: [],
  watched: () => false,
  silenced: () => false,
  repoOf: (slug) => (slug === SLUG ? "web-monorepo" : undefined),
  ...over,
});

describe("triage", () => {
  test("an unclaimed conflicting PR is picked up in its registered repo", () => {
    const [entry] = triage([conflicting()], facts());

    expect(entry).toMatchObject({ decision: Triage.PickUp, registeredRepo: "web-monorepo", stage: Stage.Conflict, next: "fix conflicts", head: "abc123" });  });

  test("a silenced PR the watch holds says it is still watched", () => {
    const [entry] = triage([prRow()], facts({ silenced: () => true, watched: () => true }));
    expect(entry?.reason).toBe("silenced: badges muted, still watched");
  });

  test("a silenced PR records that it needs no action, even when it needs me", () => {
    const row = conflicting();
    const [entry] = triage([row], facts({ silenced: (r) => r.url === row.url }));

    expect(entry).toMatchObject({ decision: Triage.Silenced, reason: "silenced: no action" });
  });

  test("a claimed PR names its workspace, and an iceboxed one says to thaw it", () => {
    expect(triage([conflicting()], facts({ claims: [claim()] }))[0]).toMatchObject({ decision: Triage.Claimed, ws: "ws1" });
    expect(triage([conflicting()], facts({ claims: [claim({ iceboxed: true })] }))[0]?.reason).toContain("thaw");
  });

  test("a claim matches the owner case-insensitively and covers every stack layer it holds", () => {
    const rows = [conflicting({ repo: "Megaport/Web-Monorepo", number: 7 })];

    expect(triage(rows, facts({ claims: [claim({ prs: new Set([6, 7]) })] }))[0]?.decision).toBe(Triage.Claimed);
  });

  test("a watched PR is left to the watch", () => {
    expect(triage([conflicting()], facts({ watched: (slug, pr) => slug === SLUG && pr === 4106 }))[0]?.decision).toBe(Triage.Watched);
  });

  test("a PR waiting on CI or a reviewer needs nothing", () => {
    const [ci, reviewer] = triage([prRow({ ci: "pending" }), prRow({ number: 2, decision: "REVIEW_REQUIRED", mergeState: "BLOCKED", reviewRequested: true })], facts());

    expect(ci).toMatchObject({ decision: Triage.Waiting, reason: "waiting: wait: CI" });
    expect(reviewer?.decision).toBe(Triage.Waiting);
  });

  test("a PR that needs me in a repo that is not registered says so", () => {
    expect(triage([conflicting({ repo: "other/repo" })], facts())[0]).toMatchObject({ decision: Triage.Unregistered });
  });

  test("merged rows are left out and the order is kept", () => {
    const out = triage([prRow({ number: 1 }), prRow({ number: 2, merged: true }), prRow({ number: 3 })], facts());

    expect(out.map((e) => e.pr)).toEqual([1, 3]);
  });

  test("a row with no head leaves it unset", () => {
    expect(triage([prRow({ head: undefined })], facts())[0]).not.toHaveProperty("head");
  });
});

describe("decision precedence", () => {
  const yes = (): boolean => true;
  const none = (): string | undefined => undefined;

  const cases: [string, Partial<TriageFacts>, Triage][] = [
    ["silenced beats claimed and watched", { silenced: yes, claims: [claim()], watched: yes }, Triage.Silenced],
    ["claimed beats watched", { claims: [claim()], watched: yes }, Triage.Claimed],
    ["watched beats needs me", { watched: yes }, Triage.Watched],
    ["silenced beats unregistered", { silenced: yes, repoOf: none }, Triage.Silenced],
  ];

  test.each(cases)("%s", (_name, over, decision) => {
    expect(triage([conflicting()], facts(over))[0]?.decision).toBe(decision);
  });
});

const workspace = (repos: WorkspaceState["repos"], over: Partial<WorkspaceState> = {}): WorkspaceState => ({ created: "2026-12-01T00:00:00Z", repos, ...over });

const watchEntry = (over: Partial<WatchEntry> = {}): WatchEntry => ({
  repo: "web-monorepo",
  slug: SLUG,
  branch: "feat/x",
  pr: 4106,
  ws: "ws1",
  since: "2026-12-01T00:00:00Z",
  noticedAt: "2026-12-01T00:00:00Z",
  ...over,
});

describe("claimsOf", () => {
  const twoLayers: Stack = { trunk: "main", layers: [{ branch: "feat/a", pr: 6 }, { branch: "feat/b", pr: 7 }] };
  const readers = { slugOf: (repo: string) => (repo === "web-monorepo" ? SLUG : undefined), stacksOf: () => [twoLayers] };

  test("a claim on one layer covers every layer of its stack", () => {
    const [only] = claimsOf({ workspaces: { ws1: workspace({ "web-monorepo": { branch: "feat/a", pr: 6 } }) } }, readers);

    expect(only).toMatchObject({ ws: "ws1", slug: SLUG, iceboxed: false });
    expect([...only!.prs].sort()).toEqual([6, 7]);
  });

  test("a removing workspace, an unregistered repo and an empty claim hold nothing", () => {
    const state = {
      workspaces: {
        gone: workspace({ "web-monorepo": { pr: 1 } }, { removing: { since: "2026-12-01T00:00:00Z", pid: process.pid } }),
        other: workspace({ elsewhere: { pr: 2 } }),
        empty: workspace({ "web-monorepo": {} }),
      },
    };

    expect(claimsOf(state, readers)).toEqual([]);
  });

  test("an unreadable stack catalog still counts the claimed PR, and an iceboxed workspace says so", () => {
    const failing = { ...readers, stacksOf: () => { throw new Error("catalog unreadable"); } };
    const [only] = claimsOf({ workspaces: { ws1: workspace({ "web-monorepo": { branch: "feat/a", pr: 6 } }, { iceboxed: { since: "2026-12-01T00:00:00Z" } }) } }, failing);

    expect([...only!.prs]).toEqual([6]);
    expect(only?.iceboxed).toBe(true);
  });
});

describe("watchedIn", () => {
  test("an unpaused entry counts, a paused one does not", () => {
    expect(watchedIn({ watching: { [`${SLUG}#4106`]: watchEntry() } })(SLUG, 4106)).toBe(true);
    expect(watchedIn({ watching: { [`${SLUG}#4106`]: watchEntry({ paused: "2026-12-01T00:00:00Z" }) } })(SLUG, 4106)).toBe(false);
    expect(watchedIn({})(SLUG, 4106)).toBe(false);
  });
});

describe("triageLines", () => {
  test("pads the decision and says when there is nothing", () => {
    expect(triageLines([])).toEqual(["no open PRs"]);
    const lines = triageLines(triage([prRow({ ci: "pending" }), conflicting({ number: 2 })], facts()));

    expect(lines[0]).toStartWith("waiting ");
    expect(lines[1]).toStartWith("pickup  ");
    expect(lines[1]).toContain(`${SLUG}#2`);
  });
});
