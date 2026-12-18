import { readFileSync } from "node:fs";
import { join } from "node:path";
import { isJsonBoolean, isJsonNumber, isJsonObject, isJsonString, type JsonObject, type JsonValue, numberField, objectField, parseJson, stringField } from "../src/json";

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

  const declared = schema.type;
  const types = isJsonString(declared) ? [declared] : listOf(declared).filter(isJsonString);

  if (types.length > 0 && !types.some((t) => typeMatches(t, typeOf(value)))) return [`${at}: ${typeOf(value)} is not ${types.join("|")}`];

  return [...checkValue(schema, value, at), ...(isJsonObject(value) ? checkObject(root, schema, value, at) : []), ...(Array.isArray(value) ? checkItems(root, schema, value, at) : [])];
}

/** A value against the schema's const, enum and minimum. */
function checkValue(schema: JsonObject, value: JsonValue, at: string): string[] {
  const errors: string[] = [];
  const minimum = numberField(schema, "minimum");

  if (schema.const !== undefined && !same(schema.const, value)) errors.push(`${at}: not ${JSON.stringify(schema.const)}`);

  if (schema.enum !== undefined && !listOf(schema.enum).some((e) => same(e, value))) errors.push(`${at}: not in enum`);

  if (minimum !== undefined && isJsonNumber(value) && value < minimum) errors.push(`${at}: below ${minimum}`);

  return errors;
}

/** An object's required, known and unknown properties. */
function checkObject(root: JsonObject, schema: JsonObject, value: JsonObject, at: string): string[] {
  const errors: string[] = [];
  const props = objectField(schema, "properties") ?? {};

  for (const req of listOf(schema.required).filter(isJsonString)) if (!(req in value)) errors.push(`${at}: missing ${req}`);

  for (const [k, v] of Object.entries(value)) {
    const sub = props[k] ?? objectField(schema, "additionalProperties");

    if (sub !== undefined && v !== undefined) errors.push(...check(root, sub, v, `${at}.${k}`));
    else if (schema.additionalProperties === false) errors.push(`${at}: unknown ${k}`);
  }

  return errors;
}

/** An array's items, positional first. */
function checkItems(root: JsonObject, schema: JsonObject, value: JsonValue[], at: string): string[] {
  const prefix = listOf(schema.prefixItems);

  return value.flatMap((v, i) => check(root, prefix[i] ?? schema.items, v, `${at}[${i}]`));
}

const schemaOf = (name: string): JsonObject => {
  const parsed = parseJson(readFileSync(join(SCHEMAS, `${name}.schema.json`), "utf8"));

  if (!isJsonObject(parsed)) throw new Error(`${name}: not an object schema`);

  return parsed;
};

export const validate = (name: string, value: JsonValue) => check(schemaOf(name), schemaOf(name), value, "$");
