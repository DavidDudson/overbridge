import { describe, expect, test } from "bun:test";
import type { CustomButton } from "../src/top";
import { runCustomButton } from "../src/top-button-run";

const button = (run: string | undefined): CustomButton => ({ repo: "app", spec: { id: "deploy", label: "Deploy", run } as CustomButton["spec"], dir: "/ws/app", env: { OVERBRIDGE_PR: "7" } });

describe("top run", () => {
  test("starts the configured command in the repo with its env", async () => {
    const started: unknown[] = [];
    const done = await runCustomButton("w1", "app", "deploy", { find: async () => button("make ship"), start: (...args) => started.push(args) });

    expect(done).toEqual({ code: 0, message: "ran Deploy" });
    expect(started).toEqual([["make ship", "/ws/app", { OVERBRIDGE_PR: "7" }]]);
  });

  test("a spawn that throws is the message, not a crash", async () => {
    const done = await runCustomButton("w1", "app", "deploy", { find: async () => button("make ship"), start: () => { throw new Error("no such directory"); } });

    expect(done).toEqual({ code: 1, message: "no such directory" });
  });

  test("an unknown id or a button without a command runs nothing", async () => {
    const started: unknown[] = [];
    const start = (...args: unknown[]) => started.push(args);

    expect(await runCustomButton("w1", "app", "nope", { find: async () => undefined, start })).toEqual({ code: 1, message: "no button nope in app" });
    expect(await runCustomButton("w1", "app", "deploy", { find: async () => button(undefined), start })).toEqual({ code: 1, message: "button deploy has no run command" });
    expect(started).toEqual([]);
  });
});
