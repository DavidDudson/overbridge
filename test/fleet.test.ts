import { describe, expect, test } from "bun:test";
import { fleetRows, type FleetInput, namesOf, sendMany } from "../src/fleet";

const row = (ws: string, over: Partial<FleetInput> = {}): FleetInput => ({ ws, agent: "claude", state: "idle", iceboxed: false, repos: [{ repo: "r", branch: "b", head: "b", dirty: false }], ...over });

describe("fleetRows", () => {
  test("folds status, dirty and counts", () => {
    const f = fleetRows([row("a", { state: "busy" }), row("b", { repos: [{ repo: "r", branch: "x", head: "x", dirty: true }] }), row("c", { iceboxed: true, state: "idle" }), row("d", { state: undefined })]);

    expect(f.workspaces.map((w) => [w.ws, w.status, w.dirty])).toEqual([["a", "busy", false], ["b", "idle", true], ["c", "iceboxed", false], ["d", "unknown", false]]);
    expect(f.counts).toEqual({ busy: 1, idle: 1, iceboxed: 1, unknown: 1 });
  });

  test("only keeps the named statuses and counts those", () => {
    const f = fleetRows([row("a", { state: "busy" }), row("b"), row("c")], ["idle"]);

    expect(f.workspaces.map((w) => w.ws)).toEqual(["b", "c"]);
    expect(f.counts).toEqual({ idle: 2 });
  });

  test("a workspace with no repo has no dirty flag", () => {
    expect(fleetRows([row("a", { repos: [] })]).workspaces[0]?.dirty).toBe(false);
  });
});

describe("sendMany", () => {
  test("namesOf splits on commas and spaces and drops repeats", () => {
    expect(namesOf("a, b  c,,a")).toEqual(["a", "b", "c"]);
  });

  test("reports each and keeps going past a failure", () => {
    const sent: string[] = [];

    const r = sendMany(["a", "b", "a", "c"], "hi", (ws) => {
      if (ws === "b") throw new Error("b runs claude");
      sent.push(ws);
    });

    expect(sent).toEqual(["a", "c"]);
    expect(r).toEqual({ ok: false, sent: 2, results: [{ ws: "a", ok: true }, { ws: "b", ok: false, error: "b runs claude" }, { ws: "c", ok: true }] });
  });

  test("all sent is ok", () => {
    expect(sendMany(["a"], "hi", () => undefined)).toEqual({ ok: true, sent: 1, results: [{ ws: "a", ok: true }] });
  });

  test("an empty message or no names sends nothing", () => {
    let calls = 0;
    const send = () => void calls++;

    expect(sendMany(["a"], " \n ", send)).toMatchObject({ ok: false, sent: 0, results: [{ ws: "a", error: "the message is empty" }] });
    expect(sendMany([], "hi", send)).toMatchObject({ ok: false, sent: 0 });
    expect(calls).toBe(0);
  });
});
