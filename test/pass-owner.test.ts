import { describe, expect, test } from "bun:test";
import { ownedPasses } from "../src/pass-owner";

const alive = () => true;
const dead = () => false;

describe("ownedPasses", () => {
  test.each([
    ["a live owner's passes", '{"pid":42,"passes":["usage","reap"]}', alive, ["usage", "reap"]],
    ["a dead owner hands them back", '{"pid":42,"passes":["usage"]}', dead, []],
    ["unknown pass names are dropped", '{"pid":42,"passes":["usage","nap",7]}', alive, ["usage"]],
    ["no passes", '{"pid":42,"passes":[]}', alive, []],
    ["a missing pid", '{"passes":["usage"]}', alive, []],
    ["malformed json", "{", alive, []],
    ["no file", undefined, alive, []],
  ])("%s", (_name, text, isAlive, want) => {
    expect([...ownedPasses(text, isAlive)]).toEqual(want);
  });

  test("asks about the marker's pid", () => {
    const seen: number[] = [];

    ownedPasses('{"pid":42,"passes":["usage"]}', (pid) => (seen.push(pid), true));

    expect(seen).toEqual([42]);
  });
});
