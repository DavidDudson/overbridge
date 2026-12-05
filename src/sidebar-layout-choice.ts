import { mkdirSync, renameSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { SIDEBAR_LAYOUTS, type SidebarLayout } from "./config";
import { cachedRead } from "./gauge";
import { metaDir } from "./paths";
import type { Json } from "./util";
import { isCompact, toggledLayout } from "./sidebar-card";

/** Where the sidebar's view key keeps its compact or wide choice, so every tab's sidebar draws the same cards. */
export const layoutChoiceFile = (): string => join(metaDir(), "sidebar-layout.json");

const parseChoice = (raw: Json): SidebarLayout | undefined => SIDEBAR_LAYOUTS.find((l) => l === raw);

/** The layout the view key last chose, or undefined when none was chosen or the file holds something else. Read mtime-cached. */
export const readLayoutChoice = (): SidebarLayout | undefined => cachedRead(layoutChoiceFile(), parseChoice);

/** The layout a sidebar draws: the view key's choice, else `setting` from repos.toml. */
export const layoutOf = (choice: SidebarLayout | undefined, setting: SidebarLayout): SidebarLayout => choice ?? setting;

/**
 * Flip the layout every sidebar draws at `width`. When the flip lands on what `setting` already draws, the choice file
 * is removed, so `setting` (and `auto`'s switch on width) applies again.
 */
export function toggleLayoutChoice(setting: SidebarLayout, width: number): void {
  const next = toggledLayout(layoutOf(readLayoutChoice(), setting), width);

  if (isCompact(next, width) === isCompact(setting, width)) {
    rmSync(layoutChoiceFile(), { force: true });

    return;
  }

  const file = layoutChoiceFile();
  const tmp = `${file}.${process.pid}.tmp`;
  mkdirSync(metaDir(), { recursive: true });
  writeFileSync(tmp, JSON.stringify(next));
  renameSync(tmp, file);
}
