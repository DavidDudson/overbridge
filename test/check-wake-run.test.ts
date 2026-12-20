import { describe, expect, test } from "bun:test";
import { EMPTY_INBOX, type InboxFile, markRead } from "../src/inbox";
import { addWake, EMPTY_WAKE, settleWake, type WakeCheck, type WakeFile, WakeOutcome } from "../src/check-wake";
import { GIVE_UP_AFTER_MS, GIVE_UP_ATTEMPTS, type WakeDeps, wakeTick } from "../src/check-wake-run";
import { defaultCheckWake } from "../src/project-config";
import { IceboxReason, type State } from "../src/state";
import type { AgentState } from "../src/agent-state";
import type { WorkspaceState } from "../src/state";

const CREATED = "2026-01-01T00:00:00.000Z";

const stateOf = (workspaces: Record<string, Omit<WorkspaceState, "created">>): State => ({
  version: 1,
  workspaces: Object.fromEntries(Object.entries(workspaces).map(([name, w]) => [name, { ...w, created: CREATED }])),
});

const lint: WakeCheck = { repo: "app", command: "nx run a:lint", stamp: "t1", passDir: "" };
const pending = addWake(EMPTY_WAKE, "b1", lint, 0);
const done = settleWake(pending, lint, { exit: 0, outcome: WakeOutcome.Passed, tail: "", endedAtMs: 1 });

interface Fake {
  deps: WakeDeps;
  files: Map<string, WakeFile>;
  delivered: string[];
  thawed: string[];
  iceboxed: string[];
  inbox: () => InboxFile;
}

function fake(o: { file: WakeFile; state?: State; agent?: AgentState; atMs?: number; paneOpen?: boolean; focused?: string; inSession?: boolean; live?: boolean; nowMs?: number }): Fake {
  const files = new Map([["ws1", o.file]]);
  let inbox: InboxFile = EMPTY_INBOX;
  const delivered: string[] = [];
  const thawed: string[] = [];
  const iceboxed: string[] = [];

  const deps: WakeDeps = {
    config: defaultCheckWake,
    workspaces: () => [...files.keys()],
    read: (ws) => files.get(ws) ?? EMPTY_WAKE,
    update: (ws, fn) => (files.set(ws, fn(files.get(ws) ?? EMPTY_WAKE)), true),
    drop: (ws) => void files.delete(ws),
    state: () => o.state ?? stateOf({ ws1: { repos: {} } }),
    live: () => o.live ?? true,
    agent: () => ({ state: o.agent ?? "idle", atMs: o.atMs ?? 0 }),
    paneOpen: () => o.paneOpen ?? true,
    focused: () => o.focused,
    inSession: () => o.inSession ?? true,
    report: () => "/tmp/report.txt",
    deliver: async (ws, prompt) => (delivered.push(`${ws}: ${prompt}`), "sent"),
    thaw: (ws, prompt) => void thawed.push(`${ws}: ${prompt}`),
    icebox: async (ws) => void iceboxed.push(ws),
    now: () => o.nowMs ?? 1_000,
    log: () => {},
    inbox: { read: () => inbox, update: (_ws, fn) => ((inbox = fn(inbox)), true) },
  };

  return { deps, files, delivered, thawed, iceboxed, inbox: () => inbox };
}

