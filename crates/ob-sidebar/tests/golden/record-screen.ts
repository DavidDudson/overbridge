// Records tests/golden/screen.json from the TypeScript sidebar's `paintFrame`: run it from the repo root with `TZ=Etc/GMT-5 bun run crates/ob-sidebar/tests/golden/record-screen.ts`.
import { writeFileSync } from "node:fs";
import { helpLines, panelRows, renderHelp, scrollHelp } from "../../../../src/help-panel";
import { bodyRowsFor, clampScroll, entryHeights, footerRows, footerToDraw, pinnedCount, pinnedRowsFor, renderSidebar, scrollFor } from "../../../../src/sidebar";
import { entry, next, NOW, pick } from "./record-entries";

if (new Date(0).getTimezoneOffset() !== -300) throw new Error("run with TZ=Etc/GMT-5");

const GROUPS = [
  { title: "Navigate", entries: [{ key: "j/k", word: "next / previous tab" }, { key: "1-9", word: "go to workspace" }] },
  { title: "Other", entries: [{ key: "?", word: "this help" }, { key: "q", word: "quit sidebar" }] },
];
const FOOTERS = [{ kind: "idle" }, { kind: "idle" }, { kind: "busy", id: "ENG-7" }, { kind: "error", message: "something went wrong" }] as const;
const FAULTS = [undefined, undefined, "poll fault", "a longer fault that has to be cut to fit the pane"] as const;

const sessions = Array.from({ length: 60 }, () => {
  const list = Array.from({ length: 1 + next(9) }, entry).sort((a, b) => Number(b.section === "orchestration") - Number(a.section === "orchestration"));
  const own = pick(list).tab;
  const helpOpen = next(3) === 0;
  let offset = 0;
  const draws = Array.from({ length: 6 }, () => {
    const height = 6 + next(40);
    const width = 14 + next(40);
    const footer = pick(FOOTERS);
    const inputFault = pick(FAULTS);
    const pollFault = pick(FAULTS);
    const view = {};
    const inner = Math.max(0, width - 4);
    const current = Math.max(0, list.findIndex((e) => e.tab === own));
    const heights = entryHeights(list, width, view);
    const pinned = pinnedCount(list);
    const picked = list[current];
    const drawn = footerToDraw(footer as never, inputFault, pollFault, picked?.section === "orchestration" ? picked.fault : undefined);
    const footerCount = footerRows(drawn, inner).length;
    const text = helpOpen ? helpLines(GROUPS, inner) : [];
    const helpCount = panelRows(helpOpen, height, text.length);
    const helpOffset = scrollHelp(0, 0, text.length, helpCount);
    const rows = bodyRowsFor(height, pinnedRowsFor(heights, pinned), footerCount, helpCount);
    const workspaceHeights = heights.slice(pinned);
    const scrolled = current >= pinned ? scrollFor(current - pinned, offset, workspaceHeights, rows) : offset;
    offset = clampScroll(scrolled, workspaceHeights, rows);
    const help = renderHelp(text, helpOffset, helpCount, width);
    const out = renderSidebar(list, current, { offset, height, width, limits: undefined, now: NOW, version: "v1", footer: drawn, view, help, workingHours: undefined, finished: [] });

    return { height, width, footer, inputFault: inputFault ?? null, pollFault: pollFault ?? null, offset, helpLines: text.length, helpRows: helpCount, rows: out };
  });

  return { list, own, helpOpen, draws };
});

writeFileSync(new URL("./screen.json", import.meta.url), `${JSON.stringify({ groups: GROUPS, sessions })}\n`);
