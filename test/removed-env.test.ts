import { expect, test } from "bun:test";
import { removedEnvError } from "../src/removed-env";

const cases: [string, Record<string, string>, string | undefined][] = [
  ["nothing set", {}, undefined],
  ["new names only", { OVERBRIDGE_ROOT: "/r", OVERBRIDGE_NAME: "w" }, undefined],
  ["WS_NAME alone", { WS_NAME: "w" }, "overbridge: WS_NAME was removed in 2.0, use OVERBRIDGE_NAME"],
  ["WS_ROOT alone", { WS_ROOT: "/r" }, "overbridge: WS_ROOT was removed in 2.0, use OVERBRIDGE_ROOT"],
  ["WS_SELF alone", { WS_SELF: "x" }, "overbridge: WS_SELF was removed in 2.0, use OVERBRIDGE_SELF"],
  ["WS_SESSION alone", { WS_SESSION: "s" }, "overbridge: WS_SESSION was removed in 2.0, use OVERBRIDGE_SESSION"],
  ["both set: the new one wins, nothing is lost", { WS_NAME: "old", OVERBRIDGE_NAME: "new" }, undefined],
];

test.each(cases)("%s", (_name, env, want) => {
  expect(removedEnvError(env)).toBe(want);
});
