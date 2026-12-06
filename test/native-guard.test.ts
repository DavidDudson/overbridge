import { afterEach, describe, expect, test } from "bun:test";
import { rmSync } from "node:fs";
import { AgentKind } from "../src/agent-kind";
import { check, type GuardCtx, type HookInput } from "../src/guard";
import { checkOrchestrator } from "../src/guard-orchestrator";
import { clearMcpMarker, mcpLoaded, mcpMarkerPath, nativeVerdictFor, overbridgeCalls, writeMcpMarker } from "../src/native-guard";
import type { NativePolicy } from "../src/native-tools";

const policy = (over: Partial<NativePolicy> = {}): NativePolicy => ({ mode: "ban", allow: [], who: "workspace", loaded: true, ...over });
const bash = (command: string): HookInput => ({ cwd: "/w/ws1/app", tool_name: "Bash", tool_input: { command } });

/** The guard's verdict on a command, and the advice it gave. */
function guard(command: string, over: Partial<NativePolicy> = {}) {
  const advice: string[] = [];
  const ctx: GuardCtx = { root: "/w", ws: "ws1", home: "/home/u", native: { policy: policy(over), advise: (t) => advice.push(t) } };

  return { reason: check(bash(command), ctx), advice };
}

describe("overbridgeCalls", () => {
  test("finds the CLI, its ws alias and calls in chains, pipes, wrappers and bash -c", () => {
    expect(overbridgeCalls("overbridge status")).toEqual([["status"]]);
    expect(overbridgeCalls("ws status --all")).toEqual([["status", "--all"]]);
    expect(overbridgeCalls("cd app && overbridge status --json | jq .x")).toEqual([["status", "--json"]]);
    expect(overbridgeCalls("timeout 5 overbridge whoami")).toEqual([["whoami"]]);
    expect(overbridgeCalls("bash -c 'overbridge status; overbridge whoami'")).toEqual([["status"], ["whoami"]]);
    expect(overbridgeCalls("/usr/bin/overbridge status")).toEqual([["status"]]);
  });

  test("ignores other programs and data that only mentions it", () => {
    expect(overbridgeCalls("git commit -m 'overbridge status'")).toEqual([]);
    expect(overbridgeCalls("echo overbridge status")).toEqual([]);
    expect(overbridgeCalls("rg overbridge src")).toEqual([]);
  });
});

describe("workspace guard: ban", () => {
  test.each([
    ["overbridge status", 'mcp__overbridge__status {}'],
    ["overbridge status --all --json", 'mcp__overbridge__status {"all":true}'],
    ["ws status", "mcp__overbridge__status {}"],
    ["overbridge phase plan", 'mcp__overbridge__phase {"phase":"plan"}'],
    ["overbridge ext start-item plan", 'mcp__overbridge__ext {"skill":"start-item","phase":"plan"}'],
    ["overbridge start app 12 --prompt 'it is'", 'mcp__overbridge__start {"repo":"app","ids":["12"],"prompt":"it is"}'],
    ["overbridge item view 12 | jq .title", 'mcp__overbridge__item_view {"id":"12"}'],
    ["overbridge pr-checks --pr 5", 'mcp__overbridge__pr_checks {"pr":"5"}'],
    ["overbridge checkout #9", 'mcp__overbridge__checkout {"ref":"#9"}'],
    ["overbridge config get x", 'mcp__overbridge__config_get {"key":"x"}'],
    ["overbridge ship prepare", "mcp__overbridge__ship_prepare {}"],
    ["overbridge review plan", "mcp__overbridge__review_plan {}"],
    ["overbridge whoami && overbridge prereqs", "mcp__overbridge__whoami {}"],
  ])("%s", (command, call) => {
    const { reason, advice } = guard(command);

    expect(reason).toContain(call);
    expect(reason).toContain("native tool");
    expect(advice).toEqual([]);
  });

  test("every call in a chain is named", () => {
    const { reason } = guard("overbridge whoami; overbridge status --all");

    expect(reason).toContain("mcp__overbridge__whoami {}");
    expect(reason).toContain('mcp__overbridge__status {"all":true}');
  });

  test("check and shell stay allowed, with or without a repo", () => {
    for (const c of ["overbridge check app -- vitest run a.ts", "overbridge shell app -- ls", "set -o pipefail; overbridge check app -- tsc | tail", "ws check -- bun test"]) expect(guard(c).reason).toBeUndefined();
  });

  test("a command with no tool yet stays allowed", () => {
    for (const c of ["overbridge repo unlock app", "overbridge relaunch ws1 --fresh", "overbridge app start", "overbridge scratch-tree app HEAD", "overbridge brand-new"]) expect(guard(c).reason).toBeUndefined();
  });

  test("a form the tool cannot carry stays allowed", () => {
    for (const c of ["overbridge status --wat", "overbridge pr reply T --body-file f", "overbridge item view"]) expect(guard(c).reason).toBeUndefined();
  });

  test("an orchestrator-only tool is not offered to a workspace (the admin rule already refuses the CLI)", () => {
    expect(guard("overbridge prs triage").reason).toBeUndefined();
    expect(guard("overbridge send ws2 hi").reason).toContain("workspace admin");
  });

  test("the allow list keeps a form in Bash, by CLI form or tool name", () => {
    expect(guard("overbridge item view 12", { allow: ["item view"] }).reason).toBeUndefined();
    expect(guard("overbridge status", { allow: ["status"] }).reason).toBeUndefined();
    expect(guard("overbridge item view 12", { allow: ["status"] }).reason).toBeDefined();
    expect(guard("overbridge item view 12", { allow: ["item_view"] }).reason).toBeUndefined();
  });

  test("data that mentions overbridge is not a call", () => {
    expect(guard("git commit -m 'run overbridge status'").reason).toBeUndefined();
    expect(guard("echo overbridge whoami").reason).toBeUndefined();
  });
});

