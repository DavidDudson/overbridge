/**
 * Records the TypeScript removal rules (`src/merge-sweep.ts`, `src/auto-remove.ts`, `src/review-env.ts`) as golden fixtures for the
 * Rust port (`crates/ob-sweep`): what the merged-PR sweep does with a workspace, which claims count, what the reaper removes and
 * remembers across polls, and which review environments open, refresh and finish.
 * Run: `bun tools/record-sweep-fixtures.ts`. The Rust tests read `proto/fixtures/sweep/cases.json`;
 * `test/sweep-fixtures.test.ts` fails when it no longer matches what this code records.
 */
import { writeFileSync } from "node:fs";
import { join } from "node:path";
import { ORCHESTRATION_TABS, RETIRED_TABS } from "../src/orchestration";
import { createReaper, type ReapCandidate, type ReapDeps } from "../src/auto-remove";
import { everyClaimHasPr, REMOVE_RETRY_MAX_MS, REMOVE_RETRY_MS, singleClaim, type VerdictInput, verdictFor } from "../src/merge-sweep";
import type { PrRow } from "../src/pr-rows";
import { defaultReviewEnvConfig, type ReviewEnvConfig } from "../src/project-config";
import { refreshPrompt, reviewKey, reviewPlan, reviewPrompt, reviewTick, type ReviewDeps } from "../src/review-env";
import { REMOVING_GRACE_MS, ReviewStatus, type State, type WorkspaceState } from "../src/state";

export const FIXTURE = join(import.meta.dir, "../proto/fixtures/sweep/cases.json");

const NOW = Date.parse("2026-12-15T10:30:15Z");

const iso = (ms: number) => new Date(ms).toISOString();

const workspace = (over: Partial<WorkspaceState> = {}): WorkspaceState => ({ created: "now", repos: { app: { branch: "feat/1", pr: 1 } }, ...over });

const failed = (agoMs: number, failures?: number): Partial<WorkspaceState> => {
  const base: Partial<WorkspaceState> = { removeError: "boom", removeErrorAt: iso(NOW - agoMs) };

  if (failures !== undefined) base.removeFailures = failures;

  return base;
};

interface VerdictCase {
  name: string;
  ws?: string;
  workspace?: WorkspaceState;
  merged?: boolean;
  clean?: boolean;
  openProposals?: number;
}

const verdictTable: VerdictCase[] = [
  { name: "a merged, clean workspace goes" },
  { name: "an unmerged one is kept", merged: false },
  { name: "unsaved work is marked", clean: false },
  { name: "a released repo is no second claim", workspace: workspace({ repos: { app: { branch: "feat/1", pr: 1 }, lib: {} } }) },
  { name: "no claim at all is kept", workspace: workspace({ repos: {} }) },
  { name: "two claims are kept", workspace: workspace({ repos: { app: { branch: "feat/1", pr: 1 }, lib: { branch: "feat/2", pr: 2 } } }) },
  { name: "open proposals keep it", openProposals: 1 },
  { name: "an orchestration tab is kept", ws: "@root" },
  { name: "unmerged unsaved is kept, not marked", merged: false, clean: false },
  { name: "a failure just now holds", workspace: workspace(failed(1000)) },
  { name: "the first window, one ms short", workspace: workspace(failed(REMOVE_RETRY_MS - 1, 1)) },
  { name: "the first window, exactly", workspace: workspace(failed(REMOVE_RETRY_MS, 1)) },
  { name: "two failures double it", workspace: workspace(failed(REMOVE_RETRY_MS, 2)) },
  { name: "two failures, the doubled window", workspace: workspace(failed(2 * REMOVE_RETRY_MS, 2)) },
  { name: "an unset count is one failure", workspace: workspace(failed(REMOVE_RETRY_MS - 1)) },
  { name: "the cap, one ms short", workspace: workspace(failed(REMOVE_RETRY_MAX_MS - 1, 50)) },
  { name: "the cap, exactly", workspace: workspace(failed(REMOVE_RETRY_MAX_MS, 50)) },
  { name: "an old error is retried", workspace: workspace(failed(REMOVE_RETRY_MS + 1)) },
  { name: "an error with no time never holds", workspace: workspace({ removeError: "boom" }) },
  { name: "an unreadable error time never holds", workspace: workspace({ removeError: "boom", removeErrorAt: "soon" }) },
];

