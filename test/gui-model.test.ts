import { describe, expect, test } from "bun:test";
import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";

import { GUI_SCHEMA_VERSION, type GuiCompat, guiCompat, helloFrame } from "../src/gui-model";
import { isJsonBoolean, isJsonNumber, isJsonObject, isJsonString, type JsonObject, type JsonValue, numberField, objectField, parseJson, stringField } from "../src/json";
import { GUI_FIXTURES_DIR, guiFixtures, guiFixtureText } from "../tools/gui-fixtures";

const SCHEMAS = join(import.meta.dir, "..", "proto", "schemas");

const typeOf = (v: JsonValue | undefined): string => {
  if (v === null) return "null";

  if (Array.isArray(v)) return "array";

  if (isJsonNumber(v)) return Number.isInteger(v) ? "integer" : "number";

  if (isJsonString(v)) return "string";

  if (isJsonBoolean(v)) return "boolean";

  return isJsonObject(v) ? "object" : "undefined";
};

const typeMatches = (want: string, got: string) => want === got || (want === "number" && got === "integer");
const same = (a: JsonValue | undefined, b: JsonValue | undefined) => JSON.stringify(a) === JSON.stringify(b);
const listOf = (v: JsonValue | undefined): JsonValue[] => (Array.isArray(v) ? v : []);

/** The part of JSON Schema that schemars emits: enough to fail on a missing field, a wrong type or an unlisted value. */
function check(root: JsonObject, schema: JsonValue | undefined, value: JsonValue, at: string): string[] {
  if (!isJsonObject(schema)) return [];

  const ref = stringField(schema, "$ref");

  if (ref !== undefined) {
    const target = objectField(root, "$defs")?.[ref.replace("#/$defs/", "")];

    return target === undefined ? [`${at}: unresolved ${ref}`] : check(root, target, value, at);
  }

  for (const key of ["anyOf", "oneOf"]) {
    const options = schema[key];

    if (Array.isArray(options)) return options.some((o) => check(root, o, value, at).length === 0) ? [] : [`${at}: matches none of ${key}`];
  }

  const errors: string[] = [];
  const declared = schema.type;
  const types = isJsonString(declared) ? [declared] : listOf(declared).filter(isJsonString);

  if (types.length > 0 && !types.some((t) => typeMatches(t, typeOf(value)))) return [`${at}: ${typeOf(value)} is not ${types.join("|")}`];

  if (schema.const !== undefined && !same(schema.const, value)) errors.push(`${at}: not ${JSON.stringify(schema.const)}`);

  if (schema.enum !== undefined && !listOf(schema.enum).some((e) => same(e, value))) errors.push(`${at}: not in enum`);

  const minimum = numberField(schema, "minimum");

  if (minimum !== undefined && isJsonNumber(value) && value < minimum) errors.push(`${at}: below ${minimum}`);

  if (isJsonObject(value)) {
    const props = objectField(schema, "properties") ?? {};

    for (const req of listOf(schema.required).filter(isJsonString)) if (!(req in value)) errors.push(`${at}: missing ${req}`);

    for (const [k, v] of Object.entries(value)) {
      const sub = props[k] ?? objectField(schema, "additionalProperties");

      if (sub !== undefined && v !== undefined) errors.push(...check(root, sub, v, `${at}.${k}`));
      else if (schema.additionalProperties === false) errors.push(`${at}: unknown ${k}`);
    }
  }

  if (Array.isArray(value)) {
    const prefix = listOf(schema.prefixItems);

    value.forEach((v, i) => errors.push(...check(root, prefix[i] ?? schema.items, v, `${at}[${i}]`)));
  }

  return errors;
}

const schemaOf = (name: string): JsonObject => {
  const parsed = parseJson(readFileSync(join(SCHEMAS, `${name}.schema.json`), "utf8"));

  if (!isJsonObject(parsed)) throw new Error(`${name}: not an object schema`);

  return parsed;
};

const validate = (name: string, value: JsonValue) => check(schemaOf(name), schemaOf(name), value, "$");

describe("GUI view-model fixtures", () => {
  const fixtures = guiFixtures();

  test("every checked-in file is current and nothing is stale", () => {
    const files = readdirSync(GUI_FIXTURES_DIR).toSorted();

    expect(files).toEqual(Object.keys(fixtures).map((n) => `${n}.json`).toSorted());

    for (const [name, json] of Object.entries(fixtures)) expect(readFileSync(join(GUI_FIXTURES_DIR, `${name}.json`), "utf8")).toBe(guiFixtureText(json));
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
