import { describe, expect, test } from "bun:test";
import { ownedPasses, ownsWatch, withoutOwned } from "../src/pass-owner";

const alive = () => true;
const dead = () => false;
const NOW = 1_000_000;
const marker = (extra: string) => `{"pid":42,"at":${NOW - 5_000},${extra}}`;

type Case = [name: string, text: string | undefined, alive: (pid: number) => boolean, want: string[]];

const cases: Case[] = [
  ["a live owner's passes", marker('"passes":["usage","reap"]'), alive, ["usage", "reap"]],
  ["a dead owner hands them back", marker('"passes":["usage"]'), dead, []],
  ["the live export is ownable beside the tick passes", marker('"passes":["usage","export"]'), alive, ["usage", "export"]],
  ["a dead owner hands the export back", marker('"passes":["export"]'), dead, []],
  ["unknown pass names are dropped", marker('"passes":["usage","nap",7]'), alive, ["usage"]],
  ["no passes", marker('"passes":[]'), alive, []],
  ["a stale heartbeat hands them back", `{"pid":42,"at":${NOW - 61_000},"passes":["usage"]}`, alive, []],
  ["a heartbeat just inside the limit", `{"pid":42,"at":${NOW - 60_000},"passes":["usage"]}`, alive, ["usage"]],
  ["no heartbeat", '{"pid":42,"passes":["usage"]}', alive, []],
  ["a missing pid", '{"at":999999,"passes":["usage"]}', alive, []],
  ["malformed json", "{", alive, []],
  ["no file", undefined, alive, []],
];

type OwnsCase = [name: string, text: string | undefined, alive: (pid: number) => boolean, want: boolean];

describe("ownedPasses", () => {
  test.each(cases)("%s", (_name, text, isAlive, want) => {
    const got: string[] = [...ownedPasses(text, isAlive, NOW)];

    expect(got).toEqual(want);
  });

  test("asks about the marker's pid", () => {
    const seen: number[] = [];

    ownedPasses(marker('"passes":["usage"]'), (pid) => (seen.push(pid), true), NOW);

    expect(seen).toEqual([42]);
  });
});

describe("ownsWatch", () => {
  const watch = (at: number | string) => `{"pid":42,"at":${at}}`;

  test.each<OwnsCase>([
    ["a live obd with a fresh heartbeat", watch(NOW - 5_000), alive, true],
    ["a heartbeat just inside the limit", watch(NOW - 60_000), alive, true],
    ["a stale heartbeat hands the tick back", watch(NOW - 61_000), alive, false],
    ["a dead obd hands the tick back", watch(NOW - 5_000), dead, false],
    ["no heartbeat", '{"pid":42}', alive, false],
    ["a heartbeat that is not a number", watch('"now"'), alive, false],
    ["malformed json", "{", alive, false],
    ["no file", undefined, alive, false],
  ])("%s", (_name, text, isAlive, want) => {
    expect(ownsWatch(text, isAlive, NOW)).toBe(want);
  });
});

describe("withoutOwned", () => {
  test("leaves the passes obd does not run, in order", () => {
    expect(withoutOwned(["usage", "reap", "reclaim"], new Set(["usage"]))).toEqual(["reap", "reclaim"]);
    expect(withoutOwned(["usage", "reap"], new Set())).toEqual(["usage", "reap"]);
    expect(withoutOwned(["usage", "reap"], new Set(["export"]))).toEqual(["usage", "reap"]);
  });

  test("an obd that owns all four passes leaves nothing for a pass-tick child", () => {
    const owned = ownedPasses(marker('"passes":["usage","reap","reclaim","priority"]'), alive, NOW);

    expect(withoutOwned(["usage", "reap", "reclaim", "priority"], owned)).toEqual([]);
  });
});