const verdictCases = () =>
  verdictTable.map((c) => {
    const input = { ws: c.ws ?? "w1", workspace: c.workspace ?? workspace(), merged: c.merged ?? true, clean: c.clean ?? true, now: NOW, openProposals: c.openProposals ?? 0 };
    const v: VerdictInput = { ws: input.ws, workspace: input.workspace, cache: input.merged ? { merged: { app: "abc" } } : {}, clean: () => input.clean, now: NOW, openProposals: input.openProposals };

    return { name: c.name, input, verdict: verdictFor(v) };
  });

const claimTable = {
  none: {},
  "a branch with no PR": { a: { branch: "x" } },
  "one claim has no PR": { a: { branch: "x", pr: 1 }, b: { branch: "y" } },
  "one claim with a PR": { a: { branch: "x", pr: 1 } },
  "a released repo is ignored": { a: { branch: "x", pr: 1 }, b: {} },
  "two claims": { a: { branch: "x", pr: 1 }, b: { branch: "y", pr: 2 } },
  "an empty branch is no claim": { a: { branch: "x", pr: 1 }, b: { branch: "" } },
} satisfies Record<string, WorkspaceState["repos"]>;

const claimCases = () => Object.entries(claimTable).map(([name, repos]) => ({ name, repos, every: everyClaimHasPr({ created: "now", repos }), single: singleClaim({ created: "now", repos }) }));

interface ReapScript {
  name: string;
  ended: string[];
  dirty?: string[];
  proposals?: Record<string, number>;
  /** Step to what fails: `ended`, `git` or `remove` per workspace. */
  throws?: Record<string, "ended" | "git" | "remove">;
  steps: { nowMs: number; candidates: ReapCandidate[]; dirty?: string[]; throws?: Record<string, "ended" | "git" | "remove"> }[];
}

const T0 = 1_000_000;
const tab = (name: string, over: Partial<ReapCandidate> = {}): ReapCandidate => ({ tab: name, ...over });

const reapTable: ReapScript[] = [
  { name: "proposals keep an ended workspace", ended: ["a", "b"], proposals: { a: 1 }, steps: [{ nowMs: T0, candidates: [tab("a"), tab("b")] }] },
  { name: "clean ones go, dirty ones are unsaved", ended: ["a", "b"], dirty: ["b"], steps: [{ nowMs: T0, candidates: [tab("a"), tab("b"), tab("c")] }] },
  { name: "an orchestration tab and a failed or unreadable card are never touched", ended: ["@root", "a"], steps: [{ nowMs: T0, candidates: [tab("@root"), tab("a", { error: "pre-remove hook failed" }), tab("b", { fault: "top cache: got null" })] }] },
  { name: "an admin workspace is never removed", ended: ["adm"], steps: [{ nowMs: T0, candidates: [tab("adm", { admin: true })] }] },
  {
    name: "git is checked once per window, then removed once pushed",
    ended: ["b"],
    dirty: ["b"],
    steps: [
      { nowMs: T0, candidates: [tab("b")] },
      { nowMs: T0, candidates: [tab("b")], dirty: [] },
      { nowMs: T0 + 9_999, candidates: [tab("b")] },
      { nowMs: T0 + 10_000, candidates: [tab("b")] },
    ],
  },
  { name: "a throwing git check marks that workspace only", ended: ["a", "b", "c"], dirty: ["c"], throws: { a: "git" }, steps: [{ nowMs: T0, candidates: [tab("a"), tab("b"), tab("c")] }] },
  { name: "a throwing ended check marks that workspace only", ended: ["a", "b"], throws: { b: "ended" }, steps: [{ nowMs: T0, candidates: [tab("a"), tab("b")] }] },
  { name: "a throwing removal marks that workspace only", ended: ["a", "b"], throws: { a: "remove" }, steps: [{ nowMs: T0, candidates: [tab("a"), tab("b")] }] },
  {
    name: "a fault is held for the window, then retried",
    ended: ["a"],
    throws: { a: "remove" },
    steps: [
      { nowMs: T0, candidates: [tab("a")] },
      { nowMs: T0 + 1, candidates: [tab("a")], throws: {} },
      { nowMs: T0 + 10_000, candidates: [tab("a")] },
    ],
  },
  {
    name: "a fault is forgotten once the workspace leaves the list",
    ended: ["a"],
    throws: { a: "remove" },
    steps: [
      { nowMs: T0, candidates: [tab("a")] },
      { nowMs: T0 + 1, candidates: [], throws: {} },
      { nowMs: T0 + 2, candidates: [tab("a")] },
    ],
  },
];

