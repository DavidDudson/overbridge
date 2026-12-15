/**
 * Records the TypeScript watch rules (`src/watch.ts`, `src/nudge.ts`, `src/ci-hold.ts`, `src/main-red.ts`, `src/block-pr.ts`, `src/stamp.ts`)
 * as golden fixtures for the Rust port (`crates/ob-watch`): which needs a PR has, whether and what a nudge sends, which
 * triggers fire and what the agent is told, what a blocked workspace does, and how the main-red read is asked and parsed.
 * Run: `bun tools/record-watch-fixtures.ts`. The Rust tests read `proto/fixtures/watch/cases.json`;
 * `test/watch-fixtures.test.ts` fails when it no longer matches what this code records.
 */
import { writeFileSync } from "node:fs";
import { join } from "node:path";
import type { GhItem } from "../src/gh-bulk";
import { draftHoldOf, failsOnlyWithMain } from "../src/ci-hold";
import { mainRedQuery, parseMainRed } from "../src/main-red";
import { decideNudge, duplicatesOf, failingChecks, needHash, needsOf, nudgeMessage, recordSent, routeMainFix, withoutMainOnly, type CheckContext, type MainBreak, type MainRole, type NudgeLayer, type NudgeRecord, type NudgeSettings } from "../src/nudge";
import { parsePrBlocker, prBlockVerdict } from "../src/block-pr";
import { isDue } from "../src/stamp";
import type { PrBlocked, WatchEntry, WatchFired } from "../src/state";
import { manualTriggers, markFired, promptFor, rearmFired, triggersFor, type Trigger, type TriggerGate, type WatchRow } from "../src/watch";
import type { PrRow } from "../src/pr-rows";

export const FIXTURE = join(import.meta.dir, "../proto/fixtures/watch/cases.json");

const NOW = Date.parse("2026-12-15T10:30:15Z");

const URL = "https://github.com/o/r/pull/7";

// SAFETY: the base row lists every required field of PrRow
const row = (o: Partial<PrRow> = {}): PrRow => ({ repo: "o/r", number: 7, title: "t", url: URL, author: "me", draft: false, updatedAt: "2026-12-15T09:00:00Z", head: "abc", ...o }) as PrRow;

const MAIN: MainBreak = { branch: "main", failing: ["test"] };

const set = <T>(s: ReadonlySet<T>): T[] => [...s].toSorted();

const draftHold = () =>
  [
    [false, "2026-12-01T00:00:00Z", 24],
    [true, "2026-12-01T00:00:00Z", 24],
    [true, "2026-12-14T10:30:15Z", 24],
    [true, "2026-12-14T10:30:16Z", 24],
    [true, "2026-12-01T00:00:00Z", 0],
    [true, "2026-12-01T00:00:00Z", -5],
    [true, undefined, 24],
    [true, "yesterday", 24],
    [true, "2027-01-01T00:00:00Z", 24],
  ].map(([draft, headPushedAt, holdHours]) => {
    const input = { draft, headPushedAt, holdHours, nowMs: NOW };

    // SAFETY: each row holds a boolean draft, an ISO push time and a number of hours; the cast drops the `PrRow` fields the rule does not read.
    return { input, hold: draftHoldOf({ draft, headPushedAt } as Pick<PrRow, "draft" | "headPushedAt">, NOW, holdHours as number) };
  });

// SAFETY: each row holds the failing names, the cut flag and the main names; the cast drops the `PrRow` fields the rule does not read.
const onlyWithMain = () =>
  [
    [["a", "b"], false, ["a", "b", "c"]],
    [["a", "z"], false, ["a", "b"]],
    [[], false, ["a"]],
    [["a"], true, ["a"]],
    [["a"], false, []],
  ].map(([failing, checksCut, main]) => ({ input: { failing, checksCut, main }, only: failsOnlyWithMain({ failing, checksCut } as Pick<PrRow, "failing" | "checksCut">, main as string[]) }));

const NEED_ROWS: Partial<PrRow>[] = [
  {},
  { mergeable: "CONFLICTING" },
  { mergeState: "DIRTY", botThreads: 2 },
  { ci: "failure", failing: ["lint", "test"] },
  { ci: "failure", failing: ["test"], botThreads: 1 },
  { ci: "failure" },
  { ci: "failure", failing: ["test"], checksCut: true },
  { mergeState: "BEHIND", botThreads: 1 },
  { decision: "CHANGES_REQUESTED", humanThreads: 1 },
  { humanThreads: 3 },
  { mergeable: "CONFLICTING", decision: "CHANGES_REQUESTED", humanThreads: 2 },
  { ci: "failure", failing: ["a", "b"], mergeable: "CONFLICTING", mergeState: "BEHIND", botThreads: 4, humanThreads: 1, decision: "CHANGES_REQUESTED" },
];

