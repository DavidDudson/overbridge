import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { commandGroup, type CheckRecord, redactCommand, summarize, summarizeRepos } from "../src/history";
import { pct, percent, WINDOWS } from "../src/history-report";
import { rankedRepos, renderPerf, renderRepos } from "../src/perf-run";
import { serverRefreshPerf } from "../src/server-client";

const strip = (s: string) => s.replace(/\x1b\[[0-9;?]*[a-zA-Z]/g, "");
const run = (over: Partial<CheckRecord>): CheckRecord => ({ kind: "check", at: 10, repo: "app", command: "just check", full: "nix develop --command just check", group: "check", cls: "other", queuedMs: 1000, runMs: 60_000, exit: 0, ...over });

describe("killed runs", () => {
  test("count as runs but not as failures in every check tally", () => {
    const records = [run({ exit: 1 }), run({ exit: 143, killed: true }), run({ exit: 0 })];
    const s = summarize(records);
    const [repo] = summarizeRepos(records);
    expect(s.checks.other?.failed).toBe(1);
    expect(s.groups.check?.failed).toBe(1);
    expect(repo?.failed).toBe(1);
    expect(repo?.groups.check?.failed).toBe(1);
    expect(repo?.count).toBe(3);
  });
});

describe("commandGroup", () => {
  test.each([
    ["just check", "check"],
    ["nix develop --command just lint", "lint"],
    ["FOO=1 just --verbose test", "test"],
    ["bun run lint", "lint"],
    ["bun test", "test"],
    ["pnpm typecheck", "typecheck"],
    ["cargo clippy --all", "cargo clippy"],
    ["tsc --noEmit", "tsc"],
    ["just --justfile ci.just check", "check"],
    ["make -C sub lint", "lint"],
    ["bun x vitest", "vitest"],
    ["bun run --filter web lint", "lint"],
    ["bun run test:unit", "test:unit"],
    ["make -j 4 lint", "lint"],
    ["just -E env check", "check"],
    ["just", "just"],
    ["bun run", "bun run"],
  ])("%s -> %s", (command, group) => expect(commandGroup(command)).toBe(group));
});

describe("redactCommand", () => {
  test("keeps the line, blanks env values and secret flags", () => {
    expect(redactCommand("API_TOKEN=abc just check --token xyz --api-key=k --retries=3")).toBe("API_TOKEN=*** just check --token *** --api-key=*** --retries=3");
  });
  test.each([
    ['curl -H "Authorization: Bearer abc123" https://x', 'curl -H *** https://x'],
    ["curl --url=https://user:pw@host/x", "curl --url=https://***@host/x"],
    ['bash -c "API_TOKEN=abc just check"', 'bash -c "API_TOKEN=*** just check"'],
    ["tool --token 'a b' --keep=1", "tool --token *** --keep=1"],
    ["tool -u me:pw run", "tool -u *** run"],
    ["tool --header=X-Key:abc go", "tool --header=*** go"],
    ["tool --password --verbose", "tool --password --verbose"],
    ["call Bearer abc.def", "call Bearer ***"],
    ["curl https://x/?api_key=abc&y=1", "curl https://x/?api_key=***&y=1"],
    ["curl -uuser:pw x", "curl -u*** x"],
    ["curl -Hx-token:abc x", "curl -H*** x"],
  ])("%s", (input, out) => expect(redactCommand(input)).toBe(out));
  test("a huge argument is cut before the patterns run", () => {
    const started = performance.now();
    redactCommand("a".repeat(200_000));
    expect(performance.now() - started).toBeLessThan(200);
  });
  test("caps the length", () => {
    expect(redactCommand("x ".repeat(400)).length).toBe(500);
  });
});

describe("exact percentages", () => {
  test("one decimal", () => {
    expect(percent(1, 3)).toBe(33.3);
    expect(pct(124, 1000)).toBe("12.4%");
    expect(pct(0, 0)).toBe("0.0%");
  });
});

describe("repo summaries", () => {
  const records = [run({}), run({ at: 20, runMs: 30_000, exit: 1 }), run({ at: 30, group: "lint", command: "just lint", full: "just lint", runMs: 10_000 }), run({ repo: "lib", runMs: 5000 })];
  test("sum check runs by repo and group, from every workspace", () => {
    const [app, lib] = summarizeRepos(records);
    expect(app).toMatchObject({ repo: "app", count: 3, ms: 100_000, failed: 1 });
    expect(app!.groups.check).toMatchObject({ count: 2, ms: 90_000, failed: 1, fulls: ["nix develop --command just check"] });
    expect(lib).toMatchObject({ repo: "lib", count: 1 });
  });
  test("an old record with no group counts under its label", () => {
    const old: CheckRecord = { kind: "check", at: 1, repo: "r", command: "bun test", cls: "test", queuedMs: 0, runMs: 5, exit: 0 };
    expect(summarize([old]).groups["bun test"]).toMatchObject({ count: 1, fulls: ["bun test"] });
  });
  test("a group keeps its three newest distinct full commands", () => {
    const fulls = ["a", "b", "a", "c", "d"].map((full, i) => run({ at: i, full }));
    expect(summarizeRepos(fulls)[0]!.groups.check!.fulls).toEqual(["d", "c", "a"]);
  });
  test("renders rows, the groups, the full command, and says so when empty", () => {
    const rows = renderRepos(rankedRepos(summarizeRepos(records)), 0, { offset: 0, height: 20, width: 120, windowLabel: "7d" }).map(strip);
    expect(rows[0]).toContain("Stats by repo · 7d");
    expect(rows.some((r) => r.includes("app") && r.includes("1m40s"))).toBe(true);
    expect(rows.some((r) => r.includes("check 2× 1m30s 90.0%"))).toBe(true);
    expect(rows.some((r) => r.includes("command check: nix develop --command just check") && r.includes("lint: just lint"))).toBe(true);
    expect(rows.length).toBe(20);
    expect(renderRepos([], 0, { offset: 0, height: 12, width: 80, windowLabel: "1h" }).map(strip).join("\n")).toContain("no check runs yet");
  });
  test("the workspace view shows percentages with a decimal", () => {
    const rows = renderPerf([{ ws: "w", summary: summarize(records) }], 0, { offset: 0, height: 20, width: 120, windowLabel: "24h" }).map(strip);
    expect(rows.some((r) => /\d+\.\d%/.test(r))).toBe(true);
  });
});

describe("windows and the cache", () => {
  let dir: string;
  beforeEach(() => {
    dir = mkdtempSync(join(tmpdir(), "ob-perf-"));
  });
  afterEach(() => rmSync(dir, { recursive: true, force: true }));

  test("offers 1h, 24h, 7d and all", () => expect(WINDOWS.map((w) => w.label)).toEqual(["1h", "24h", "7d", "all"]));

  test("with no server, serverRefreshPerf says so and the pane computes itself", async () => {
    expect(await serverRefreshPerf({ sock: join(dir, "none.sock"), start: false })).toBe(false);
  });
});