const reapCases = () =>
  reapTable.map((script) => {
    let dirty = new Set(script.dirty ?? []);
    let throws = script.throws ?? {};
    const removed: string[] = [];
    const gitChecks: string[] = [];
    let nowMs = 0;

    const boom = (ws: string, what: string) => {
      if (throws[ws] === what) throw new Error(`${what} failed for ${ws}`);
    };

    const deps: ReapDeps = {
      endedForGood: (ws) => (boom(ws, "ended"), script.ended.includes(ws)),
      gitClean: (ws) => (gitChecks.push(ws), boom(ws, "git"), !dirty.has(ws)),
      remove: (ws) => (boom(ws, "remove"), removed.push(ws), undefined),
      now: () => nowMs,
      openProposals: (ws) => script.proposals?.[ws] ?? 0,
    };

    const reap = createReaper(deps);

    const steps = script.steps.map((s) => {
      if (s.dirty) dirty = new Set(s.dirty);

      if (s.throws) throws = s.throws;
      nowMs = s.nowMs;
      removed.length = 0;
      gitChecks.length = 0;
      const r = reap(s.candidates);

      return { removed: [...removed], gitChecks: [...gitChecks], unsaved: [...r.unsaved], faults: Object.fromEntries(r.faults) };
    });

    const { name, ended, proposals } = script;

    return { name, script: { ended, dirty: script.dirty ?? [], proposals: proposals ?? {}, throws: script.throws ?? {}, steps: script.steps }, steps };
  });

// SAFETY: the base row lists every required field of PrRow
const row = (n: number, over: Partial<PrRow> = {}): PrRow => ({ repo: "acme/app", number: n, title: `pr ${n}`, url: `https://github.com/acme/app/pull/${n}`, author: "bob", draft: false, updatedAt: "2026-01-01T00:00:00Z", head: `h${n}`, group: "direct", ...over }) as PrRow;

const env = (n: number, status: ReviewStatus, head = `h${n}`, over: Partial<WorkspaceState> = {}): WorkspaceState => ({ created: "x", repos: {}, review: { slug: "acme/app", pr: n, status, head, since: "x" }, ...over });

const state = (workspaces: State["workspaces"] = {}, extra: Partial<State> = {}): State => ({ version: 1, workspaces, ...extra });

const config = (over: Partial<ReviewEnvConfig> = {}): ReviewEnvConfig => ({ ...defaultReviewEnvConfig(), enabled: true, ...over });

const repoOf = (slug: string) => (slug === "acme/app" ? "app" : undefined);

interface PlanCase {
  name: string;
  rows: PrRow[];
  complete?: boolean;
  state?: State;
  config?: ReviewEnvConfig;
}

const planTable: PlanCase[] = [
  { name: "one environment per new direct request", rows: [row(1), row(2)] },
  { name: "drafts, team requests, unknown repos and dismissed requests are skipped", rows: [row(1, { draft: true }), row(2, { group: "team" }), row(3, { repo: "other/x" }), row(4)], state: state({}, { reviewDismissed: [reviewKey("acme/app", 4)] }) },
  { name: "a team request opens with include-teams", rows: [row(2, { group: "team" })], config: config({ includeTeams: true }) },
  { name: "a request with no group is direct", rows: [row(2, { group: undefined })] },
  { name: "disabled does nothing", rows: [row(1)], config: config({ enabled: false }) },
  { name: "the cap counts open environments, not done ones", rows: [row(1), row(2), row(3), row(4)], state: state({ "review-app-1": env(1, ReviewStatus.Ready), "review-app-2": env(2, ReviewStatus.Posted) }), config: config({ maxActive: 2 }) },
  { name: "a PR with an environment is not reopened", rows: [row(1)], state: state({ "review-app-1": env(1, ReviewStatus.Preparing) }) },
  { name: "a name already taken is not opened over", rows: [row(1)], state: state({ "review-app-1": { created: "x", repos: {} } }) },
  { name: "an environment key matches without case", rows: [row(1, { repo: "Acme/App" })], state: state({ "review-app-1": env(1, ReviewStatus.Ready) }) },
  { name: "a ready environment whose head moved refreshes, a preparing one does not", rows: [row(1), row(2)], state: state({ "review-app-1": env(1, ReviewStatus.Ready, "old"), "review-app-2": env(2, ReviewStatus.Preparing, "old") }) },
  { name: "a missing head on either side never refreshes", rows: [row(1, { head: undefined }), row(2)], state: state({ "review-app-1": env(1, ReviewStatus.Ready, "old"), "review-app-2": { ...env(2, ReviewStatus.Ready), review: { slug: "acme/app", pr: 2, status: ReviewStatus.Ready, since: "x" } } }) },
  { name: "an iceboxed environment is not live", rows: [row(1, { head: "new" })], state: state({ "review-app-1": env(1, ReviewStatus.Ready, "old", { iceboxed: { since: "x" } }) }) },
  { name: "a posted environment finishes once the request is gone", rows: [], state: state({ "review-app-1": env(1, ReviewStatus.Posted), "review-app-2": env(2, ReviewStatus.Ready), "review-app-3": env(3, ReviewStatus.Approved) }) },
  { name: "an incomplete list finishes nothing", rows: [], complete: false, state: state({ "review-app-1": env(1, ReviewStatus.Posted) }) },
  { name: "a still-requested environment is not finished", rows: [row(1)], state: state({ "review-app-1": env(1, ReviewStatus.Posted) }) },
];

