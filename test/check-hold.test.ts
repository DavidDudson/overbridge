import { describe, expect, test } from "bun:test";
import { awaitHolder, HOLD_ENV, holderArgv, holderEnv, holderFor, parseHold } from "../src/check-hold";
import { type Clock, type Ticket } from "../src/check-tickets";

const who = { ws: "ENG-1", repo: "app", command: "vue-tsc --noEmit" };

const ticket = (over: Partial<Ticket> = {}): Ticket => ({ pid: 100, ...who, queuedAtMs: 1_000, hold: { stamp: "tree-a", passDir: "" }, ...over });

function fakeClock(startMs = 0) {
  let now = startMs;

  const clock: Clock = {
    now: () => now,
    sleep: async (ms) => {
      now += ms;
    },
  };

  return { clock, at: () => now };
}

describe("parseHold", () => {
  test("reads the hold a give-up hands its holder", () => {
    expect(parseHold(JSON.stringify({ queuedAtMs: 5, stamp: "t", passDir: "apps/portal" }))).toEqual({ queuedAtMs: 5, stamp: "t", passDir: "apps/portal" });
  });

  test.each([undefined, "", "not json", "{}", JSON.stringify({ queuedAtMs: "5", stamp: "t", passDir: "" }), JSON.stringify({ queuedAtMs: 5, stamp: 1, passDir: "" })])("%p is no hold", (raw) => {
    expect(parseHold(raw)).toBeUndefined();
  });
});

describe("holderFor", () => {
  test("finds the detached run of the same check on the same tree and folder", () => {
    const mine = ticket();
    expect(holderFor([ticket({ pid: 1, hold: undefined }), mine], who, "tree-a", "")).toBe(mine);
  });

  test("another tree, folder, command, repo or workspace is another check", () => {
    const live = [ticket()];
    expect(holderFor(live, who, "tree-b", "")).toBeUndefined();
    expect(holderFor(live, who, "tree-a", "apps/cma")).toBeUndefined();
    expect(holderFor(live, { ...who, command: "eslint ." }, "tree-a", "")).toBeUndefined();
    expect(holderFor(live, { ...who, repo: "lib" }, "tree-a", "")).toBeUndefined();
    expect(holderFor(live, { ...who, ws: "ENG-2" }, "tree-a", "")).toBeUndefined();
  });

  test("a plain queued check of the same command is not a holder", () => {
    expect(holderFor([ticket({ hold: undefined })], who, "tree-a", "")).toBeUndefined();
  });
});

describe("holder launch", () => {
  const hold = { queuedAtMs: 7, stamp: "tree-a", passDir: "" };

  test("runs the same check in the same repo and workspace, working its limit out again", () => {
    expect(holderArgv(["ob"], { repo: "app", ws: "ENG-1", cmd: ["vue-tsc", "--noEmit"], cwd: "/w", fresh: false, force: false, hold })).toEqual(["ob", "check", "app", "--ws", "ENG-1", "--", "vue-tsc", "--noEmit"]);
  });

  test("passes on a lower limit the caller asked for", () => {
    expect(holderArgv(["ob"], { repo: "app", ws: "ENG-1", cmd: ["true"], cwd: "/w", timeoutSeconds: 60, fresh: false, force: false, hold })).toEqual(["ob", "check", "app", "--ws", "ENG-1", "--timeout-seconds", "60", "--", "true"]);
  });

  test("passes --fresh on, so the holder does not replay the failure the agent asked to rerun", () => {
    expect(holderArgv(["ob"], { repo: "app", ws: "ENG-1", cmd: ["true"], cwd: "/w", fresh: true, force: false, hold })).toContain("--fresh");
  });

  test("passes --force on, so a forced check is run again rather than replayed", () => {
    expect(holderArgv(["ob"], { repo: "app", ws: "ENG-1", cmd: ["true"], cwd: "/w", fresh: false, force: true, hold })).toContain("--force");
  });

  test("drops CLAUDECODE, so the holder waits its full wait-seconds, and carries the hold", () => {
    const env = holderEnv({ CLAUDECODE: "1", PATH: "/bin" }, hold);
    expect("CLAUDECODE" in env).toBe(false);
    expect(env.PATH).toBe("/bin");
    expect(parseHold(env[HOLD_ENV])).toEqual(hold);
  });
});

describe("awaitHolder", () => {
  test("ends once the holder's process has exited, after it recorded the result", async () => {
    const f = fakeClock();
    const alive = (pid: number) => pid === 100 && f.at() < 3_000;
    expect(await awaitHolder(ticket(), 60_000, alive, f.clock)).toBe(true);
    expect(f.at()).toBe(3_000);
  });

  test("gives up at the deadline while the holder still runs", async () => {
    const f = fakeClock();
    expect(await awaitHolder(ticket(), 5_000, () => true, f.clock)).toBe(false);
    expect(f.at()).toBe(5_000);
  });
});
