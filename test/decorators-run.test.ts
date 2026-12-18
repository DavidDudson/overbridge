import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { existsSync, mkdirSync, mkdtempSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { TIMED_OUT_CODE } from "../src/bounded";
import { type DecorInput, type DecorRecord, type InputFile, inputKey, MIN_RUN_GAP_MS, type Started } from "../src/decorators";
import {
  claimRun,
  configuredDecorators,
  type DecorateDeps,
  decorateList,
  decorateTick,
  decoratorsCommand,
  execDecorator,
  inputFile,
  isStaleLock,
  listDecorators,
  lockDir,
  type Ran,
  readRecord,
  readRefresh,
  readStarted,
  refreshDecorators,
  releaseRun,
  resetDecoratorsCache,
  runArgs,
  type RunDeps,
  runDecorator,
  runName,
  runOptions,
  realRunDeps,
  startRun,
  writeRecord,
} from "../src/decorators-run";
import { metaDir } from "../src/paths";
import type { DecoratorSpec } from "../src/project-config";

const spec = (id: string, extra: Partial<DecoratorSpec> = {}): DecoratorSpec => ({ id, run: "x", timeoutSeconds: 10, refreshSeconds: 60, ...extra });
const input: DecorInput = { workspaces: [{ name: "ENG-1", title: "ENG-1: one", repos: [{ repo: "app", branch: "b" }] }] };
const KEY = inputKey(input);

let tmp: string;
const savedRoot = process.env.OVERBRIDGE_ROOT;

const savedSelf = (saved: string | undefined) => {
  if (saved === undefined) delete process.env.OVERBRIDGE_SELF;
  else process.env.OVERBRIDGE_SELF = saved;
};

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
  const NOW = 1_000_000;

  const fake = (records: Record<string, DecorRecord>, opts: { started?: Record<string, Started>; refresh?: Record<string, number>; startThrows?: string } = {}) => {
    const started: string[] = [];
    const claimed: string[] = [];
    const failed: Array<[string, DecorRecord]> = [];

    const deps: DecorateDeps = {
      read: (id) => records[id],
      started: (id) => opts.started?.[id],
      refreshAt: (id) => opts.refresh?.[id],
      claim: (s) => {
        claimed.push(s.id);

        return s.id === "held" ? undefined : `token-${s.id}`;
      },
      start: (s, key, given, token) => {
        expect(given).toBe(input);
        expect(key).toBe(inputKey(input));
        expect(token).toBe(`token-${s.id}`);

        if (s.id === opts.startThrows) throw new Error("ENOSPC: no space left");
        started.push(s.id);
      },
      failed: (id, _key, record) => failed.push([id, record]),
      now: () => NOW,
    };

    return { deps, started, claimed, failed };
  };

  test("starts each due decorator whose lock it wins, and returns every record as it is", () => {
    const fresh: DecorRecord = { key: KEY, at: NOW - 1_000, rows: { "ENG-1": { sort: 1 } } };
    const { deps, started, claimed } = fake({ fresh });
    const records = decorateTick([spec("new"), spec("fresh"), spec("held")], input, deps);
    expect(started).toEqual(["new"]);
    expect(claimed).toEqual(["new", "held"]);
    expect(records.get("fresh")).toBe(fresh);
    expect(records.get("new")).toBeUndefined();
  });

  test("a change of input reruns it, but not within the gap since its last start", () => {
    const old: DecorRecord = { key: "before", at: NOW - 10_000, rows: {} };
    const run = fake({ old });
    expect(decorateTick([spec("old")], input, run.deps).get("old")).toBe(old);
    expect(run.started).toEqual(["old"]);
    const soon = fake({ old: { ...old, at: NOW - 1_000 } });
    decorateTick([spec("old")], input, soon.deps);
    expect(soon.started).toEqual([]);
  });

  test("the start is stamped at the claim: a run that exited before writing a record is not started again on the next poll", () => {
    // its record is old and from another input, but the claim stamped this input a second ago
    const run = fake({ oli: { key: "before", at: NOW - 600_000, rows: {} } }, { started: { oli: { key: KEY, at: NOW - 1_000 } } });
    decorateTick([spec("oli")], input, run.deps);
    expect(run.claimed).toEqual([]);
    // and once the gap has passed, the same input still waits for its refresh-seconds
    const later = fake({}, { started: { oli: { key: KEY, at: NOW - MIN_RUN_GAP_MS - 1 } } });
    decorateTick([spec("oli")], input, later.deps);
    expect(later.claimed).toEqual([]);
  });

  test("a refresh asked for after the last start runs it on the next poll past the gap, so a refresh during a run is not lost", () => {
    const stamp = { oli: { key: KEY, at: NOW - MIN_RUN_GAP_MS - 1 } };
    const asked = fake({}, { started: stamp, refresh: { oli: NOW - 2_000 } });
    decorateTick([spec("oli")], input, asked.deps);
    expect(asked.started).toEqual(["oli"]);
    const before = fake({}, { started: stamp, refresh: { oli: NOW - 600_000 } });
    decorateTick([spec("oli")], input, before.deps);
    expect(before.started).toEqual([]);
  });

  test("a decorator that cannot start keeps its rows, says why, and the others still run", () => {
    const last: DecorRecord = { key: "before", at: NOW - 600_000, rows: { "ENG-1": { sort: 3 } } };
    const run = fake({ oli: last }, { startThrows: "oli" });
    const records = decorateTick([spec("oli"), spec("next")], input, run.deps);
    expect(records.get("oli")).toEqual({ ...last, error: "could not start: ENOSPC: no space left" });
    expect(run.failed).toEqual([["oli", { ...last, error: "could not start: ENOSPC: no space left" }]]);
    expect(run.started).toEqual(["next"]);
  });
});