describe("workspace guard: nudge, off and a session without the tools", () => {
  test("nudge lets the call run and advises", () => {
    const { reason, advice } = guard("overbridge whoami", { mode: "nudge" });

    expect(reason).toBeUndefined();
    expect(advice).toHaveLength(1);
    expect(advice[0]).toContain("mcp__overbridge__whoami {}");
  });

  test("off says nothing", () => {
    expect(guard("overbridge whoami", { mode: "off" })).toEqual({ reason: undefined, advice: [] });
  });

  test("a ban with no tool server running only advises, and says to relaunch", () => {
    const { reason, advice } = guard("overbridge whoami", { loaded: false });

    expect(reason).toBeUndefined();
    expect(advice[0]).toContain("overbridge relaunch");
  });

  test("a call that is not an overbridge call is silent", () => {
    expect(guard("ls", { mode: "nudge" }).advice).toEqual([]);
  });

  test("no policy, no verdict", () => {
    expect(check(bash("overbridge whoami"), { root: "/w", ws: "ws1", home: "/home/u" })).toBeUndefined();
  });

  test("agy is left alone: it has no tool server", () => {
    const ctx: GuardCtx = { root: "/w", ws: "ws1", home: "/home/u", agent: AgentKind.Agy, native: { policy: policy(), advise: () => {} } };

    expect(check(bash("overbridge whoami"), ctx)).toBeUndefined();
  });
});

describe("orchestrator guard", () => {
  const orch = (command: string, over: Partial<NativePolicy> = {}) => {
    const advice: string[] = [];
    const reason = checkOrchestrator(bash(command), { policy: policy({ who: "orchestrator", ...over }), advise: (t) => advice.push(t) });

    return { reason, advice };
  };

  test.each([
    ["overbridge status --all", 'mcp__overbridge__status {"all":true}'],
    ["overbridge start app 12 --prompt hi", 'mcp__overbridge__start {"repo":"app","ids":["12"],"prompt":"hi"}'],
    ["overbridge send ws1 -- 'it is done'", 'mcp__overbridge__send {"workspace":"ws1","text":"it is done"}'],
    ["overbridge prs triage", "mcp__overbridge__prs_triage {}"],
    ["overbridge cleanup --json", "mcp__overbridge__cleanup {}"],
    ["overbridge rm ws1", 'mcp__overbridge__rm {"workspace":"ws1"}'],
  ])("%s", (command, call) => {
    expect(orch(command).reason).toContain(call);
  });

  test("what the orchestrator may not run is still refused by its own list first", () => {
    expect(orch("overbridge phase plan").reason).toContain("only coordinates");
  });

  test("a workspace-only tool has no replacement for the orchestrator", () => {
    expect(orch("overbridge ship prepare").reason).toContain("only coordinates");
  });

  test("nudge advises, off and no policy are silent, a session without tools is advised", () => {
    expect(orch("overbridge status", { mode: "nudge" })).toMatchObject({ reason: undefined, advice: [expect.stringContaining("mcp__overbridge__status")] });
    expect(orch("overbridge status", { mode: "off" })).toEqual({ reason: undefined, advice: [] });
    expect(orch("overbridge status", { loaded: false }).reason).toBeUndefined();
    expect(checkOrchestrator(bash("overbridge status"))).toBeUndefined();
  });
});

describe("tool server marker", () => {
  const key = "marker-test-ws";

  afterEach(() => rmSync(mcpMarkerPath(key), { force: true }));

  test("loaded while the named process lives, not after it is gone or cleared", () => {
    expect(mcpLoaded(key)).toBe(false);
    writeMcpMarker(key, process.pid);
    expect(mcpLoaded(key)).toBe(true);
    clearMcpMarker(key, process.pid + 1);
    expect(mcpLoaded(key)).toBe(true);
    clearMcpMarker(key, process.pid);
    expect(mcpLoaded(key)).toBe(false);
    writeMcpMarker(key, 2 ** 22 + 12345);
    expect(mcpLoaded(key)).toBe(false);
  });

  test("a garbled marker is not loaded", async () => {
    await Bun.write(mcpMarkerPath(key), "not json");
    expect(mcpLoaded(key)).toBe(false);
  });

  test("nativeVerdictFor is the pure verdict", () => {
    expect(nativeVerdictFor("overbridge whoami", policy()).block).toContain("whoami");
  });
});
