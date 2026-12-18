import { expect, test } from "bun:test";
import { cpSync, mkdirSync, mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

// `top refresh` over claimed PRs, with a `gh` that answers from files: crates/ob-cli/tests/top_refresh.rs replays the same workspaces against the
// Rust port. The goldens in crates/ob-cli/tests/golden/top-refresh-prs are what this CLI writes; run with UPDATE_GOLDEN=1 to record them again.
const golden = join(import.meta.dir, "..", "crates", "ob-cli", "tests", "golden");
const cli = join(import.meta.dir, "..", "src", "cli.ts");

const workspaces = ["single", "failing", "stack", "merged", "two", "restmerged", "restopen", "restrecent", "nourl", "ghitem", "ghnolineage", "jiraitem", "noid", "ghpr", "cached"];

/** Replace what differs per run: the clock, the temp root and the time a REST check ran. */
export const masked = (text: string, root: string, ws: string) => {
  const stamped = text.replace(/^ {2}"at": \d+,$/m, '  "at": 0,').replaceAll(root, "<root>");

  return ws === "restopen" ? stamped.replace(/^ {2}"restCheckedAt": \d+,?$/m, (line) => line.replace(/\d+/, "0")) : stamped;
};

/** `titles.json` and `lineage.json` with their clocks masked. */
const storesOf = (meta: string) =>
  ["titles.json", "lineage.json"].map((name) => readFileSync(join(meta, name), "utf8").replace(/"at": \d+/g, '"at": 0')).join("---\n");

test.each(workspaces)("%s", (ws) => {
  const dir = mkdtempSync(join(tmpdir(), "top-refresh-prs-"));
  const root = join(dir, "root");
  const bin = join(dir, "bin");
  cpSync(join(golden, "top-pr-root"), root, { recursive: true });
  mkdirSync(bin);
  for (const tool of ["gh", "jira"]) writeFileSync(join(bin, tool), readFileSync(join(golden, "top-pr-gh", tool)), { mode: 0o755 });
  const env = { ...process.env, OVERBRIDGE_ROOT: root, OVERBRIDGE_NAME: "", GH_FIXTURE: join(golden, "top-pr-gh"), PATH: `${bin}:${process.env.PATH}` };
  const run = Bun.spawnSync({ cmd: ["bun", cli, "top", "refresh", "--ws", ws], env, stdout: "pipe", stderr: "pipe" });

  const cache = readFileSync(join(root, ".overbridge", "top", `${ws}.json`), "utf8");
  const message: string | undefined = JSON.parse(cache).message;

  // the message row is also printed, as the panel's refresh button shows it
  expect({ code: run.exitCode, stdout: run.stdout.toString(), stderr: run.stderr.toString() }).toEqual({ code: 0, stdout: "", stderr: message === undefined ? "" : `${message}\n` });
  const written = masked(cache, root, ws);
  const file = join(golden, "top-refresh-prs", `${ws}.json`);

  if (process.env.UPDATE_GOLDEN === "1") {
    mkdirSync(join(golden, "top-refresh-prs"), { recursive: true });
    writeFileSync(file, written);
  }

  expect(written).toBe(readFileSync(file, "utf8"));

  // the title and lineage caches the item read leaves beside it
  const stores = storesOf(join(root, ".overbridge"));
  const storesFile = join(golden, "top-refresh-prs", `${ws}.stores.json`);

  if (process.env.UPDATE_GOLDEN === "1") writeFileSync(storesFile, stores);
  expect(stores).toBe(readFileSync(storesFile, "utf8"));
});
