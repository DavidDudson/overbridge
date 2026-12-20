// Records tests/golden/statefile.json from the TypeScript: run it from the repo root with `bun run crates/ob-sidebar/tests/golden/record-statefile.ts`.
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { metaDir } from "../../../../src/paths";
import { tryReadState } from "../../../../src/state";

const root = mkdtempSync(join(tmpdir(), "statefile-"));
process.env.OVERBRIDGE_ROOT = root;
mkdirSync(metaDir(), { recursive: true });
const file = join(metaDir(), "state.json");
const TEXTS: (string | null)[] = [null, "null", "[]", "5", '"s"', "true", "{}", '{"version":1}', '{"workspaces":[]}', '{"workspaces":null}', '{"workspaces":"x"}', '{"workspaces":5}', '{"workspaces":{}}', '{"version":1,"workspaces":{"a":{"repos":{}}}}', '{"workspaces":{"a":1}}'];
const cases = TEXTS.map((text) => {
  rmSync(file, { force: true });

  if (text !== null) writeFileSync(file, text);
  const read = tryReadState();

  return { text, fault: read.fault ?? null, workspaces: Object.keys(read.state.workspaces ?? {}).length };
});

rmSync(root, { recursive: true, force: true });
writeFileSync(new URL("./statefile.json", import.meta.url), `${JSON.stringify({ cases })}\n`);