const needCases = () =>
  NEED_ROWS.flatMap((r) =>
    [undefined, MAIN].flatMap((main) =>
      (["open", "held"] as const).map((draft) => {
        const full = row(r);
        const needs = needsOf(full, main, draft);

        return { input: { row: full, main, draft }, needs, kept: withoutMainOnly(needs, full, main) };
      }),
    ),
  );

const hashCases = () => {
  const need = (key: string) => ({ kind: "ci" as const, key, text: "" });
  const inputs = [[{ pr: 7, needs: [need("b"), need("a")] }, { pr: 8, needs: [] }], [{ pr: 7, needs: [need("a"), need("b")] }], [], [{ pr: 1, needs: [need("conflict")] }, { pr: 2, needs: [need("ci:x,y"), need("threads:2")] }]];

  return inputs.map((perPr) => ({ input: perPr, hash: needHash(perPr) }));
};

const failingCases = () => {
  const run = (name: string, status: string, conclusion: string): CheckContext => ({ name, status, conclusion });
  const status = (context: string, state: string): CheckContext => ({ context, state });
  const many = Array.from({ length: 14 }, (_, i) => run("c" + String(i).padStart(2, "0"), "COMPLETED", "FAILURE"));

  return [
    [run("test", "COMPLETED", "FAILURE"), run("lint", "COMPLETED", "TIMED_OUT"), run("build", "COMPLETED", "SUCCESS"), run("slow", "IN_PROGRESS", "FAILURE"), run("test", "COMPLETED", "ACTION_REQUIRED"), status("ci/deploy", "ERROR"), status("ci/ok", "SUCCESS")],
    many,
    [],
  ].map((contexts) => ({ input: contexts, failing: failingChecks(contexts) }));
};

const rec = (hash: string, at: string, count: number, failedAt?: string): NudgeRecord => {
  const record: NudgeRecord = { hash, at, count };

  if (failedAt) record.failedAt = failedAt;

  return record;
};

const SETTINGS: NudgeSettings = { cooldownMinutes: 30, maxNudges: 3 };

const decideCases = () =>
  [undefined, rec("h", "2026-12-15T10:10:15Z", 1), rec("h", "2026-12-15T08:00:00Z", 1, "2026-12-15T10:20:00Z"), rec("h", "2026-12-15T08:00:00Z", 1, "2026-12-15T09:00:00Z"), rec("h", "2026-12-15T09:00:00Z", 1), rec("h", "2026-12-15T09:00:00Z", 3), rec("old", "2026-12-15T09:00:00Z", 3), rec("h", "never", 3)].map((record) => ({
    input: { record, hash: "h", nowMs: NOW, settings: SETTINGS },
    decision: decideNudge(record, "h", NOW, SETTINGS),
  }));

const sentCases = () => [undefined, rec("h", "2026-12-15T09:00:00Z", 2), rec("old", "2026-12-15T09:00:00Z", 2)].map((record) => ({ input: { record, hash: "h", nowIso: "2026-12-15T10:30:15.000Z" }, record: recordSent(record, "h", "2026-12-15T10:30:15.000Z") }));

const layer = (pr: number, ...texts: string[]): NudgeLayer => ({ pr, url: "https://github.com/o/r/pull/" + pr, needs: texts.map((t) => ({ kind: "ci" as const, key: t, text: t })) });

const messageCases = () => {
  const roles: (MainRole | undefined)[] = [undefined, { role: "fixer", checks: ["test"], branch: "main" }, { role: "fixer", checks: ["a", "b"], branch: "main" }, { role: "other", fixer: "ws-9", checks: ["test"], branch: "main" }];
  const units = [[layer(7, "a", "b")], [layer(1), layer(2, "x"), layer(3, "y")], [layer(4, "only one")], [layer(1, "x"), layer(2, "y")]];

  return units.flatMap((layers) => roles.map((main) => ({ input: { layers, main }, message: nudgeMessage(layers, main) })));
};

const routeCases = () => {
  const c = [{ ws: "b", pr: 5 }, { ws: "a", pr: 5 }, { ws: "c", pr: 9 }];

  // SAFETY: each row pairs the candidate list with a workspace name or undefined, as `routeMainFix` takes them.
  return [[c, "c"], [c, "gone"], [c, undefined], [[], undefined]].map(([candidates, previous]) => ({ input: { candidates, previous }, ws: routeMainFix(candidates as typeof c, previous as string | undefined) ?? null }));
};

const dupCases = () => {
  const holder = (ws: string, prs: number[], idle: boolean, watched: boolean) => ({ ws, prs: new Set(prs), idle, watched });

  const lists = [
    [holder("single", [2], false, false), holder("stack", [1, 2, 3], true, false), holder("other", [9], true, false)],
    [holder("active", [4], false, false), holder("watched", [4], true, true)],
    [holder("a", [1], true, false), holder("b", [1], true, false)],
  ];

  return lists.map((holders) => ({ input: holders.map((h) => ({ ...h, prs: set(h.prs) })), duplicates: Object.fromEntries(duplicatesOf(holders)) }));
};

