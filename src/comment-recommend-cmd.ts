import { existsSync, lstatSync, readFileSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { parseArgs } from "node:util";
import { insertComments, pick, problemWith, type Proposal, renderTable, type Row, rowsOf } from "./comment-recommend";
import { isJsonNumber, isJsonObject, isJsonString, parseJson } from "./json";
import { OverbridgeError } from "./util";

const USAGE = "usage: overbridge comment-recommend table <proposals.json>\n       overbridge comment-recommend apply <proposals.json> (--all | --pick 1,3)";

/** What the command needs from outside, so a test needs no workspace. */
export interface RecommendDeps {
  /** Whether the workspace is in zero-comments mode. */
  on: () => boolean;
  cwd: string;
}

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

/** The rows `apply` writes: all of them, or those named by `--pick`. */
function chosenRows(rows: Row[], values: { all?: boolean; pick?: string }): Row[] {
  const all = values.all === true;
  const picked = values.pick !== undefined;

  if (all === picked) throw new OverbridgeError(`apply takes --all or --pick, not both or neither\n${USAGE}`);

  const ids = values.pick?.split(",").filter((s) => s.trim() !== "").map((s) => Number(s.trim()));

  if (ids?.some((n) => !Number.isInteger(n))) throw new OverbridgeError("--pick takes row numbers, such as 1,3");

  return ids ? pick(rows, ids) : rows;
}

/** `overbridge comment-recommend table|apply`: JSON out. Exit 1 when the step does not apply (mode off) or a proposal is unusable. */
export function recommendCommand(args: string[], deps: RecommendDeps): number {
  const { values, positionals } = parseArgs({ args, options: { all: { type: "boolean" }, pick: { type: "string" } }, allowPositionals: true, strict: true });
  const [verb, proposalsFile] = positionals;

  if ((verb !== "table" && verb !== "apply") || !proposalsFile || positionals.length !== 2) throw new OverbridgeError(USAGE);

  if (!deps.on()) {
    console.log(JSON.stringify({ ok: false, error: "zero-comments mode is off for this workspace, so this step does not run" }));

    return 1;
  }

  const { rows, dropped } = rowsOf(readProposals(resolve(deps.cwd, proposalsFile)));
  const problems = rows.flatMap((p) => problemWith(p) ?? []);

  if (problems.length) {
    console.log(JSON.stringify({ ok: false, error: "unusable proposals", problems }));

    return 1;
  }

  if (verb === "table") {
    console.log(JSON.stringify({ ok: true, rows, dropped, table: renderTable(rows) }));

    return 0;
  }

  const chosen = chosenRows(rows, values);
  const files = [...new Set(chosen.map((r) => r.file))];

  // read and compute every file before writing any, so a bad line leaves the tree untouched
  const next = files.map((file) => {
    const path = join(deps.cwd, file);

    if (!existsSync(path)) throw new OverbridgeError(`${file}: no such file`);

    if (lstatSync(path).isSymbolicLink()) throw new OverbridgeError(`${file}: a symlink, so no comment is written through it`);

    return { path, text: insertComments(readFileSync(path, "utf8"), file, chosen) };
  });

  const written: string[] = [];

  try {
    next.forEach((f, i) => {
      writeFileSync(f.path, f.text);
      written.push(files[i]!);
    });
  } catch (e) {
    throw new OverbridgeError(`write failed after ${written.length ? written.join(", ") : "no files"}: ${e instanceof Error ? e.message : String(e)}`);
  }

  console.log(JSON.stringify({ ok: true, applied: chosen.map((r) => r.id), files }));

  return 0;
}
