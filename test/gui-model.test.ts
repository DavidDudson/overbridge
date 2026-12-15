import { describe, expect, test } from "bun:test";
import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";

import { GUI_SCHEMA_VERSION, type GuiCompat, guiCompat, helloFrame } from "../src/gui-model";
import type { JsonValue } from "../src/json";
import { GUI_FIXTURES_DIR, GUI_INPUT_DIR, guiFixtures, guiFixtureText, guiInputs } from "../tools/gui-fixtures";
import { validate } from "./gui-schema";

describe("GUI view-model fixtures", () => {
  const fixtures = guiFixtures();

  test("every checked-in file is current and nothing is stale", () => {
    const files = readdirSync(GUI_FIXTURES_DIR).toSorted();

    expect(files).toEqual(Object.keys(fixtures).map((n) => `${n}.json`).toSorted());

    for (const [name, json] of Object.entries(fixtures)) expect(readFileSync(join(GUI_FIXTURES_DIR, `${name}.json`), "utf8")).toBe(guiFixtureText(json));
  });

  test("every input file is current and names a model fixture", () => {
    const inputs = guiInputs();

    expect(readdirSync(GUI_INPUT_DIR).toSorted()).toEqual(Object.keys(inputs).map((n) => `${n}.json`).toSorted());

    for (const [name, json] of Object.entries(inputs)) {
      expect(Object.keys(fixtures)).toContain(name);
      expect(readFileSync(join(GUI_INPUT_DIR, `${name}.json`), "utf8")).toBe(guiFixtureText(json));
    }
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
