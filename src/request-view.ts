// How a stored request reads to the person approving it. Drawn by overbridge from the stored fields, never by a model: the agent
// writes the argv and the reason, so each is shown escaped and the reason is labelled as the agent's. Pure.
import { effectiveStatus, PERMISSION_KIND, type RequestRecord, Status } from "./request-store";

/** `s` as one quoted token with every character outside printable ASCII written as a \u escape, so no lookalike or direction control hides in it. */
export const escapeArg = (s: string): string => JSON.stringify(s).replace(/[^\x20-\x7e]/g, (c) => "\\u" + c.charCodeAt(0).toString(16).padStart(4, "0"));

/** The argv, one element a line, numbered, so spaces inside an argument cannot pass for a boundary between two. */
export const argvLines = (argv: readonly string[]): string[] => argv.map((a, i) => `  [${i}] ${escapeArg(a)}`);

export function ageText(ms: number): string {
  const s = Math.max(0, Math.round(ms / 1000));

  return s < 90 ? `${s}s` : s < 5400 ? `${Math.round(s / 60)}m` : `${Math.round(s / 3600)}h`;
}

export const shortId = (id: string): string => id.slice(0, 8);

/** The origin line: tainted requests say why, and say what cannot be done with them. */
function originLines(r: Pick<RequestRecord, "tainted" | "taint">): string[] {
  if (!r.tainted) return ["origin     no outside text seen this turn; still read the command"];

  return [`origin     TAINTED: approve once only`, ...r.taint.map((t) => `             - ${escapeArg(t)}`)];
}

/** Every stored string is shown through `escapeArg`: the agent writes the reason, the folder and the taint text, and none may carry a terminal escape or a newline. */
export function describeRequest(r: RequestRecord, now: number): string[] {
  const status = effectiveStatus(r, now);
  const left = status === Status.Pending ? `, expires in ${ageText(r.expiresAt - now)}` : "";

  if (r.kind === PERMISSION_KIND) {
    return [
      "permission prompt (the agent's Claude asks to use this tool; allowing runs nothing here):",
      ...argvLines(r.argv),
      `folder     ${escapeArg(r.cwd)}`,
      `workspace  ${escapeArg(r.ws)}`,
      ...originLines(r),
      `status     ${status}${left}; unanswered, it is declined and the agent carries on with other work`,
      `request    ${r.id}`,
    ];
  }

  return [
    "command (exact argv, run with no shell):",
    ...argvLines(r.argv),
    `folder     ${escapeArg(r.cwd)}`,
    `workspace  ${escapeArg(r.ws)}`,
    ...originLines(r),
    `status     ${status}${left}, timeout ${Math.round(r.timeoutMs / 1000)}s`,
    "reason (written by the agent, not verified):",
    `  ${r.why === "" ? "(none)" : escapeArg(r.why)}`,
    `request    ${r.id}`,
  ];
}

/** Requests waiting, and how many of them are tainted. */
export interface Waiting {
  count: number;
  tainted: number;
}

/** The sidebar's count: requests the user has to decide (pending, or a sudo command shown to be run by hand), and whether any is tainted. */
export function waitingCount(records: readonly RequestRecord[], now: number): Waiting {
  const rows = records.filter((r) => [Status.Pending, Status.Manual].includes(effectiveStatus(r, now)));

  return { count: rows.length, tainted: rows.filter((r) => r.tainted).length };
}
