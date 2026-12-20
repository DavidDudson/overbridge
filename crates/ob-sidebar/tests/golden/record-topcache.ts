// Records tests/golden/topcache.json from the TypeScript: run it from the repo root with `bun run crates/ob-sidebar/tests/golden/record-topcache.ts`.
import { writeFileSync } from "node:fs";
import { topCacheFault } from "../../../../src/top";
import { NOW, pick } from "./record-entries";

const FIELDS = ["headline", "title", "message", "prsOpen", "draftOnly", "prActiveAt", "merged", "restCheckedAt", "branches", "buttons", "priority", "priorityIcon", "buttonRuns", "links", "at"];
const VALUES: unknown[] = [null, "s", 1, 1.5, true, false, [], {}, "", 0];
const WHOLE: unknown[] = [null, "s", 1, true, [], [{}], {}, { links: [] }, { at: 1 }];
const base = () => ({ links: [], at: NOW });
const cases = [
  ...WHOLE.map((raw) => ({ raw })),
  { raw: base() },
  ...Array.from({ length: 220 }, () => {
    const raw: Record<string, unknown> = base();
    const hits = 1 + (pick([0, 0, 1]) as number);

    for (let n = 0; n < hits; n++) {
      const field = pick(FIELDS);
      const value = pick([...VALUES, undefined]);

      if (value === undefined) delete raw[field];
      else raw[field] = value;
    }

    return { raw };
  }),
].map(({ raw }) => ({ raw, fault: topCacheFault(raw as never) ?? null }));

writeFileSync(new URL("./topcache.json", import.meta.url), `${JSON.stringify({ cases })}\n`);
