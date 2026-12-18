import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, realpathSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { currentCaller } from "../src/relaunch";
import { withState } from "../src/state";

let tmp: string;
const saved = process.env.OVERBRIDGE_ROOT;

beforeEach(() => {
  tmp = realpathSync(mkdtempSync(join(tmpdir(), "overbridge-relaunch-")));
  process.env.OVERBRIDGE_ROOT = tmp;
  mkdirSync(join(tmp, ".overbridge"), { recursive: true });
});

afterEach(() => {
  saved === undefined ? delete process.env.OVERBRIDGE_ROOT : (process.env.OVERBRIDGE_ROOT = saved);
  rmSync(tmp, { recursive: true, force: true });
});

describe("currentCaller", () => {
  test("with no supervisor above, CLAUDECODE marks an agent and OVERBRIDGE_NAME names its workspace", () => {
    withState((s) => {
      s.workspaces.ws1 = { created: "2026-01-01T00:00:00.000Z", repos: {} };
    });
    expect(currentCaller({ CLAUDECODE: "1", OVERBRIDGE_NAME: "ws1" })).toMatchObject({ ws: "ws1", agent: true });
    expect(currentCaller({ OVERBRIDGE_NAME: "" })).toMatchObject({ ws: undefined, agent: false });
  });
});
