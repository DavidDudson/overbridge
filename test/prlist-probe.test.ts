import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { appendFileSync, existsSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { combinedSignature, MAX_PAGE_SIZE, PAGE_HEADROOM, pageSizeFor, parseProbe, probeCommand, readProbe } from "../src/prlist-probe";
import { DEFAULT_POLL_SECONDS, emptyNotifState, judgeNotifs, MAX_POLL_SECONDS, notifCommand, NOTIFS_PER_PAGE, probeNotifs, isQuiet, watchedKeys } from "../src/notif-probe";
import { readNotifState } from "../src/notif-state";
import { FULL_MAX_AGE_MS, keepRows, NOTIF_RETRY_MS, refreshPrList } from "../src/prlist-refresh";
import { readPrList } from "../src/prlist-data";
import type { RunResult } from "../src/util";

const URL_A = "https://github.com/o/r/pull/1";
const URL_B = "https://github.com/o/r/pull/2";
const T1 = "2026-11-11T00:00:00Z";
const T2 = "2026-11-12T00:00:00Z";

const ok = (stdout: string): RunResult => ({ ok: true, code: 0, stdout, stderr: "" });

const probeNode = (url: string, updatedAt: string, state?: string) => ({ url, updatedAt, commits: { nodes: [{ commit: { statusCheckRollup: state ? { state } : null } }] } });

const reply = (nodes: unknown[]) => JSON.stringify({ data: { search: { nodes } } });

describe("probe", () => {
  test("the probe asks for 100 PRs with no review threads or comments", () => {
    const cmd = probeCommand("is:pr author:@me").join(" ");
    expect(cmd).toContain(`first:${MAX_PAGE_SIZE}`);
    expect(cmd).not.toContain("reviewThreads");
    expect(cmd).not.toContain("comments");
    expect(cmd).toContain("q=is:pr author:@me");
  });

  test("the signature changes with the set, an update or the CI rollup, not with the order", () => {
    const base = parseProbe(reply([probeNode(URL_A, T1, "PENDING"), probeNode(URL_B, T1)]));
    expect(base.count).toBe(2);
    expect(parseProbe(reply([probeNode(URL_B, T1), probeNode(URL_A, T1, "PENDING")])).signature).toBe(base.signature);
    expect(parseProbe(reply([probeNode(URL_A, T1, "SUCCESS"), probeNode(URL_B, T1)])).signature).not.toBe(base.signature);
    expect(parseProbe(reply([probeNode(URL_A, T2, "PENDING"), probeNode(URL_B, T1)])).signature).not.toBe(base.signature);
    expect(parseProbe(reply([probeNode(URL_A, T1, "PENDING")])).signature).not.toBe(base.signature);
  });

  test("a node with no URL is not counted", () => {
    expect(parseProbe(reply([{}, null, probeNode(URL_A, T1)])).count).toBe(1);
  });

  test("a reply with no search is the whole call failing, worded from GitHub's error", () => {
    expect(() => parseProbe("nope")).toThrow("GitHub reply was not JSON");
    expect(() => parseProbe(JSON.stringify({ errors: [{ message: "bad query" }] }))).toThrow("bad query");
    expect(() => parseProbe("{}")).toThrow("GitHub reply had no search results");
  });

  test("readProbe names gh's message, or the exit code with none, and reads a partial reply", () => {
    expect(() => readProbe("q", () => ({ ok: false, code: 1, stdout: "", stderr: "API rate limit exceeded\nmore" }))).toThrow("gh api graphql failed: API rate limit exceeded");
    expect(() => readProbe("q", () => ({ ok: false, code: 4, stdout: "", stderr: "" }))).toThrow("exit 4");
    expect(() => readProbe("q", () => ok("{}"))).toThrow("no search results");
    expect(readProbe("q", () => ({ ok: false, code: 1, stdout: reply([probeNode(URL_A, T1)]), stderr: "partial" })).count).toBe(1);
  });

  test("the full read asks for the probe's count plus headroom, at least one and at most a page", () => {
    expect(pageSizeFor(0)).toBe(PAGE_HEADROOM);
    expect(pageSizeFor(22)).toBe(22 + PAGE_HEADROOM);
    expect(pageSizeFor(500)).toBe(MAX_PAGE_SIZE);
    expect(combinedSignature([{ signature: "a", count: 1 }, { signature: "b", count: 1 }])).not.toBe(combinedSignature([{ signature: "ab", count: 1 }]));
  });
});

const http = (status: number, headers: Record<string, string>, body = "") =>
  ({ ok: status < 400, code: 0, stdout: `HTTP/2.0 ${status} X\n${Object.entries(headers).map(([k, v]) => `${k}: ${v}`).join("\n")}\n\n${body}`, stderr: "" }) satisfies RunResult;

const notif = (url: string, at: string) => ({ updated_at: at, subject: { url }, repository: { full_name: "o/r" } });

describe("notification probe", () => {
  const watched = watchedKeys([URL_A]);
  const state = { ...emptyNotifState(), etag: '"e1"', lastModified: "Mon, 01 Jan 2026 00:00:00 GMT" };

  test("sends the stored validators", () => {
    const cmd = notifCommand(state).join(" ");
    expect(cmd).toContain('If-None-Match: "e1"');
    expect(cmd).toContain("If-Modified-Since: Mon, 01 Jan 2026");
    expect(notifCommand(emptyNotifState()).join(" ")).not.toContain("-H");
  });

  test("a 304 is unchanged and waits out X-Poll-Interval", () => {
    const v = judgeNotifs(http(304, { "x-poll-interval": "90" }), state, watched, 1_000);
    expect(v).toMatchObject({ kind: "unchanged", state: { nextAt: 91_000, etag: '"e1"' } });
  });

  test("the poll interval is capped, and defaults when absent", () => {
    expect(judgeNotifs(http(304, { "x-poll-interval": "99999" }), state, watched, 0)).toMatchObject({ state: { nextAt: MAX_POLL_SECONDS * 1000 } });
    expect(judgeNotifs(http(304, {}), state, watched, 0)).toMatchObject({ state: { nextAt: DEFAULT_POLL_SECONDS * 1000 } });
  });

  test("a notification for a watched PR is a change, once", () => {
    const body = JSON.stringify([notif("https://api.github.com/repos/o/r/pulls/1", T1)]);
    const v = judgeNotifs(http(200, { etag: '"e2"' }, body), state, watched, 0);
    expect(v).toMatchObject({ kind: "changed", prs: ["o/r#1"], state: { etag: '"e2"', seen: { "o/r#1": T1 } } });

    // the same notification again (the feed's validators moved when it was read) is not new
    const after = v.kind === "changed" ? v.state : state;
    expect(judgeNotifs(http(200, { etag: '"e3"' }, body), after, watched, 0).kind).toBe("unchanged");
    expect(judgeNotifs(http(200, {}, JSON.stringify([notif("https://api.github.com/repos/o/r/pulls/1", T2)])), after, watched, 0).kind).toBe("changed");
  });

  test("notifications for other PRs, issues and repos are quiet", () => {
    const body = JSON.stringify([notif("https://api.github.com/repos/o/r/pulls/9", T1), notif("https://api.github.com/repos/o/r/issues/1", T1)]);
    expect(judgeNotifs(http(200, { etag: '"e2"' }, body), state, watched, 0)).toMatchObject({ kind: "unchanged", state: { etag: '"e2"' } });
  });

  test("a full page may hide more, so it is a change", () => {
    const body = JSON.stringify(Array.from({ length: NOTIFS_PER_PAGE }, (_, i) => notif(`https://api.github.com/repos/x/y/pulls/${i + 10}`, T1)));
    expect(judgeNotifs(http(200, {}, body), state, watched, 0).kind).toBe("changed");
  });

  test("failures, odd statuses and bad bodies are unusable, never thrown", () => {
    expect(judgeNotifs({ ok: false, code: 1, stdout: "", stderr: "rate limit exceeded" }, state, watched, 0)).toEqual({ kind: "unusable", reason: "rate limit exceeded" });
    expect(judgeNotifs(http(403, {}), state, watched, 0)).toEqual({ kind: "unusable", reason: "HTTP 403" });
    expect(judgeNotifs(http(200, {}, "nope"), state, watched, 0).kind).toBe("unusable");
    expect(judgeNotifs(http(200, {}, "{}"), state, watched, 0).kind).toBe("unusable");
    expect(probeNotifs(state, watched, () => { throw new Error("boom"); }, 0)).toEqual({ kind: "unusable", reason: "boom" });
  });

  test("no call is made before nextAt", () => {
    let calls = 0;

    const runner = () => {
      calls++;

      return http(304, {});
    };

    const v = probeNotifs({ ...state, nextAt: 5_000 }, watched, runner, 4_999);
    expect(v.kind).toBe("unchanged");
    expect(calls).toBe(0);
  });

  test("a quiet feed stands in for the probe only while a real probe is recent", () => {
    const v = { kind: "unchanged", state } as const;
    expect(isQuiet(v, { ...state, realAt: 1_000 }, 2_000, 60_000)).toBe(true);
    expect(isQuiet(v, { ...state, realAt: 1_000 }, 61_000, 60_000)).toBe(false);
  });
});

let tmp: string;
const hintsFile = () => join(tmp, ".overbridge", "watch-hints.jsonl");
const savedRoot = process.env.OVERBRIDGE_ROOT;

/** A fresh `OVERBRIDGE_ROOT` for each test of the calling describe. */
function useRefreshRoot() {
  beforeEach(() => {
    tmp = mkdtempSync(join(tmpdir(), "overbridge-prlist-"));
    process.env.OVERBRIDGE_ROOT = tmp;
    mkdirSync(join(tmp, ".overbridge"), { recursive: true });
  });

  afterEach(() => {
    if (savedRoot === undefined) delete process.env.OVERBRIDGE_ROOT;
    else process.env.OVERBRIDGE_ROOT = savedRoot;
    rmSync(tmp, { recursive: true, force: true });
  });
}

const fullNode = { ...probeNode(URL_A, T1, "SUCCESS"), number: 1, title: "Fix", isDraft: false, repository: { nameWithOwner: "o/r" }, author: { login: "me" } };

let feedCalls: string[] = [];
let feed = (_cmd: string[]): RunResult => ({ ok: false, code: 1, stdout: "", stderr: "gh: not available" });


/** A runner that answers the probe and the full read, recording which ran. */
function github(nodes: () => (typeof fullNode & { reviewRequests?: { nodes: never[] } })[]) {
  const calls: string[] = [];

  const runner = (cmd: string[]): RunResult => {
    const query = cmd.find((a) => a.startsWith("query=")) ?? "";

    // the conditional notifications read: not a GraphQL call, and answered per test through `feed`
    if (cmd.includes("--include")) {
      feedCalls.push(cmd.join(" "));

      return feed(cmd);
    }

    if (cmd.includes("user")) {
      calls.push("user");

      return ok("me\n");
    }

    // @prs reads in two steps: a search for ids, then the details by id
    if (query.includes("nodes(ids")) {
      calls.push("detail");

      return ok(JSON.stringify({ data: { nodes: nodes() } }));
    }

    if (query.includes("recent:")) {
      calls.push(`full ${/first:(\d+)/.exec(query)?.[1]}`);

      return ok(reply(nodes().map((n, i) => ({ id: `PR_${i}`, ...n }))));
    }

    calls.push(query.includes("reviewThreads") || query.includes("reviewRequests") ? `full ${/first: ?(\d+)/.exec(query)?.[1]}` : "probe");

    return ok(reply(nodes()));
  };

  return { runner, calls };
}

/** Resets the notification feed double for each test of the calling describe. */
function useFeedDouble() {
  beforeEach(() => {
    feedCalls = [];
    feed = () => ({ ok: false, code: 1, stdout: "", stderr: "gh: not available" });
  });
}

describe("refreshPrList", () => {
  useRefreshRoot();
  useFeedDouble();

  test("an unchanged probe keeps the rows and skips the full read until they are old", async () => {
    const { runner, calls } = github(() => [fullNode]);
    const first = await refreshPrList("prs", 1_000, runner);
    expect(calls).toEqual(["probe", `full ${1 + PAGE_HEADROOM}`, "detail"]);
    expect(first.rows.map((r) => r.url)).toEqual([URL_A]);

    const kept = await refreshPrList("prs", 61_000, runner);
    expect(calls).toEqual(["probe", `full ${1 + PAGE_HEADROOM}`, "detail", "probe"]);
    expect(kept).toMatchObject({ at: 61_000, fullAt: 1_000 });
    expect(readPrList("prs").rows).toHaveLength(1);

    await refreshPrList("prs", 1_000 + FULL_MAX_AGE_MS, runner);
    expect(calls.at(-1)).toBe("detail");
  });

  test("the reviews list keeps the login it searched for, so a pane reads it without asking gh; @prs has none", async () => {
    const { runner } = github(() => [fullNode]);
    expect(await refreshPrList("reviews", 1_000, runner)).toMatchObject({ login: "me" });
    expect(readPrList("reviews").login).toBe("me");
    expect((await refreshPrList("reviews", 2_000, runner)).login).toBe("me");
    expect((await refreshPrList("reviews", 3_000, () => ({ ok: false, code: 1, stdout: "", stderr: "offline" }))).login).toBe("me");
    expect((await refreshPrList("prs", 4_000, runner)).login).toBeUndefined();
  });

  test("a changed probe, a forced refresh, or a failed last read reads in full", async () => {
    let updated = T1;
    const { runner, calls } = github(() => [{ ...fullNode, updatedAt: updated }]);
    await refreshPrList("prs", 1_000, runner);
    updated = T2;
    await refreshPrList("prs", 2_000, runner);
    expect(calls.filter((c) => c.startsWith("full"))).toHaveLength(2);
    await refreshPrList("prs", 3_000, runner, { force: true });
    expect(calls.filter((c) => c.startsWith("full"))).toHaveLength(3);

    const failed = await refreshPrList("prs", 4_000, () => ({ ok: false, code: 1, stdout: "", stderr: "offline" }));
    expect(failed).toMatchObject({ error: "gh api graphql failed: offline", rows: [{ url: URL_A }] });
    expect(keepRows(failed, failed.signature ?? "", 4_001)).toBe(false);
    await refreshPrList("prs", 5_000, runner);
    expect(calls.at(-1)).toBe("detail");
    expect(readPrList("prs").error).toBeUndefined();
  });

  test("reviews probe each owner with the signed-in login and size each full search", async () => {
    writeFileSync(join(tmp, "config.yml"), "github-orgs: [o, p]\n");
    const { runner, calls } = github(() => [{ ...fullNode, reviewRequests: { nodes: [] } }]);
    const cache = await refreshPrList("reviews", 1_000, runner);
    expect(calls).toEqual(["user", "probe", "probe", `full ${1 + PAGE_HEADROOM}`, `full ${1 + PAGE_HEADROOM}`]);
    expect(cache.rows).toHaveLength(1);
  });

  test("a PR waiting only on its repo's gates reads as passing, and the kept rows follow a config change", async () => {
    writeFileSync(join(tmp, "config.yml"), "owners: { o: { ci: { gates: [\"^policy-bot\"] } } }\n");
    const contexts = { nodes: [{ __typename: "StatusContext", context: "policy-bot: main", state: "PENDING" }, { __typename: "CheckRun", name: "build", status: "COMPLETED", conclusion: "SUCCESS" }] };
    const gated = { ...fullNode, commits: { nodes: [{ commit: { statusCheckRollup: { state: "PENDING", contexts } } }] } };
    const { runner } = github(() => [gated]);

    expect((await refreshPrList("prs", 1_000, runner)).rows[0]).toMatchObject({ ci: "success", gated: true, pending: ["policy-bot: main"] });

    writeFileSync(join(tmp, "config.yml"), "");
    const kept = await refreshPrList("prs", 2_000, runner);

    expect(kept.fullAt).toBe(1_000);
    expect(kept.rows[0]!.ci).toBe("pending");
  });
});

describe("refreshPrList with the notification feed", () => {
  useRefreshRoot();
  useFeedDouble();

  test("a quiet notification feed skips the GraphQL probe until the reconcile cap", async () => {
    const { runner, calls } = github(() => [fullNode]);
    await refreshPrList("prs", 1_000, runner);
    feed = () => http(304, { "x-poll-interval": "60" });

    const kept = await refreshPrList("prs", 70_000, runner);
    expect(calls).toEqual(["probe", `full ${1 + PAGE_HEADROOM}`, "detail"]);
    expect(kept).toMatchObject({ at: 70_000, fullAt: 1_000 });
    expect(feedCalls).toHaveLength(1);

    // inside the feed's poll interval it is not asked again either
    await refreshPrList("prs", 100_000, runner);
    expect(feedCalls).toHaveLength(1);
    await refreshPrList("prs", 140_000, runner);
    expect(feedCalls).toHaveLength(2);
    expect(calls).toHaveLength(3);

    // past the 5 minute reconcile cap a real probe runs again
    await refreshPrList("prs", 1_000 + 6 * 60_000, runner);
    expect(calls.at(-1)).toBe("probe");
  });

  test("a notification for a listed PR forces the full read; a forced refresh and a failure skip the feed", async () => {
    const { runner, calls } = github(() => [fullNode]);
    await refreshPrList("prs", 1_000, runner);
    feed = () => http(200, { etag: '"n"' }, JSON.stringify([notif("https://api.github.com/repos/o/r/pulls/1", T2)]));
    await refreshPrList("prs", 70_000, runner);
    expect(calls.filter((c) => c.startsWith("full"))).toHaveLength(2);

    feedCalls = [];
    await refreshPrList("prs", 80_000, runner, { force: true });
    expect(feedCalls).toEqual([]);

    // a failing feed (rate limit, offline) falls back to the old probe and keeps the rows
    feed = () => ({ ok: false, code: 1, stdout: "", stderr: "API rate limit exceeded" });
    const n = calls.length;
    const cache = await refreshPrList("prs", 200_000, runner);
    expect(calls.slice(n)).toEqual(["probe"]);
    expect(cache.error).toBeUndefined();
  });

  test("a failing feed backs off for ten minutes while the old probe keeps running", async () => {
    const { runner, calls } = github(() => [fullNode]);
    await refreshPrList("prs", 1_000, runner);
    feed = () => ({ ok: false, code: 1, stdout: "", stderr: "Resource not accessible" });
    await refreshPrList("prs", 200_000, runner);
    await refreshPrList("prs", 300_000, runner);
    expect(feedCalls).toHaveLength(1);
    expect(calls.filter((c) => c === "probe")).toHaveLength(3);
    await refreshPrList("prs", 200_000 + NOTIF_RETRY_MS, runner);
    expect(feedCalls).toHaveLength(2);
  });

  test("a read that fails after a notification leaves it unhandled", async () => {
    const { runner } = github(() => [fullNode]);
    await refreshPrList("prs", 1_000, runner);
    feed = () => http(200, { etag: '"n"' }, JSON.stringify([notif("https://api.github.com/repos/o/r/pulls/1", T2)]));
    const failing = (cmd: string[]): RunResult => (cmd.includes("--include") ? feed(cmd) : { ok: false, code: 1, stdout: "", stderr: "offline" });
    expect((await refreshPrList("prs", 70_000, failing)).error).toBeDefined();
    expect(readNotifState().seen).toEqual({});
    // the failed read forces the next one in full without asking the feed; the one after still finds the notification
    await refreshPrList("prs", 140_000, runner);
    expect(readNotifState().seen).toEqual({});
    await refreshPrList("prs", 210_000, runner);
    expect(readNotifState().seen).toEqual({ "o/r#1": T2 });
  });
});

describe("refreshPrList with a corrupt state, hints and other hosts", () => {
  useRefreshRoot();
  useFeedDouble();

  test("PRs the feed cannot match (another host) and conditional-poll: false skip the feed", async () => {
    const { runner } = github(() => [{ ...fullNode, url: "https://ghe.example.com/o/r/pull/1" }]);
    await refreshPrList("prs", 1_000, runner);
    await refreshPrList("prs", 70_000, runner);
    expect(feedCalls).toEqual([]);

    writeFileSync(join(tmp, "config.yml"), "watch: { conditional-poll: false }\n");
    const other = github(() => [fullNode]);
    await refreshPrList("prs", 80_000, other.runner);
    await refreshPrList("prs", 150_000, other.runner);
    expect(feedCalls).toEqual([]);
  });

  test("a corrupt state file starts over", () => {
    writeFileSync(join(tmp, ".overbridge", "notif-probe.json"), "{not json");
    expect(readNotifState()).toEqual(emptyNotifState());
    writeFileSync(join(tmp, ".overbridge", "notif-probe.json"), JSON.stringify({ etag: 5, seen: { a: "x", b: 2 }, nextAt: "soon" }));
    expect(readNotifState()).toEqual({ ...emptyNotifState(), seen: { a: "x" } });
  });

  test("a failed read keeps the hints for the next one", async () => {
    writeFileSync(join(tmp, "config.yml"), "watch: { webhooks: { enabled: true } }\n");
    const { runner } = github(() => [fullNode]);
    await refreshPrList("prs", 1_000, runner);
    appendFileSync(hintsFile(), JSON.stringify({ repo: "o/r", numbers: [1], event: "check_run", delivery: "d", at: 2_000 }) + "\n");
    const offline = (cmd: string[]): RunResult => (cmd.includes("--include") ? feed(cmd) : { ok: false, code: 1, stdout: "", stderr: "offline" });
    expect((await refreshPrList("prs", 3_000, offline)).error).toBeDefined();

    const again = github(() => [fullNode]);
    await refreshPrList("prs", 4_000, again.runner);
    expect(again.calls.filter((c) => c.startsWith("full"))).toHaveLength(1);
  });

  test("a webhook hint forces the full read past a quiet feed and is taken once", async () => {
    writeFileSync(join(tmp, "config.yml"), "watch: { webhooks: { enabled: true } }\n");
    const { runner, calls } = github(() => [fullNode]);
    await refreshPrList("prs", 1_000, runner);
    feed = () => http(304, {});
    appendFileSync(hintsFile(), JSON.stringify({ repo: "o/r", numbers: [1], event: "check_run", delivery: "d", at: 2_000 }) + "\n");
    await refreshPrList("prs", 3_000, runner);
    expect(calls.filter((c) => c.startsWith("full"))).toHaveLength(2);
    expect(existsSync(hintsFile())).toBe(false);

    const n = calls.length;
    await refreshPrList("prs", 4_000, runner);
    expect(calls.slice(n)).toEqual([]);
  });

  test("reviews never use the feed", async () => {
    const { runner } = github(() => [{ ...fullNode, reviewRequests: { nodes: [] } }]);
    await refreshPrList("reviews", 1_000, runner);
    await refreshPrList("reviews", 2_000, runner);
    expect(feedCalls).toEqual([]);
  });
});

