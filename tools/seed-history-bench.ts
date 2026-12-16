// Seeds the history the history benches read into <root>/.overbridge: bun tools/seed-history-bench.ts <root> [workspaces=25] [turns=600]
import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { fileStore } from "../src/history";
import { asRecord, DAY, errors, NOW, usageStore, workspace } from "./perf-golden-gen";

// SAFETY: argv holds strings and `Number` maps the rest to numbers, in the order the tuple names them.
const [root = "", wsCount = 25, turns = 600] = [process.argv[2], ...process.argv.slice(3).map(Number)] as [string, number?, number?];
const meta = join(root, ".overbridge");

mkdirSync(meta, { recursive: true });

writeFileSync(join(root, "config.yml"), "version: 1\nrust:\n  cli: on\n");

const history = fileStore(join(meta, "history"), 1e10);
const usage = fileStore(join(meta, "usage-history"), 1e10);
const errs = fileStore(join(meta, "engine-errors"));

for (let i = 0; i < wsCount; i++) for (const rec of workspace("ws-" + i, NOW - 8 * DAY, turns, i % 3 === 0)) history.append("ws-" + i, asRecord(rec));

for (const [key, recs] of Object.entries(usageStore())) for (const rec of recs) usage.append(key, rec);

for (const e of errors()) errs.append("@engine", e);
