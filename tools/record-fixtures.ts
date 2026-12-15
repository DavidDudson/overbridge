import { mkdirSync, rmSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { FIXTURES_DIR, mcpTable, record } from "./proto-fixtures";

// Regenerates the guard, hook and mcp fixtures (other folders under proto/fixtures have their own recorders): run it after a behaviour change, then review the diff.
// Record first: a case that throws must not leave the committed fixtures deleted.
const fixtures = await record();

for (const kind of ["guard", "hook", "mcp"]) rmSync(join(FIXTURES_DIR, kind), { recursive: true, force: true });

for (const f of fixtures) {
  const path = join(FIXTURES_DIR, f.path);
  mkdirSync(dirname(path), { recursive: true });
  writeFileSync(path, JSON.stringify(f.json, null, 2) + "\n");
}

writeFileSync(join(FIXTURES_DIR, "..", "mcp-tools.json"), JSON.stringify(mcpTable(), null, 2) + "\n");

console.log(`recorded ${fixtures.length} fixtures in ${FIXTURES_DIR}`);