describe("wakeTick", () => {
  test("types a finished batch into an agent at rest and drops it", async () => {
    const f = fake({ file: done });
    const report = await wakeTick(f.deps);
    expect(report.delivered).toEqual(["ws1"]);
    expect(f.delivered[0]).toContain("1/1 passed");
    expect(f.files.get("ws1")?.batches).toEqual([]);
  });

  test("keeps a finished batch while the agent is mid-turn", async () => {
    const f = fake({ file: done, agent: "busy" });
    expect((await wakeTick(f.deps)).delivered).toEqual([]);
    expect(f.files.get("ws1")?.batches).toHaveLength(1);
  });

  test("thaws a workspace iceboxed for its checks with the results", async () => {
    const f = fake({ file: done, state: stateOf({ ws1: { repos: {}, iceboxed: { since: "x", reason: IceboxReason.CheckWait } } }) });
    expect((await wakeTick(f.deps)).thawed).toEqual(["ws1"]);
    expect(f.thawed[0]).toContain("1/1 passed");
  });

  test("keeps the results of a workspace iceboxed for its checks while no multiplexer can open its tab", async () => {
    const f = fake({ file: done, inSession: false, state: stateOf({ ws1: { repos: {}, iceboxed: { since: "x", reason: IceboxReason.CheckWait } } }) });
    expect((await wakeTick(f.deps)).thawed).toEqual([]);
    expect(f.thawed).toEqual([]);
    expect(f.files.get("ws1")?.batches).toHaveLength(1);
  });

  test("leaves a workspace iceboxed for another reason alone", async () => {
    const f = fake({ file: done, state: stateOf({ ws1: { repos: {}, iceboxed: { since: "x", reason: IceboxReason.Frozen } } }) });
    const report = await wakeTick(f.deps);
    expect([...report.delivered, ...report.thawed, ...report.iceboxed]).toEqual([]);
  });

  test("iceboxes a resting workspace that only waits on checks, unless it is in view", async () => {
    const idleMs = defaultCheckWake().iceboxAfterMinutes * 60_000;
    expect((await wakeTick(fake({ file: pending, atMs: 0, nowMs: idleMs }).deps)).iceboxed).toEqual(["ws1"]);
    expect((await wakeTick(fake({ file: pending, atMs: 0, nowMs: idleMs, focused: "ws1" }).deps)).iceboxed).toEqual([]);
  });

  test("drops the wakes of a workspace that is gone", async () => {
    const f = fake({ file: pending, state: stateOf({}) });
    await wakeTick(f.deps);
    expect(f.files.has("ws1")).toBe(false);
  });

});

describe("wakeTick, delivery failures", () => {
  const refuse = (f: Fake, onTry: () => void = () => {}) => {
    f.deps.deliver = () => {
      onTry();
      throw new Error("tmux refused");
    };
  };

  test("a refused delivery keeps the batch and the event for the next tick", async () => {
    const f = fake({ file: done });
    refuse(f);

    await expect(wakeTick(f.deps)).resolves.toMatchObject({ delivered: [] });
    expect(f.files.get("ws1")?.batches).toHaveLength(1);
    expect(f.inbox().events).toHaveLength(1);
    expect(f.inbox().events[0]?.readAtMs).toBeUndefined();
  });

  test("a delivered batch is read in the inbox, so a second tick sends nothing", async () => {
    const f = fake({ file: done });
    await wakeTick(f.deps);

    expect(f.inbox().events.map((e) => e.readAtMs !== undefined)).toEqual([true]);
    expect(f.inbox().events[0]?.category).toBe("check-result");
  });

  test("the backoff lives in the inbox, so ticks that share nothing in memory still back off", async () => {
    let nowMs = 1_000;
    let attempts = 0;
    const logs: string[] = [];
    const f = fake({ file: done });
    f.deps.now = () => nowMs;
    f.deps.log = (line) => void logs.push(line);
    refuse(f, () => attempts++);

    await wakeTick(f.deps);
    await wakeTick(f.deps);
    expect(attempts).toBe(1);

    nowMs += 30_000;
    await wakeTick(f.deps);
    expect(attempts).toBe(2);

    nowMs += 30_000;
    await wakeTick(f.deps);
    expect(attempts).toBe(2);
  });

  test("a refusal streak ends when the agent is busy again, so the next delivery is tried at once", async () => {
    let attempts = 0;
    const f = fake({ file: done });
    refuse(f, () => attempts++);
    await wakeTick(f.deps);

    f.deps.agent = () => ({ state: "busy", atMs: 0 });
    await wakeTick(f.deps);
    f.deps.agent = () => ({ state: "idle", atMs: 0 });
    await wakeTick(f.deps);

    expect(attempts).toBe(2);
  });

});

