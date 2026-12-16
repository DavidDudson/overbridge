import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { existsSync, mkdtempSync, rmSync, utimesSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { TIMED_OUT_CODE } from "../src/bounded";
import { type DecorInput, type DecorRecord, type InputFile, inputKey } from "../src/decorators";
import {
  claimRun,
  configuredDecorators,
  type DecorateDeps,
  decorateTick,
  listDecorators,
  lockDir,
  type Ran,
  readRecord,
  refreshDecorators,
  releaseRun,
  resetDecoratorsCache,
  type RunDeps,
  runDecorator,
  writeRecord,
} from "../src/decorators-run";
import type { DecoratorSpec } from "../src/project-config";

const spec = (id: string, extra: Partial<DecoratorSpec> = {}): DecoratorSpec => ({ id, run: "x", timeoutSeconds: 10, refreshSeconds: 60, ...extra });
const input: DecorInput = { workspaces: [{ name: "ENG-1", title: "ENG-1: one", repos: [{ repo: "app", branch: "b" }] }] };

let tmp: string;
const savedRoot = process.env.OVERBRIDGE_ROOT;

beforeEach(() => {
  tmp = mkdtempSync(join(tmpdir(), "overbridge-decorators-"));
  process.env.OVERBRIDGE_ROOT = tmp;
  resetDecoratorsCache();
});

afterEach(() => {
  savedRoot === undefined ? delete process.env.OVERBRIDGE_ROOT : (process.env.OVERBRIDGE_ROOT = savedRoot);
  rmSync(tmp, { recursive: true, force: true });
  resetDecoratorsCache();
});

describe("decorateTick", () => {
  const fake = (records: Record<string, DecorRecord>, now = 1_000_000) => {
    const started: string[] = [];
    const claimed: string[] = [];

    const deps: DecorateDeps = {
      read: (id) => records[id],
      claim: (s) => {
        claimed.push(s.id);

        return s.id !== "held";
      },
      start: (s, key, given) => {
        expect(key).toBe(inputKey(given));
        started.push(s.id);
      },
      now: () => now,
    };

    return { deps, started, claimed };
  };

  test("starts each due decorator whose lock it wins, and returns every record as it is", () => {
    const fresh: DecorRecord = { key: inputKey(input), at: 1_000_000 - 1_000, rows: { "ENG-1": { sort: 1 } } };
    const { deps, started, claimed } = fake({ fresh });
    const records = decorateTick([spec("new"), spec("fresh"), spec("held")], input, deps);
    expect(started).toEqual(["new"]);
    expect(claimed).toEqual(["new", "held"]);
    expect(records.get("fresh")).toBe(fresh);
    expect(records.get("new")).toBeUndefined();
  });

  test("a change of input reruns it, but not within the gap since its last start", () => {
    const old: DecorRecord = { key: "before", at: 1_000_000 - 10_000, rows: {} };
    const run = fake({ old });
    expect(decorateTick([spec("old")], input, run.deps).get("old")).toBe(old);
    expect(run.started).toEqual(["old"]);
    const soon = fake({ old: { ...old, at: 1_000_000 - 1_000 } });
    decorateTick([spec("old")], input, soon.deps);
    expect(soon.started).toEqual([]);
  });
});

describe("the run lock", () => {
  test("one claim wins until released; a lock older than the run could last is taken over", () => {
    const s = spec("oli");
    expect(claimRun(s, Date.now())).toBe(true);
    expect(claimRun(s, Date.now())).toBe(false);
    releaseRun("oli");
    expect(claimRun(s, Date.now())).toBe(true);
    const old = (Date.now() - 10 * 60_000) / 1000;
    utimesSync(lockDir("oli"), old, old);
    expect(claimRun(s, Date.now())).toBe(true);
    expect(existsSync(lockDir("oli"))).toBe(true);
  });
});

describe("runDecorator", () => {
  const given: InputFile = { key: "k1", input };

  const deps = (ran: Ran | Error, last?: DecorRecord) => {
    const written: Record<string, DecorRecord> = {};
    const released: string[] = [];
    const stdins: string[] = [];

    const d: RunDeps = {
      specs: () => [spec("oli")],
      readInput: (id) => (id === "oli" ? given : undefined),
      read: () => last,
      write: (id, r) => {
        written[id] = r;
      },
      exec: (_s, stdin) => {
        stdins.push(stdin);

        return ran instanceof Error ? Promise.reject(ran) : Promise.resolve(ran);
      },
      release: (id) => released.push(id),
      now: () => 42,
    };

    return { d, written, released, stdins };
  };

  test("a run that works records its rows under the input's key, and releases the lock", async () => {
    const t = deps({ code: 0, stdout: JSON.stringify({ "ENG-1": { badges: [{ text: "✎ note", color: "yellow" }] } }), stderr: "" });
    expect(await runDecorator("oli", t.d)).toBe(0);
    expect(t.written.oli).toEqual({ key: "k1", at: 42, rows: { "ENG-1": { badges: [{ text: "✎ note", color: "yellow" }] } } });
    expect(JSON.parse(t.stdins[0]!)).toEqual(input);
    expect(t.released).toEqual(["oli"]);
  });

  test("a failed, timed-out or unreadable run keeps the last good rows and says why", async () => {
    const last: DecorRecord = { key: "k0", at: 1, rows: { "ENG-1": { sort: 3 } } };

    for (const [ran, why] of [
      [{ code: 2, stdout: "", stderr: "boom\nmore" }, "exited 2: boom"],
      [{ code: TIMED_OUT_CODE, stdout: "", stderr: "" }, "timed out after 10s"],
      [{ code: 0, stdout: "{nope", stderr: "" }, "printed something that is not JSON"],
      [new Error("ENOENT"), "could not run: ENOENT"],
    ] as const) {
      const t = deps(ran, last);
      expect(await runDecorator("oli", t.d)).toBe(1);
      expect(t.written.oli).toEqual({ key: "k1", at: 42, rows: last.rows, error: why });
      expect(t.released).toEqual(["oli"]);
    }
  });

  test("an unknown decorator or a missing input runs nothing, and still releases the lock", async () => {
    const t = deps({ code: 0, stdout: "{}", stderr: "" });
    expect(await runDecorator("gone", t.d)).toBe(1);
    t.d.readInput = () => undefined;
    expect(await runDecorator("oli", t.d)).toBe(1);
    expect(t.stdins).toEqual([]);
    expect(t.released).toEqual(["gone", "oli"]);
  });
});

describe("records, refresh and ls", () => {
  test("a record written is read back; refresh asks for a run and keeps the rows shown", () => {
    writeRecord("oli", { key: "k", at: 5, rows: { w: { sort: 1 } } });
    expect(readRecord("oli")).toEqual({ key: "k", at: 5, rows: { w: { sort: 1 } } });
    expect(refreshDecorators(undefined, [spec("oli"), spec("other")])).toEqual(["oli: runs on the next sidebar poll", "other: runs on the next sidebar poll"]);
    expect(readRecord("oli")).toEqual({ key: "k", at: 0, rows: { w: { sort: 1 } } });
    expect(readRecord("other")).toBeUndefined();
    expect(() => refreshDecorators("gone", [spec("oli")])).toThrow("no decorator 'gone'");
  });

  test("ls says when each ran, how many rows it gave and why it failed", () => {
    const records = new Map<string, DecorRecord>([
      ["a", { key: "k", at: 10_000, rows: { w: {} }, error: "timed out after 10s" }],
      ["b", { key: "k", at: 0, rows: {} }],
    ]);

    expect(listDecorators([spec("a"), spec("b"), spec("c")], (id) => records.get(id), 40_000)).toEqual(["a  ran 30s ago  1 row  error: timed out after 10s", "b  refresh asked  0 rows", "c  never ran"]);
  });
});

describe("configuredDecorators", () => {
  test("reads the root config's list, and none from a missing or broken config", () => {
    expect(configuredDecorators()).toEqual([]);
    resetDecoratorsCache();
    writeFileSync(join(tmp, "config.yml"), "decorators:\n  - { id: oli, run: oli decorate }\n");
    expect(configuredDecorators()).toEqual([spec("oli", { run: "oli decorate" })]);
    resetDecoratorsCache();
    writeFileSync(join(tmp, "config.yml"), "decorators: x\n");
    expect(configuredDecorators()).toEqual([]);
  });
});