const BOTS = [{ source: "coderabbit|copilot", flags: "i" }];

const bots = () => BOTS.map((b) => new RegExp(b.source, b.flags));

const entry = (noticedAt: string, fired?: WatchFired): WatchEntry => {
  const head = { repo: "r", slug: "o/r", branch: "b", pr: 7, ws: "w", since: "2026-12-01T00:00:00.000Z", noticedAt };
  const tail = { failure: "old", failedAt: "2026-12-01T00:00:00.000Z" };

  return fired ? { ...head, fired, ...tail } : { ...head, ...tail };
};

const triggerCases = () => {
  const entries = [entry("2026-12-10T00:00:00Z"), entry("2026-12-10T00:00:00Z", { ci: "abc", conflict: "abc", threads: "2" }), entry("2026-12-10T00:00:00Z", { ci: "old", conflict: "old" })];

  const rows: Partial<PrRow>[] = [
    {},
    { activity: { CodeRabbitAI: "2026-12-11T00:00:00Z", human: "2026-12-12T00:00:00Z", "coderabbit-old": "2026-12-09T00:00:00Z" } },
    { activity: { copilot: "2026-12-11T00:00:00Z", coderabbit: "2026-12-11T00:00:00Z" } },
    { botThreads: 2 },
    { mergeable: "CONFLICTING", ci: "failure" },
    { mergeable: "CONFLICTING", ci: "failure", failing: ["test"], botThreads: 1 },
    { ci: "failure", failing: ["lint"], checksCut: true },
  ];

  const gates: TriggerGate[] = [{ draft: "open", mainFailing: [] }, { draft: "held", mainFailing: [] }, { draft: "open", mainFailing: ["test"] }];

  return entries.flatMap((e) =>
    rows.flatMap((r) =>
      gates.map((gate) => {
        const full = row(r);
        // SAFETY: row() fills every PrRow field, and triggersFor reads only those
        const triggers = triggersFor(e, full as WatchRow, bots(), gate);

        return { input: { entry: e, row: full, bots: BOTS, gate }, triggers, fired: markFired(e, triggers, "2026-12-15T00:00:00.000Z") };
      }),
    ),
  );
};

const rearmCases = () => {
  const fired: WatchFired[] = [{ ci: "abc", conflict: "abc", threads: "2" }, { ci: "abc", ciRearmed: "abc" }, { conflict: "abc" }, {}];

  return fired.flatMap((f) =>
    [["failure", 2], ["none", 2], ["success", 0], ["pending", 0], ["pending", undefined], [undefined, 1]].map(([ci, botThreads]) => {
      // SAFETY: the case table pairs each ci with a CI state or undefined and each botThreads with a count or undefined
      const out = rearmFired(f, { ci, botThreads } as Pick<WatchRow, "ci" | "botThreads">);

      return { input: { fired: f, ci, botThreads }, changed: out !== f, fired: out };
    }),
  );
};

const manualCases = () => {
  const rows: Partial<PrRow>[] = [{ botThreads: 2 }, { mergeable: "CONFLICTING", ci: "failure" }, { mergeable: "CONFLICTING", ci: "failure", head: undefined }, { ci: "failure" }, {}];

  return rows.map((r) => ({ input: row(r), triggers: manualTriggers(row(r)) }));
};

const promptCases = () => {
  const t = (kind: Trigger["kind"], why: string, threads?: number): Trigger => {
    const trigger: Trigger = { kind, key: "k", why };

    if (threads) trigger.threads = threads;

    return trigger;
  };

  const sets = [[t("feedback", "bot commented"), t("ci", "CI failed")], [t("conflict", "merge conflict")], [t("ci", "CI failed")], [t("conflict", "merge conflict"), t("ci", "CI failed")], [t("feedback", "2 unresolved bot review threads", 2)]];

  return sets.flatMap((triggers) =>
    [[undefined, undefined], ["", undefined], ["Facts.", undefined], [undefined, { repo: "r", branch: "feat-2" }], ["Facts.", { repo: "r", branch: "feat-2" }]].map(([digest, layerOf]) => {
      // SAFETY: the table pairs each digest with a string or undefined and each layer with { repo, branch } or undefined
      const prompt = promptFor(triggers, URL, digest as string | undefined, layerOf as { repo: string; branch: string } | undefined);

      return { input: { triggers, url: URL, digest, layer: layerOf }, prompt };
    }),
  );
};

// SAFETY: the literal lists every required field of GhItem a verdict reads
const item = (state: string, o: Partial<GhItem> = {}): GhItem => ({ number: 5, kind: "pr", repo: "o/r", title: "t", state, url: "u", labels: [], complete: true, headSha: "h1", ...o }) as GhItem;