describe("the run lock", () => {
  const s = spec("oli");

  test("one claim wins until its token releases it; another token cannot release it", () => {
    const token = claimRun(s, Date.now(), "k");
    expect(token).toBeString();
    expect(claimRun(s, Date.now(), "k")).toBeUndefined();
    releaseRun("oli", "someone else's");
    expect(claimRun(s, Date.now(), "k")).toBeUndefined();
    releaseRun("oli", token!);
    expect(existsSync(lockDir("oli"))).toBe(false);
    expect(claimRun(s, Date.now(), "k")).toBeString();
  });

  test("the claim stamps the start on its input", () => {
    const now = Date.now();
    claimRun(s, now, "k1");
    expect(readStarted("oli")).toEqual({ key: "k1", at: now });
  });

  test("a lock older than the run could last is taken over, and the new holder's lock then holds", () => {
    const old = Date.now() - 10 * 60_000;
    expect(claimRun(s, old, "k")).toBeString();
    const took = claimRun(s, Date.now(), "k");
    expect(took).toBeString();
    expect(claimRun(s, Date.now(), "k")).toBeUndefined();
  });

  test("a lock whose run has gone is taken over at once; one whose run lives, or that has no pid yet, is held until it is old", () => {
    const now = 1_000_000;
    const limit = s.timeoutSeconds * 1000 + 15_000 + 30_000;
    expect(isStaleLock({ token: "t", at: now, pid: 42 }, now, now, s, () => false)).toBe(true);
    expect(isStaleLock({ token: "t", at: now, pid: 42 }, now, now, s, () => true)).toBe(false);
    expect(isStaleLock({ token: "t", at: now }, now, now + limit - 1, s)).toBe(false);
    expect(isStaleLock({ token: "t", at: now }, now, now + limit + 1, s)).toBe(true);
    // no owner file: the directory's age decides; one stamped far ahead (the clock stepped back) is old
    expect(isStaleLock(undefined, now, now + limit + 1, s)).toBe(true);
    expect(isStaleLock({ token: "t", at: now + 2 * limit }, now, now, s)).toBe(true);
  });

  test("a start that fails releases the lock, so the next poll can claim it", () => {
    const token = claimRun(s, Date.now(), "k")!;
    // the input file's place is taken by a folder, so writing it fails before anything spawns
    mkdirSync(inputFile("oli"), { recursive: true });
    expect(() => startRun(s, "k", input, token)).toThrow();
    expect(existsSync(lockDir("oli"))).toBe(false);
  });
});

