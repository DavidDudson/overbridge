import { describe, expect, test } from "bun:test";
import type { PrRow } from "../src/pr-rows";
import { defaultReviewEnvConfig as defaults } from "../src/project-config";
import { refreshPrompt, reviewKey, reviewPlan, reviewTick, reviewWsName, type ReviewDeps } from "../src/review-env";
import { ReviewStatus, type State } from "../src/state";

const defaultReviewEnvConfig = () => ({ ...defaults(), enabled: true });

const row = (n: number, over: Partial<PrRow> = {}): PrRow => ({ repo: "acme/app", number: n, title: `pr ${n}`, url: `https://github.com/acme/app/pull/${n}`, author: "bob", draft: false, updatedAt: "2026-01-01T00:00:00Z", head: `h${n}`, group: "direct", ...over });

const env = (n: number, status: ReviewStatus, head = `h${n}`): State["workspaces"][string] => ({ created: "x", repos: {}, review: { slug: "acme/app", pr: n, status, head, since: "x" } });

const state = (workspaces: State["workspaces"] = {}, extra: Partial<State> = {}): State => ({ version: 1, workspaces, ...extra });
const repoOf = (slug: string) => (slug === "acme/app" ? "app" : undefined);
const plan = (rows: PrRow[], s: State = state(), config = defaultReviewEnvConfig(), complete = true) => reviewPlan({ rows, complete, state: s, config, repoOf });

describe("reviewPlan", () => {
  test("opens one environment per new direct request, named for repo and number", () => {
    expect(plan([row(1), row(2)]).open.map((o) => o.ws)).toEqual(["review-app-1", "review-app-2"]);
    expect(reviewWsName("app", 7)).toBe("review-app-7");
  });

  test("skips drafts, team requests, unknown repos and dismissed requests", () => {
    const s = state({}, { reviewDismissed: [reviewKey("acme/app", 4)] });
    const rows = [row(1, { draft: true }), row(2, { group: "team" }), row(3, { repo: "other/x" }), row(4)];
    expect(plan(rows, s).open).toEqual([]);
  });

  test("opens a team request only when include-teams is on", () => {
    const cfg = { ...defaultReviewEnvConfig(), includeTeams: true };
    expect(plan([row(2, { group: "team" })], state(), cfg).open).toHaveLength(1);
  });

  test("does nothing when disabled", () => {
    expect(plan([row(1)], state(), { ...defaultReviewEnvConfig(), enabled: false })).toEqual({ open: [], refresh: [], finish: [] });
  });

  test("caps open environments at max-active; done ones do not count", () => {
    const s = state({ "review-app-1": env(1, ReviewStatus.Ready), "review-app-2": env(2, ReviewStatus.Posted) });
    const cfg = { ...defaultReviewEnvConfig(), maxActive: 2 };
    expect(plan([row(1), row(2), row(3), row(4)], s, cfg).open.map((o) => o.row.number)).toEqual([3]);
  });

  test("never reopens a PR that already has an environment", () => {
    expect(plan([row(1)], state({ "review-app-1": env(1, ReviewStatus.Preparing) })).open).toEqual([]);
  });

  test("refreshes a ready environment whose PR head moved, not one still preparing", () => {
    const s = state({ "review-app-1": env(1, ReviewStatus.Ready, "old"), "review-app-2": env(2, ReviewStatus.Preparing, "old") });
    expect(plan([row(1), row(2)], s).refresh.map((r) => r.ws)).toEqual(["review-app-1"]);
  });

  test("finishes a posted environment once the request is gone, only from a complete list", () => {
    const s = state({ "review-app-1": env(1, ReviewStatus.Posted), "review-app-2": env(2, ReviewStatus.Ready) });
    expect(plan([], s).finish).toEqual(["review-app-1"]);
    expect(plan([], s, defaultReviewEnvConfig(), false).finish).toEqual([]);
    expect(plan([row(1)], s).finish).toEqual([]);
  });
});

describe("reviewTick", () => {
  const deps = (s: State, rows: PrRow[] | undefined, calls: string[]): ReviewDeps => ({
    config: defaultReviewEnvConfig,
    state: () => s,
    rows: () => (rows ? { rows, complete: true } : undefined),
    repoOf,
    open: (o, prompt) => {
      if (o.row.number === 9) throw new Error("boom");
      calls.push(`open ${o.ws} ${prompt.includes(o.row.url)}`);
    },
    tell: (ws, p) => calls.push(`tell ${ws} ${p === refreshPrompt("h1new", 1)}`),
    remove: (ws) => (calls.push(`remove ${ws}`), undefined),
    update: (fn) => fn(s),
    focused: () => undefined,
    log: () => {},
  });

  test("a refresh tells the agent to fetch the PR ref, which also works for forks", () => {
    expect(refreshPrompt("abcdef123456", 7)).toContain("git fetch origin pull/7/head");
  });

  test("never removes the tab in view, and a refused removal is not counted", () => {
    const s = state({ "review-app-5": env(5, ReviewStatus.Approved), "review-app-6": env(6, ReviewStatus.Posted) });
    const calls: string[] = [];
    const base = deps(s, [], calls);
    expect(reviewTick({ ...base, focused: () => "review-app-5", remove: (ws) => (ws === "review-app-6" ? "has unpushed work" : undefined) }).removed).toEqual([]);
  });

  test("an unreadable list changes nothing", () => {
    const calls: string[] = [];
    expect(reviewTick(deps(state(), undefined, calls)).opened).toEqual([]);
    expect(calls).toEqual([]);
  });

  test("opens, refreshes and removes, and one failed open does not stop the rest", () => {
    const s = state({ "review-app-1": env(1, ReviewStatus.Ready, "old"), "review-app-5": env(5, ReviewStatus.Approved) });
    const calls: string[] = [];
    const report = reviewTick(deps(s, [row(1, { head: "h1new" }), row(9), row(2)], calls));
    expect(report.opened).toEqual(["review-app-2"]);
    expect(report.failed.map((f) => f.ws)).toEqual(["review-app-9"]);
    expect(report.refreshed).toEqual(["review-app-1"]);
    expect(report.removed).toEqual(["review-app-5"]);
    expect(s.workspaces["review-app-1"]!.review).toMatchObject({ status: ReviewStatus.Preparing, head: "h1new" });
    expect(calls).toEqual(["open review-app-2 true", "tell review-app-1 true", "remove review-app-5"]);
  });
});
