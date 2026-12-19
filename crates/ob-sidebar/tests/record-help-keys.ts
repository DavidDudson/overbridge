// Records tests/golden/help_keys.json from the TypeScript help groups: run it from the repo root with `bun run crates/ob-sidebar/tests/record-help-keys.ts`.
import { writeFileSync } from "node:fs";
import { helpGroups } from "../../../src/help-keys";
import { ORCHESTRATION_TABS, orchestrationTab } from "../../../src/orchestration";

const panes = [undefined, ...ORCHESTRATION_TABS.flatMap((tab) => (tab.pane ? [tab.pane] : []))];
const faults = [undefined, "bad binding"];
const tabOf = (pane: string | undefined): string | undefined => (pane === undefined ? undefined : ORCHESTRATION_TABS.find((tab) => tab.pane === pane)?.tab);
const cases = panes.flatMap((pane) =>
  [false, true].flatMap((groupKey) =>
    faults.map((fault) => ({ pane: pane ?? null, groupKey, fault: fault ?? null, groups: helpGroups(tabOf(pane), undefined, { groupKey, ...(fault ? { fault } : {}) }) })),
  ),
);
void orchestrationTab;

writeFileSync(new URL("./golden/help_keys.json", import.meta.url), `${JSON.stringify({ cases })}\n`);