describe("runDecorator", () => {
  const given: InputFile = { key: "k1", input };

  const deps = (ran: Ran | Error, last?: DecorRecord, holder?: string) => {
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
      claim: () => holder,
      release: (id, token) => released.push(`${id}:${token}`),
      now: () => 42,
    };

    return { d, written, released, stdins };
  };

  test("a run that works records its rows under the input's key, and releases the lock with its token", async () => {
    const t = deps({ code: 0, stdout: JSON.stringify({ "ENG-1": { badges: [{ text: "✎ note", color: "yellow" }] } }), stderr: "" });
    expect(await runDecorator("oli", "t1", t.d)).toBe(0);
    expect(t.written.oli).toEqual({ key: "k1", at: 42, rows: { "ENG-1": { badges: [{ text: "✎ note", color: "yellow" }] } } });
    expect(JSON.parse(t.stdins[0]!)).toEqual(input);
    expect(t.released).toEqual(["oli:t1"]);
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
      expect(await runDecorator("oli", "t1", t.d)).toBe(1);
      expect(t.written.oli).toEqual({ key: "k1", at: 42, rows: last.rows, error: why });
      expect(t.released).toEqual(["oli:t1"]);
    }
  });

  test("an unknown decorator or a missing input runs nothing, and still releases the sidebar's lock", async () => {
    const t = deps({ code: 0, stdout: "{}", stderr: "" });
    expect(await runDecorator("gone", "t1", t.d)).toBe(1);
    t.d.readInput = () => undefined;
    expect(await runDecorator("oli", "t2", t.d)).toBe(1);
    expect(t.stdins).toEqual([]);
    expect(t.released).toEqual(["gone:t1", "oli:t2"]);
  });

  test("a run started by hand claims the lock itself, and refuses while another run holds it", async () => {
    const free = deps({ code: 0, stdout: "{}", stderr: "" }, undefined, "mine");
    expect(await runDecorator("oli", undefined, free.d)).toBe(0);
    expect(free.released).toEqual(["oli:mine"]);
    const held = deps({ code: 0, stdout: "{}", stderr: "" }, undefined, undefined);
    expect(await runDecorator("oli", undefined, held.d)).toBe(1);
    expect(held.stdins).toEqual([]);
    expect(held.released).toEqual([]);
  });
});

