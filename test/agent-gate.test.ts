import { describe, expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, readdirSync, rmSync, utimesSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { agentGateFor, fromSubagent, gateMessage, type GateInput, GateVerdict, needsCpu, runningAgents, waitArg, waitForGate } from "../src/agent-gate";
import { metaDir } from "../src/paths";
import { defaultAgentGate } from "../src/project-config";

const input = (o: Partial<GateInput> = {}): GateInput => ({ running: 2, reserved: 0, cpuPercent: 40, cores: 10, settings: { ...defaultAgentGate(), maxRunning: 4, maxCpuPercent: 80 }, ...o });

describe("agentGateFor", () => {
  test("starts while there are slots and the CPU has room", () => {
    expect(agentGateFor(input())).toBe(GateVerdict.Start);
  });

  test("waits for a slot once running and reserved starts reach the cap", () => {
    expect(agentGateFor(input({ running: 3, reserved: 1 }))).toBe(GateVerdict.Slots);
  });

  test("waits on a busy CPU, counting each reserved start as a core", () => {
    expect(agentGateFor(input({ cpuPercent: 85 }))).toBe(GateVerdict.Cpu);
    expect(agentGateFor(input({ cpuPercent: 65, reserved: 1, running: 1 }))).toBe(GateVerdict.Start);
    expect(agentGateFor(input({ cpuPercent: 75, reserved: 1, running: 1 }))).toBe(GateVerdict.Cpu);
  });

  test("an idle machine always starts one, and an unmeasured CPU does not hold a start", () => {
    expect(agentGateFor(input({ running: 0, cpuPercent: 100 }))).toBe(GateVerdict.Start);
    expect(agentGateFor(input({ cpuPercent: undefined }))).toBe(GateVerdict.Start);
  });

  test("agent-gate: false starts everything", () => {
    expect(agentGateFor(input({ running: 99, settings: { ...defaultAgentGate(), enabled: false } }))).toBe(GateVerdict.Start);
  });
});

describe("gateMessage", () => {
  test("says what held the start and what to do", () => {
    expect(gateMessage(GateVerdict.Slots, input({ running: 4 }), 600)).toContain("4 subagents already run across the workspaces (max 4)");
    expect(gateMessage(GateVerdict.Cpu, input({ cpuPercent: 91.2 }), 600)).toContain("the CPU is 91% busy (max 80%)");
  });
});

describe("runningAgents", () => {
  test("counts every workspace's fresh subagent markers and skips leaked ones", () => {
    const meta = mkdtempSync(join(tmpdir(), "gate-"));
    const now = Date.now();
    ["a.sub", "b.sub"].forEach((d) => mkdirSync(join(meta, "agent", d), { recursive: true }));
    writeFileSync(join(meta, "agent", "a.sub", "s1"), "");
    writeFileSync(join(meta, "agent", "b.sub", "s2"), "");
    writeFileSync(join(meta, "agent", "b.sub", "old"), "");
    const twoHoursAgo = (now - 2 * 3600_000) / 1000;
    utimesSync(join(meta, "agent", "b.sub", "old"), twoHoursAgo, twoHoursAgo);
    writeFileSync(join(meta, "agent", "a.json"), "{}");
    expect(runningAgents(meta, now)).toBe(2);
  });
});

describe("waitArg", () => {
  test("reads the wait the hook timeout allows, and ignores a bad one", () => {
    expect(waitArg(["--wait-seconds", "600"])).toBe(600);
    expect(waitArg(["--wait-seconds", "x"])).toBeUndefined();
    expect(waitArg([])).toBeUndefined();
  });
});

describe("needsCpu", () => {
  const on = { ...defaultAgentGate(), enabled: true, maxRunning: 4 };

  test.each([
    ["nothing running", { running: 0, reserved: 0, settings: on }, false],
    ["gate off", { running: 2, reserved: 0, settings: { ...on, enabled: false } }, false],
    ["every slot taken", { running: 3, reserved: 1, settings: on }, false],
    ["room left with others running", { running: 1, reserved: 1, settings: on }, true],
  ])("%s", (_name, input, expected) => {
    expect(needsCpu(input)).toBe(expected);
  });
});

describe("fromSubagent", () => {
  test("is true only for input that names an agent", () => {
    expect(fromSubagent(JSON.stringify({ agent_id: "a1", tool_name: "Agent" }))).toBe(true);
    expect(fromSubagent(JSON.stringify({ agent_id: "", tool_name: "Agent" }))).toBe(false);
    expect(fromSubagent(JSON.stringify({ tool_name: "Agent" }))).toBe(false);
    expect(fromSubagent("not json")).toBe(false);
  });
});

describe("waitForGate", () => {
  test("starts on an idle machine and reserves a slot, then refuses the next once the wait is over", async () => {
    rmSync(join(metaDir(), "agent-gate"), { recursive: true, force: true });
    const settings = { ...defaultAgentGate(), maxRunning: 1, waitSeconds: 1 };

    expect(await waitForGate(settings)).toBeUndefined();
    expect(readdirSync(join(metaDir(), "agent-gate")).filter((f) => !f.startsWith("."))).toHaveLength(1);

    const clock = [0];
    const now = () => Date.now() + (clock.shift() ?? 5_000);

    expect(await waitForGate(settings, now)).toContain("1 subagents already run across the workspaces (max 1)");
  });
});
