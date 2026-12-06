/**
 * `overbridge native-tools ls|coverage`: the table of tools that replace the CLI through Bash, and how much of the
 * history of Bash calls it catches. `coverage` is what decides when the ban can be the default: its share of calls
 * that could move, with `check` and `shell` (which stay Bash) apart.
 */
import { isJsonNumber, isJsonObject, isJsonString, parseJson } from "./json";
import { coverage, mcpName, STAYS_SHELL, TOOLS } from "./native-tools";
import { OverbridgeError } from "./util";

/** The share of movable calls at which the ban is the default. */
export const BAN_DEFAULT_SHARE = 0.9;

/** Calls per subcommand label from the rows of `overbridge history --by commands --json`: Bash rows whose label starts with `overbridge` or `ws`. */
export function labelCounts(historyJson: string) {
  const rows = parseJson(historyJson);
  const counts = new Map<string, number>();

  if (!Array.isArray(rows)) return {};

  for (const row of rows) {
    if (!isJsonObject(row) || row.source !== "bash" || !isJsonString(row.label) || !isJsonNumber(row.count)) continue;
    const m = /^(?:overbridge|ws)(?: (.+))?$/.exec(row.label);

    if (m?.[1]) counts.set(m[1], (counts.get(m[1]) ?? 0) + row.count);
  }

  return Object.fromEntries(counts);
}

/** The table, one tool per line. */
export const toolLines = (): string[] => [...TOOLS.map((t) => (mcpName(t.tool) + " [" + t.scope + "]").padEnd(48) + "overbridge " + t.cli.join(" ")), ...STAYS_SHELL.map((s) => "(stays Bash)".padEnd(48) + "overbridge " + s.cli + ": " + s.why)];

/** The coverage report for `counts`. */
export function coverageLines(counts: Readonly<Record<string, number>>): string[] {
  const c = coverage(counts);
  const pct = (c.share * 100).toFixed(1);
  const open = Object.entries(counts).filter(([label]) => coverage({ [label]: 1 }).open).sort((a, b) => b[1] - a[1]);

  return [
    "tools cover " + pct + "% of the " + (c.native + c.open) + " overbridge calls that could move (" + c.native + " covered, " + c.open + " not); " + c.shell + " more are check/shell, which stay Bash",
    c.share >= BAN_DEFAULT_SHARE ? "above " + BAN_DEFAULT_SHARE * 100 + "%: the ban is the default" : "below " + BAN_DEFAULT_SHARE * 100 + "%: keep the default at nudge until the open ones have tools",
    ...(open.length ? ["not covered: " + open.map(([l, n]) => l + " " + n).join(", ")] : []),
  ];
}

/** Resolves the exit code. `history` gives the `--by commands --json` text for a window in hours. */
export function nativeToolsCommand(args: string[], history: (hours: number) => string): number {
  const [sub, ...rest] = args;

  if (sub === "ls" && !rest.length) {
    console.log(toolLines().join("\n"));

    return 0;
  }

  if (sub === "coverage" && (!rest.length || (rest[0] === "--hours" && rest.length === 2 && Number(rest[1]) > 0))) {
    console.log(coverageLines(labelCounts(history(rest.length ? Number(rest[1]) : 720))).join("\n"));

    return 0;
  }

  throw new OverbridgeError("usage: overbridge native-tools ls\n       overbridge native-tools coverage [--hours n]");
}
