import { describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { GUI_SCHEMA_VERSION, type GuiCompat, guiCompat, helloFrame, reviewModel } from "../src/gui-model";
import type { JsonValue } from "../src/json";
import { GUI_FIXTURES_DIR, guiFixtures } from "./helpers/gui-samples";
import { validate } from "./gui-schema";

describe("GUI view-model fixtures", () => {
  const fixtures = guiFixtures();

  // the frozen inputs in proto/fixtures/gui-input, built by the TypeScript builder that is left (`review`), give the frozen fixture back; `crates/ob-view/tests/golden.rs` does it for the views Rust builds
  // SAFETY: each input is the JSON of the builder's own parameters, keyed by their names
  const take = <A extends unknown[]>(input: JsonValue, keys: string[]): A => keys.map((k) => (input as Record<string, JsonValue>)[k]) as A;

  const json = <T extends object>(value: T): JsonValue => JSON.parse(JSON.stringify(value));

  const BUILD = {
    "gui-review": (i: JsonValue) => json(reviewModel(...take<Parameters<typeof reviewModel>>(i, ["rows"]))),
  };

  const inputDir = join(GUI_FIXTURES_DIR, "..", "gui-input");
  const builderOf = (name: string) => Object.entries(BUILD).find(([schema]) => name.startsWith(`${schema}.`))?.[1];
  const withInput = Object.keys(fixtures).filter((n) => builderOf(n));

  test("every builder is covered by at least one input", () => {
    expect(withInput.length).toBeGreaterThanOrEqual(2);
  });

  test.each(withInput)("%s is what the TypeScript builder makes of its input", (name) => {
    // SAFETY: the input files hold the JSON of the builder's own arguments
    const input = JSON.parse(readFileSync(join(inputDir, `${name}.json`), "utf8")) as JsonValue;

    expect(builderOf(name)?.(input)).toEqual(fixtures[name]);
  });

  test.each(Object.entries(fixtures))("%s validates against its schema", (name, json) => {
    expect(validate(name.split(".")[0] ?? "", json)).toEqual([]);
  });

  const BAD: [string, string, JsonValue, string][] = [
    ["a missing required field", "gui-worklist", { at: 1, rows: [] }, "missing notes"],
    ["a wrong type", "gui-sidebar", { workspaces: "none" }, "string is not array"],
    ["a wrong nested type", "gui-requests", { rows: [{ id: 1 }] }, "integer is not string"],
  ];

  test.each(BAD)("the validator rejects %s", (_, schema, value, part) => {
    expect(validate(schema, value).join("\n")).toContain(part);
  });
});

describe("schema version", () => {
  test("the first event carries it", () => {
    expect(helloFrame()).toBe(`event: hello\ndata: {"schemaVersion":${GUI_SCHEMA_VERSION}}\n\n`);
  });

  const CASES: [number, GuiCompat][] = [
    [1, "match"],
    [2, "server-newer"],
    [0, "server-older"],
  ];

  test.each(CASES)("server %d is %s", (server, want) => {
    expect(guiCompat(server)).toBe(want);
  });
});