const verdictCases = () => {
  const blocked = (seen?: PrBlocked["seen"]): PrBlocked => {
    // SAFETY: onPr is the only required field of PrBlocked; seen is added when given
    const b = { onPr: { slug: "o/r", pr: 5 } } as PrBlocked;

    if (seen) b.seen = seen;

    return b;
  };

  // SAFETY: the table pairs each GhItem with the seen record or undefined
  const reads: [unknown, PrBlocked, GhItem | null | undefined][] = [
    [{ kind: "unread" }, blocked(), undefined],
    [{ kind: "missing" }, blocked(), null],
    ...[item("MERGED"), item("CLOSED"), item("OPEN", { checks: "SUCCESS", mergeable: "MERGEABLE" })].map((i): [unknown, PrBlocked, GhItem] => [{ kind: "item", item: i }, blocked(), i]),
    ...[
      [item("OPEN", { checks: "FAILURE", headSha: "h2" }), { ci: "h1" }],
      [item("OPEN", { checks: "FAILURE", headSha: "h1" }), { ci: "h1" }],
      [item("OPEN", { checks: "ERROR", mergeable: "CONFLICTING", headSha: "h2" }), undefined],
      [item("OPEN", { mergeable: "CONFLICTING", headSha: "h2" }), { conflict: "h1" }],
      [item("OPEN", { mergeable: "CONFLICTING", headSha: "h2" }), { conflict: "h2" }],
    ].map(([i, seen]): [unknown, PrBlocked, GhItem] => [{ kind: "item", item: i }, blocked(seen as PrBlocked["seen"]), i as GhItem]),
  ];

  return reads.map(([read, b, i]) => ({ input: { onPr: b.onPr, seen: b.seen, read }, decision: prBlockVerdict(b, i) }));
};

const parseBlockerCases = () => ["owner/name#12", "https://github.com/owner/name/pull/12", "https://github.com/owner/name/pull/12/", "owner/name#0", "owner/name#", "owner/name#1x", "owner#1", "a/b/c#1", "https://github.com/owner/name/issues/12", "12", "o/r#007", "Owner/Na_me.x-y#3"].map((ref) => ({ ref, blocker: parsePrBlocker(ref) ?? null }));

const mainRedCases = () => {
  const slugLists = [["o/a", "not a slug", "o2/b.c"], ["o/a"], [], ["bad"]];

  const reply = JSON.stringify({
    data: {
      r0: { defaultBranchRef: { name: "main", target: { statusCheckRollup: { contexts: { nodes: [{ __typename: "CheckRun", name: "test", status: "COMPLETED", conclusion: "FAILURE" }, { __typename: "CheckRun", name: "lint", status: "COMPLETED", conclusion: "SUCCESS" }, { __typename: "StatusContext", context: "ci/deploy", state: "ERROR" }] } } } } },
      r1: null,
      r2: { defaultBranchRef: { name: "trunk", target: { statusCheckRollup: { contexts: null } } } },
      r3: { defaultBranchRef: { name: "main", target: { statusCheckRollup: null } } },
    },
  });

  const replies = [reply, "nope", "{}", '{"data":null}', '{"data":{}}'];
  const slugs = ["o/a", "bad", "o/b", "o/c", "o/d", "o/e"];

  return {
    query: slugLists.map((s) => ({ slugs: s, query: mainRedQuery(s) })),
    parse: replies.map((out) => {
      try {
        return { out, slugs, red: Object.fromEntries(parseMainRed(out, slugs)) };
      } catch (e) {
        // SAFETY: parseMainRed throws Error values only
        return { out, slugs, error: (e as Error).message };
      }
    }),
  };
};

// SAFETY: every row of the table is [number | undefined, number]
const dueCases = () => [[undefined, 100_000], [40_000, 100_000], [40_001, 100_000], [150_000, 100_000], [160_000, 100_000], [160_001, 100_000]].map(([at, now]) => ({ input: { at, now, intervalMs: 60_000 }, due: isDue(at, now as number, 60_000) }));

export function record() {
  return {
    draftHold: draftHold(),
    onlyWithMain: onlyWithMain(),
    needs: needCases(),
    hash: hashCases(),
    failing: failingCases(),
    decide: decideCases(),
    sent: sentCases(),
    message: messageCases(),
    route: routeCases(),
    duplicates: dupCases(),
    triggers: triggerCases(),
    rearm: rearmCases(),
    manual: manualCases(),
    prompt: promptCases(),
    verdict: verdictCases(),
    parseBlocker: parseBlockerCases(),
    mainRed: mainRedCases(),
    due: dueCases(),
  };
}

if (import.meta.main) {
  writeFileSync(FIXTURE, JSON.stringify(record(), null, 2) + "\n");
}
