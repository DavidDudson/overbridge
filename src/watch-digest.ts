import { type PrContext } from "./pr-context";
import { ageText } from "./request-view";

/**
 * The digest the watch types into an agent's task: what the cached PR context bundle holds about the trigger, short enough that the
 * round trips it saves are not spent on a long prompt. Pure. The task is typed as one line (`flatLine`), so the digest is one line too.
 * Only bot-authored threads show comment text, as quoted data: a human's words never ride in an automated prompt. A CI log is
 * the contributor's own output, so no log text rides either: a failing check is named, and `pr_context` has its tail.
 */

/** The whole digest, in characters; longer is cut and says so. The full bundle stays on disk. */
export const MAX_DIGEST_CHARS = 1800;

const MAX_THREADS = 8;
const MAX_FAILING = 4;
const MAX_FILES = 8;
const SNIPPET_CHARS = 100;
const NAME_CHARS = 60;

/** What the trigger asked about, so a digest carries only the matching parts. */
export interface DigestWants {
  /** Review feedback: unresolved threads (and failing checks, since resolve-feedback gets CI green too). */
  feedback: boolean;
  conflict: boolean;
  ci: boolean;
}

export interface DigestSource {
  bundle: PrContext;
  /** Where the full bundle is on disk. */
  file: string;
  ageMs: number;
}

const flat = (s: string): string => s.replace(/[\x00-\x1f\x7f]+/g, " ").replace(/\s+/g, " ").trim();

const clip = (s: string, n: number): string => (s.length <= n ? s : s.slice(0, n - 1) + "…");

const more = (shown: number, total: number): string => (total > shown ? " (+" + (total - shown) + " more)" : "");

function threadsPart(b: PrContext): string {
  if (b.threads.length === 0) return "";

  const rows = b.threads.slice(0, MAX_THREADS).map((t) => {
    const where = t.path + (t.line === undefined ? "" : ":" + t.line) + (t.outdated ? " outdated" : "");
    const first = t.bot ? flat(t.comments[0]?.body ?? "").split(/(?<=[.!?])\s/)[0] ?? "" : "";

    return t.id + " " + where + " [" + (t.bot ? "bot " : "human ") + t.author + "]" + (first ? ' "' + clip(first, SNIPPET_CHARS) + '"' : "");
  });

  return "Unresolved threads (" + b.threads.length + "): " + rows.join("; ") + more(rows.length, b.threads.length) + ".";
}

function failingPart(b: PrContext): string {
  if (b.failing.length === 0) return "";

  const rows = b.failing.slice(0, MAX_FAILING).map((f) => clip(flat(f.name), NAME_CHARS));

  return "Failing checks (" + b.failing.length + "): " + rows.join("; ") + more(rows.length, b.failing.length) + ".";
}

function conflictPart(b: PrContext, ageMs: number): string {
  const c = b.conflict;

  if (!c.known) return "Conflicts not measured" + (c.reason ? ": " + flat(c.reason) : "") + ".";

  // the trigger says it conflicts now: a bundle that says otherwise is older than the base's move, not a contradiction to act on
  if (!c.conflicts) return "Bundle shows no conflict as of " + ageText(ageMs) + " ago; read it again with `fresh`.";
  const files = c.files ?? [];

  return "Behind " + c.behind + ", conflicts in " + files.slice(0, MAX_FILES).join(", ") + more(Math.min(files.length, MAX_FILES), files.length) + ".";
}

/**
 * The digest of `src` for `wants`, or undefined when it has nothing to say. The bundle's age is in it, so a stale read is visible,
 * and so is the way to the rest.
 */
export function digestOf(src: DigestSource, wants: DigestWants): string | undefined {
  const b = src.bundle;
  const parts: string[] = [];

  if (wants.feedback) parts.push(threadsPart(b));

  if (wants.feedback || wants.ci) parts.push(failingPart(b));

  // a feedback digest names conflicts only when the bundle found some; a conflict trigger always says what the bundle holds
  if (wants.conflict || (wants.feedback && b.conflict.known && b.conflict.conflicts)) parts.push(conflictPart(b, src.ageMs));

  const body = parts.filter(Boolean).join(" ");

  if (!body) return undefined;

  const tail = "Bundle read " + ageText(src.ageMs) + " ago at " + src.file + "; the rest, with log tails: `overbridge pr context` (the `pr_context` tool), `fresh` to read GitHub again.";
  const room = Math.max(0, MAX_DIGEST_CHARS - tail.length - 1);

  return (body.length <= room ? body : body.slice(0, room - 1) + "…") + " " + tail;
}
