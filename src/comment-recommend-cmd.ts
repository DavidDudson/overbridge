import { readFileSync } from "node:fs";
import { isJsonNumber, isJsonObject, isJsonString, parseJson } from "./json";
import type { Proposal } from "./comment-recommend";
import { OverbridgeError } from "./util";

/** The proposals in a JSON file: an array of `{file, line, text, why}`. */
export function readProposals(path: string): Proposal[] {
  let raw;

  try {
    raw = parseJson(readFileSync(path, "utf8"));
  } catch (e) {
    throw new OverbridgeError(`${path}: cannot read the proposals (${e instanceof Error ? e.message : String(e)})`);
  }

  if (!Array.isArray(raw)) throw new OverbridgeError(`${path}: expected a JSON array of {file, line, text, why}`);

  return raw.map((p, i) => {
    if (!isJsonObject(p) || !isJsonString(p.file) || !isJsonNumber(p.line) || !isJsonString(p.text) || !isJsonString(p.why)) {
      throw new OverbridgeError(`${path}: item ${i + 1} needs a string file, a number line, a string text and a string why`);
    }

    return { file: p.file, line: p.line, text: p.text, why: p.why };
  });
}
