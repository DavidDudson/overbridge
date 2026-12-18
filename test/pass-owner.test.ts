import { describe, expect, test } from "bun:test";
import { ownsWatch } from "../src/pass-owner";

const alive = () => true;
const dead = () => false;
const NOW = 1_000_000;

type OwnsCase = [name: string, text: string | undefined, alive: (pid: number) => boolean, want: boolean];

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
