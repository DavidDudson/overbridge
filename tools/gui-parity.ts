/**
 * `just gui-parity`: the tmux-parity table of docs/gui/parity.json. Prints the blocking rows the GUI does not yet match and
 * exits 1 while there are any, so it tells you whether `[gui] default` may ship as true.
 */
import { readFileSync } from "node:fs";
import { blockers, parseRows } from "./gui-parity-lib";

const open = blockers(parseRows(readFileSync("docs/gui/parity.json", "utf8")));

for (const row of open) console.log(`${row.id}: ${row.status}: ${row.note}`);

console.log(open.length === 0 ? "every blocking row is done: the GUI may be the default" : `${open.length} blocking row(s) open: keep [gui] default off`);

process.exit(open.length === 0 ? 0 : 1);
