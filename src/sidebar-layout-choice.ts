import { mkdirSync, readFileSync, renameSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { SIDEBAR_LAYOUTS, type SidebarLayout } from "./config";
import { metaDir } from "./paths";

/** Where the sidebar's view key keeps its compact or wide choice, so every tab's sidebar draws the same cards. */
export const layoutChoiceFile = (): string => join(metaDir(), "sidebar-layout");

/** The layout the view key last chose, or undefined when none was chosen or the file holds something else. */
export function readLayoutChoice(): SidebarLayout | undefined {
  try {
    const text = readFileSync(layoutChoiceFile(), "utf8").trim();

    return SIDEBAR_LAYOUTS.find((l) => l === text);
  } catch {
    return undefined;
  }
}

/** Save `layout` as the choice every sidebar reads; written through a rename so a reader never sees half a file. */
export function writeLayoutChoice(layout: SidebarLayout): void {
  const file = layoutChoiceFile();
  const tmp = `${file}.${process.pid}.tmp`;
  mkdirSync(metaDir(), { recursive: true });
  writeFileSync(tmp, `${layout}\n`);
  renameSync(tmp, file);
}
