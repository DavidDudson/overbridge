import { expect, test } from "bun:test";
import { cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

// `top refresh` over claimed PRs, with a `gh` that answers from files: crates/ob-cli/tests/top_refresh.rs replays the same workspaces against the
// Rust port. The goldens in crates/ob-cli/tests/golden/top-refresh-prs are what this CLI writes; run with UPDATE_GOLDEN=1 to record them again.
const golden = join(import.meta.dir, "..", "crates", "ob-cli", "tests", "golden");
const cli = join(import.meta.dir, "..", "src", "cli.ts");

/** Each suite: a fixture root, the goldens it records and its workspaces. All of them read the same fake `gh`. */
const suites = [
  {
    root: "top-pr-root",
    out: "top-refresh-prs",
    names: ["single", "failing", "stack", "merged", "two", "restmerged", "restopen", "restrecent", "nourl", "ghitem", "ghnolineage", "jiraitem", "noid", "ghpr", "cached"],
  },
  { root: "top-rule-root", out: "top-refresh-rules", names: ["rbranch", "ritem", "rtype", "rlabel", "rnone"] },
  { root: "top-btn-root", out: "top-refresh-buttons", names: ["bpr", "bnopr", "breuse", "bstale"] },
];

const cases = suites.flatMap((suite) => suite.names.map((ws) => [suite.out, ws, suite] as const));

/** Replace what differs per run: the clock, the temp root and the time a REST check ran. */
export const masked = (text: string, root: string, ws: string) => {
  const stamped = text.replace(/"at": \d+/g, '"at": 0').replaceAll(root, "<root>");

  return ws === "restopen" ? stamped.replace(/^ {2}"restCheckedAt": \d+,?$/m, (line) => line.replace(/\d+/, "0")) : stamped;
};

/** `titles.json` and `lineage.json` with their clocks masked. */
const storesOf = (meta: string) =>
  ["titles.json", "lineage.json"].map((name) => (existsSync(join(meta, name)) ? readFileSync(join(meta, name), "utf8").replace(/"at": \d+/g, '"at": 0') : "")).join("---\n");

test.each(cases)("%s %s", (_out, ws, suite) => {
  const dir = mkdtempSync(join(tmpdir(), "top-refresh-prs-"));
  const root = join(dir, "root");
  const bin = join(dir, "bin");
  cpSync(join(golden, suite.root), root, { recursive: true });
  mkdirSync(bin);

  for (const tool of ["gh", "jira"]) writeFileSync(join(bin, tool), readFileSync(join(golden, "top-pr-gh", tool)), { mode: 0o755 });
  const env = { ...process.env, OVERBRIDGE_ROOT: root, OVERBRIDGE_NAME: "", GH_FIXTURE: join(golden, "top-pr-gh"), PATH: `${bin}:${process.env.PATH}` };
  const run = Bun.spawnSync({ cmd: ["bun", cli, "top", "refresh", "--ws", ws], env, stdout: "pipe", stderr: "pipe" });

  const cache = readFileSync(join(root, ".overbridge", "top", `${ws}.json`), "utf8");
  const message: string | undefined = JSON.parse(cache).message;

  // the message row is also printed, as the panel's refresh button shows it
  expect({ code: run.exitCode, stdout: run.stdout.toString(), stderr: run.stderr.toString() }).toEqual({ code: 0, stdout: "", stderr: message === undefined ? "" : `${message}\n` });
  const written = masked(cache, root, ws);
  const file = join(golden, suite.out, `${ws}.json`);

  if (process.env.UPDATE_GOLDEN === "1") {
    mkdirSync(join(golden, suite.out), { recursive: true });
    writeFileSync(file, written);
  }

  expect(written).toBe(readFileSync(file, "utf8"));

  // the title and lineage caches the item read leaves beside it
  const stores = storesOf(join(root, ".overbridge"));
  const storesFile = join(golden, suite.out, `${ws}.stores.json`);

  if (process.env.UPDATE_GOLDEN === "1") writeFileSync(storesFile, stores);
  expect(stores).toBe(readFileSync(storesFile, "utf8"));
});