describe("wakeTick, giving up", () => {
  const refuse = (f: Fake, onTry: () => void = () => {}) => {
    f.deps.deliver = () => {
      onTry();
      throw new Error("tmux refused");
    };
  };

  test("typing stops after the give-up count: the wake entry ends, the event stays unread and a line says so", async () => {
    let nowMs = 1_000;
    let attempts = 0;
    const logs: string[] = [];
    const f = fake({ file: done });
    f.deps.log = (line) => void logs.push(line);
    f.deps.now = () => nowMs;
    refuse(f, () => attempts++);

    for (let i = 0; i < GIVE_UP_ATTEMPTS + 4; i++) {
      await wakeTick(f.deps);
      nowMs = f.inbox().events[0]?.retryAtMs ?? nowMs;
    }

    expect(attempts).toBe(GIVE_UP_ATTEMPTS);
    expect(f.files.get("ws1")?.batches ?? []).toEqual([]);
    expect(f.inbox().events).toHaveLength(1);
    expect(f.inbox().events[0]?.readAtMs).toBeUndefined();
    expect(f.inbox().events[0]?.attempts).toBe(GIVE_UP_ATTEMPTS);
    expect(logs.filter((l) => l.includes("gave up typing"))).toHaveLength(1);
  });

  test("typing stops once the batch is an hour old, however few the refusals", async () => {
    let nowMs = 1_000;
    const f = fake({ file: done });
    f.deps.now = () => nowMs;
    refuse(f);

    await wakeTick(f.deps);
    nowMs += GIVE_UP_AFTER_MS;
    await wakeTick(f.deps);
    nowMs += 15 * 60_000;
    await wakeTick(f.deps);

    expect(f.files.get("ws1")?.batches ?? []).toEqual([]);
    expect(f.inbox().events[0]?.gaveUpAtMs).toBeDefined();
  });

  test("a result the agent read through the inbox meanwhile is not typed again", async () => {
    let nowMs = 1_000;
    const f = fake({ file: done });
    f.deps.now = () => nowMs;
    refuse(f);
    await wakeTick(f.deps);

    f.deps.inbox.update("ws1", (file) => markRead(file, file.events.map((e) => e.id), nowMs));
    f.deps.deliver = async (ws, prompt) => (f.delivered.push(`${ws}: ${prompt}`), "sent");
    nowMs += 15 * 60_000;
    await wakeTick(f.deps);

    expect(f.delivered).toEqual([]);
    expect(f.files.get("ws1")?.batches ?? []).toEqual([]);
  });

  test("a locked inbox types nothing and keeps the wake entry for the next tick", async () => {
    const f = fake({ file: done });
    let typed = 0;
    f.deps.inbox.update = () => false;
    refuse(f, () => typed++);
    await wakeTick(f.deps);

    expect(typed).toBe(0);
    expect(f.files.get("ws1")?.batches).toHaveLength(1);
  });

  test("an agent with no readable state still gets its results", async () => {
    const f = fake({ file: done });
    f.deps.agent = () => ({ state: undefined, atMs: undefined });

    expect((await wakeTick(f.deps)).delivered).toEqual(["ws1"]);
  });

  test("does nothing when check-wake is off", async () => {
    const f = fake({ file: done });
    f.deps.config = () => ({ ...defaultCheckWake(), enabled: false });
    expect((await wakeTick(f.deps)).delivered).toEqual([]);
  });

  test("a workspace that is gone drops its wakes and says what it dropped", async () => {
    const logs: string[] = [];
    const f = fake({ file: pending, state: stateOf({}) });
    f.deps.log = (line) => void logs.push(line);
    await wakeTick(f.deps);

    expect(logs.join("\n")).toContain("dropped 1 queued checks");
  });
});