const planCases = () =>
  planTable.map((c) => {
    const input = { rows: c.rows, complete: c.complete ?? true, state: c.state ?? state(), config: c.config ?? config() };

    return { name: c.name, input, plan: reviewPlan({ ...input, repoOf }) };
  });

interface TickCase {
  name: string;
  state: State;
  rows: { rows: PrRow[]; complete: boolean } | null;
  config?: ReviewEnvConfig;
  focused?: string;
  /** A workspace name suffix whose removal is refused. */
  refuse?: string;
  failOpen?: number[];
}

const tickTable: TickCase[] = [
  { name: "the tab in view is not removed and a refusal is not counted", state: state({ "review-app-5": env(5, ReviewStatus.Approved), "review-app-6": env(6, ReviewStatus.Posted) }), rows: { rows: [], complete: true }, focused: "review-app-5", refuse: "6" },
  { name: "an unreadable list changes nothing", state: state(), rows: null },
  { name: "a disabled tick changes nothing", state: state(), rows: { rows: [row(1)], complete: true }, config: config({ enabled: false }) },
  { name: "opens, refreshes and removes; one failed open does not stop the rest", state: state({ "review-app-1": env(1, ReviewStatus.Ready, "old"), "review-app-5": env(5, ReviewStatus.Approved) }), rows: { rows: [row(1, { head: "h1new" }), row(9), row(2)], complete: true }, failOpen: [9] },
];

const tickCases = () =>
  tickTable.map((c) => {
    const calls: string[] = [];
    const log: string[] = [];
    const s = structuredClone(c.state);
    const cfg = c.config ?? config();

    const deps: ReviewDeps = {
      config: () => cfg,
      state: () => s,
      rows: () => c.rows ?? undefined,
      repoOf,
      open: (o, prompt) => {
        if (c.failOpen?.includes(o.row.number)) throw new Error("boom");
        calls.push(`open ${o.ws} ${prompt === reviewPrompt(o.row)}`);
      },
      tell: (ws, p) => calls.push(`tell ${ws} ${p === refreshPrompt(c.rows?.rows.find((r) => `review-app-${r.number}` === ws)?.head ?? "", Number(ws.split("-").at(-1)))}`),
      remove: (ws) => (calls.push(`remove ${ws}`), c.refuse && ws.endsWith(c.refuse) ? "has unpushed work" : undefined),
      update: (fn) => {
        const before = structuredClone(s);
        fn(s);

        for (const [ws, w] of Object.entries(s.workspaces)) {
          if (w.review && JSON.stringify(w.review) !== JSON.stringify(before.workspaces[ws]?.review)) calls.push(`preparing ${ws} ${w.review.head}`);
        }
      },
      focused: () => c.focused,
      log: (line) => log.push(line),
    };

    const report = reviewTick(deps);

    return { name: c.name, input: { state: c.state, rows: c.rows, config: cfg, focused: c.focused ?? null, refuse: c.refuse ?? null, failOpen: c.failOpen ?? [] }, report, calls, log };
  });

const promptCases = () => [
  { kind: "review", input: { url: "https://github.com/acme/app/pull/3" }, prompt: reviewPrompt(row(3)) },
  { kind: "refresh", input: { head: "abcdef123456", pr: 7 }, prompt: refreshPrompt("abcdef123456", 7) },
  { kind: "refresh", input: { head: "abc", pr: 1 }, prompt: refreshPrompt("abc", 1) },
];

export function record() {
  return {
    verdict: verdictCases(),
    claims: claimCases(),
    reap: reapCases(),
    plan: planCases(),
    tick: tickCases(),
    prompt: promptCases(),
    tabs: { orchestration: ORCHESTRATION_TABS.map((t) => t.tab), retired: [...RETIRED_TABS], removingGraceMs: REMOVING_GRACE_MS },
  };
}

if (import.meta.main) {
  writeFileSync(FIXTURE, JSON.stringify(record(), null, 2) + "\n");
}