describe("execDecorator, for real", () => {
  test("the command gets the input on stdin, the decorator's id and the root, and runs in the folder it is given", async () => {
    const dir = mkdtempSync(join(tmpdir(), "overbridge-decorator-cwd-"));

    try {
      const ran = await execDecorator(spec("oli", { run: 'cat; printf " %s %s " "$OVERBRIDGE_DECORATOR" "$OVERBRIDGE_ROOT"; pwd; echo oops >&2' }), "{}", dir);
      expect(ran.code).toBe(0);
      expect(ran.stdout).toBe(`{} oli ${realpathSync(tmp)} ${realpathSync(dir)}\n`);
      expect(ran.stderr).toBe("oops\n");
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });

  test("a list's run is told which list it decorates; a card's run is told workspaces", async () => {
    const say = spec("oli", { run: 'printf "%s" "$OVERBRIDGE_DECORATOR_LIST"' });
    expect((await execDecorator(say, "{}", tmp, "tickets")).stdout).toBe("tickets");
    expect((await execDecorator(say, "{}", tmp)).stdout).toBe("workspaces");
  });

  test("the time limit stops everything the command started, not only the shell", async () => {
    const started = Date.now();
    const ran = await execDecorator(spec("oli", { run: "sleep 4 | cat; true", timeoutSeconds: 1 }), "");
    expect(ran.code).toBe(TIMED_OUT_CODE);
    expect(Date.now() - started).toBeLessThan(2_500);
  });

  test("a process left running in the background is not waited for", async () => {
    const started = Date.now();
    const ran = await execDecorator(spec("oli", { run: "sleep 3 & echo '{}'" }), "");
    expect(ran.code).toBe(0);
    expect(ran.stdout).toBe("{}\n");
    expect(Date.now() - started).toBeLessThan(2_000);
  });
});

describe("the decorators command", () => {
  test("an id that is not a decorator id never reaches a path: run '../..' deletes nothing", async () => {
    const victim = join(tmp, "victim");
    mkdirSync(join(victim, "yarn.lock"), { recursive: true });
    writeFileSync(join(victim, "yarn.lock", "keep"), "x");

    expect(await decoratorsCommand(["run", "../../victim/yarn"])).toBe(2);
    expect(await decoratorsCommand(["refresh", "a/b"])).toBe(2);
    expect(existsSync(join(victim, "yarn.lock", "keep"))).toBe(true);
    expect(existsSync(join(metaDir(), "decorators"))).toBe(false);
  });
});

describe("records, refresh and ls", () => {
  test("a record written is read back; refresh marks a run as asked for and leaves the rows shown", () => {
    writeRecord("oli", { key: "k", at: 5, rows: { w: { sort: 1 } } });
    expect(readRecord("oli")).toEqual({ key: "k", at: 5, rows: { w: { sort: 1 } } });
    expect(refreshDecorators(undefined, [spec("oli"), spec("other")], 7_000)).toEqual(["oli: runs on the next sidebar poll", "other: runs on the next sidebar poll"]);
    expect(readRefresh("oli")).toBe(7_000);
    expect(readRefresh("other")).toBe(7_000);
    expect(readRecord("oli")).toEqual({ key: "k", at: 5, rows: { w: { sort: 1 } } });
    expect(() => refreshDecorators("gone", [spec("oli")])).toThrow("no decorator 'gone'");
  });

  test("ls says when each ran, how many rows it gave, why it failed, and when a refresh is waiting", () => {
    const records = new Map<string, DecorRecord>([
      ["a", { key: "k", at: 10_000, rows: { w: {} }, error: "timed out after 10s" }],
      ["b", { key: "k", at: 10_000, rows: {} }],
    ]);

    const refresh = new Map([["b", 20_000]]);

    expect(listDecorators([spec("a"), spec("b"), spec("c")], (id) => records.get(id), 40_000, (id) => refresh.get(id))).toEqual([
      "a  ran 30s ago  1 row  error: timed out after 10s",
      "b  refresh asked  0 rows",
      "c  never ran",
    ]);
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

const LIST_NOW = 2_000_000;
const bothLists = { ...spec("re"), lists: ["tickets", "prs"] } as const satisfies DecoratorSpec;

describe("decorators over the Tickets and Pull Requests lists", () => {
  test("a list runs only the decorators that name it, under `<id>@<list>`, and a refresh of the id reaches every list", () => {
    const claimed: string[] = [];
    const started: string[] = [];

    const deps: DecorateDeps = {
      read: () => undefined,
      started: (name) => (name === "re@prs" ? { key: "k", at: LIST_NOW - 10_000 } : undefined),
      refreshAt: (id) => (id === "re" ? LIST_NOW - 1_000 : undefined),
      claim: (_s, _now, _key, name) => {
        claimed.push(name);

        return `t-${name}`;
      },
      start: (s, _key, _input, token, list) => started.push(`${s.id}:${list}:${token}`),
      failed: () => undefined,
      now: () => LIST_NOW,
    };

    const records = decorateList("prs", [spec("cards"), bothLists], { prs: [] }, "k", deps);
    expect([...records.keys()]).toEqual(["re"]);
    expect(claimed).toEqual(["re@prs"]);
    expect(started).toEqual(["re:prs:t-re@prs"]);
    expect(runName("re", "workspaces")).toBe("re");
    expect(runArgs("re", "tickets", "t")).toEqual(["decorators", "run", "re", "--list", "tickets", "--token", "t"]);
    expect(runArgs("re", "workspaces", "t")).toEqual(["decorators", "run", "re", "--token", "t"]);
  });

  test("a list's run reads and writes its own record, and refuses a list its decorator does not name", async () => {
    const written: Record<string, DecorRecord> = {};

    const d: RunDeps = {
      specs: () => [bothLists],
      readInput: (name, list) => (name === "re@tickets" && list === "tickets" ? { key: "k2", input: { tickets: [] } } : undefined),
      read: () => undefined,
      write: (name, r) => {
        written[name] = r;
      },
      exec: (_s, stdin, list) => Promise.resolve({ code: 0, stdout: JSON.stringify({ "ENG-1": { fields: { pr: "#1" } }, list }), stderr: "" }),
      claim: () => "own",
      release: () => undefined,
      now: () => 7,
    };

    expect(await runDecorator("re", undefined, d, "tickets")).toBe(0);
    expect(written["re@tickets"]).toEqual({ key: "k2", at: 7, rows: { "ENG-1": { fields: { pr: "#1" } } } });
    expect(await runDecorator("re", undefined, d, "workspaces")).toBe(1);
    expect(written.re).toBeUndefined();
  });
});

describe("decorators over the lists, records and options", () => {
  test("each list reads its own record and start stamp: one run for prs leaves tickets due, and is not rerun itself", () => {
    const rec: DecorRecord = { key: "k", at: LIST_NOW - 5_000, rows: { u: { badges: [{ text: "prs" }] } } };
    const claimed: string[] = [];

    const deps: DecorateDeps = {
      read: (name) => (name === "re@prs" ? rec : undefined),
      started: (name) => (name === "re@prs" ? { key: "k", at: LIST_NOW - 5_000 } : undefined),
      refreshAt: () => undefined,
      claim: (_s, _now, _key, name) => {
        claimed.push(name);

        return undefined;
      },
      start: () => undefined,
      failed: () => undefined,
      now: () => LIST_NOW,
    };

    expect(decorateList("prs", [bothLists], { prs: [] }, "k", deps).get("re")).toEqual(rec);
    expect(decorateList("tickets", [bothLists], { tickets: [] }, "k", deps).get("re")).toBeUndefined();
    expect(claimed).toEqual(["re@tickets"]);
  });

  test("the input a list's run is handed is the one its start wrote, under the list's own name", () => {
    const saved = process.env.OVERBRIDGE_SELF;
    // the run's command is `true`, so the start spawns nothing that reads or writes
    process.env.OVERBRIDGE_SELF = "true";

    try {
      const token = claimRun(bothLists, LIST_NOW, "k3", { name: "re@tickets" })!;
      const rows = { tickets: [{ key: "ENG-1", title: "one" }] };
      startRun(bothLists, "k3", rows, token, { list: "tickets" });
      expect(existsSync(inputFile("re@tickets"))).toBe(true);
      expect(existsSync(inputFile("re"))).toBe(false);
      expect(realRunDeps().readInput("re@tickets", "tickets")).toEqual({ key: "k3", input: rows });
    } finally {
      savedSelf(saved);
    }
  });

  test("run's options: --list and --token in either order, each once; anything else is no run", () => {
    expect(runOptions([])).toEqual({ list: "workspaces" });
    expect(runOptions(["--token", "t", "--list", "prs"])).toEqual({ list: "prs", token: "t" });
    expect(runOptions(["--list", "board"])).toBeUndefined();
    expect(runOptions(["--list", "prs", "--list", "tickets"])).toBeUndefined();
    expect(runOptions(["--token"])).toBeUndefined();
  });

  test("ls lists each list a decorator runs for", () => {
    const records = new Map([["re@prs", { key: "k", at: LIST_NOW - 3_000, rows: { u: {} } }]]);
    expect(listDecorators([bothLists], (name) => records.get(name), LIST_NOW, () => undefined)).toEqual(["re@tickets  never ran", "re@prs  ran 3s ago  1 row"]);
  });
});
