import { mkdirSync, readFileSync, renameSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";

/**
 * The guard's nudge off per-item `gh` reads. An agent that runs `gh issue view` a dozen times, one call per number, pays a
 * network round trip, rate-limit points and transcript space each; `overbridge gh` reads any number of them in one query from
 * the server's cache. Pure over the command text and an injected store, so `check()` stays unit-testable.
 *
 * Two cases. A loop, `xargs` or chain of per-item reads in ONE command is clearly redundant and is refused with the exact bulk
 * command. A second read of the same kind within the window, in a separate call, is answered once with the bulk command and
 * then let through, so a legitimate single call is never blocked twice. Writes and reads with no bulk equivalent
 * (`--web`, `--comments`) are untouched.
 */

export const GhKind = { IssueView: "issue view", PrView: "pr view", IssueList: "issue list", PrList: "pr list", PrChecks: "pr checks", Search: "search" } as const;

export type GhKind = (typeof GhKind)[keyof typeof GhKind];

export interface GhRead {
  kind: GhKind;
  numbers: number[];
  /** `owner/name`, when the command named one. */
  repo?: string;
  /** `--head` branches of a `pr list`. */
  heads: string[];
  /** `--search` / the search words of a list or search. */
  search?: string;
  /** Whether the command asks for a PR's live state (mergeability, checks, review decision). */
  state: boolean;
  /** Inside a `for`/`while` loop or fed by `xargs`. */
  loop: boolean;
}

const READ = /(?:^|[\s;&|(`]|(?<=sh\s+-\w*c\s+['"]))gh\s+(issue|pr)\s+(view|list|checks)\b([^;&|\n]*)/g;
const SEARCH = /(?:^|[\s;&|(`]|(?<=sh\s+-\w*c\s+['"]))gh\s+search\s+(issues|prs)\b([^;&|\n]*)/g;
const LOOP = /(?:^|[;&|(\s])(?:for\s+\w+\s+in\b|while\b|until\b)|\bxargs\b|\bparallel\b/;
const SKIP_FLAGS = /(?:^|\s)(?:--web|-w|--comments|-c|--watch)(?:\s|$)/;
const STATE_FIELDS = /\b(?:mergeable|mergeStateStatus|statusCheckRollup|reviewDecision|reviewThreads)\b/;

const unquote = (s: string): string => s.replace(/^(["'])(.*)\1$/, "$2");

/** The numbers a loop's list names: `for n in 1 2 3`, `{4..9}`, `$(seq 4 9)`. */
export function loopNumbers(cmd: string): number[] {
  const m = /\bfor\s+\w+\s+in\s+([^;\n]+?)\s*(?:;|\n)\s*do\b/.exec(cmd);

  if (!m) return [];
  const out: number[] = [];
  const seq = /\$\(\s*seq\s+(\d+)\s+(\d+)\s*\)/.exec(m[1]!);
  const list = m[1]!.replace(/\$\([^)]*\)/g, " ");

  for (const tok of list.split(/\s+/)) {
    const range = /^\{(\d+)\.\.(\d+)\}$/.exec(tok);

    if (range) {
      for (let n = Number(range[1]); n <= Number(range[2]) && out.length < 200; n++) out.push(n);
    } else if (/^#?\d+$/.test(tok)) out.push(Number(tok.replace("#", "")));
  }

  if (seq) for (let n = Number(seq[1]); n <= Number(seq[2]) && out.length < 200; n++) out.push(n);

  return out;
}

/** The per-item reads `view` (the command with its data dropped) runs. `raw` is the command as typed, for quoted search text. */
export function ghReads(view: string, raw: string = view): GhRead[] {
  const loop = LOOP.test(view);
  const loopNums = loop ? loopNumbers(view) : [];
  const out: GhRead[] = [];

  for (const m of view.matchAll(READ)) {
    // SAFETY: READ only matches issue|pr followed by view|list|checks, and every such pair is a GhKind
    const kind = (m[1] + " " + m[2]) as GhKind;
    const args = m[3] ?? "";

    if (SKIP_FLAGS.test(" " + args + " ")) continue;
    // a closing quote of a `bash -c '...'` script is not part of the last word
    const tokens = args.trim().split(/\s+/).filter(Boolean).map((t) => t.replace(/['"]+$/, ""));
    const numbers: number[] = [];
    const heads: string[] = [];
    let repo: string | undefined;
    let search: string | undefined;

    for (let i = 0; i < tokens.length; i++) {
      const t = tokens[i]!;
      const next = tokens[i + 1];
      const eq = /^--(repo|head|search)=(.*)$/.exec(t);

      if (t === "--repo" || t === "-R" || eq?.[1] === "repo") repo = unquote(eq?.[2] ?? next ?? "");
      else if (t === "--head" || t === "-H" || eq?.[1] === "head") heads.push(unquote(eq?.[2] ?? next ?? ""));
      else if (t === "--search" || t === "-S" || eq?.[1] === "search") search = unquote(eq?.[2] ?? next ?? "");
      else if (!t.startsWith("-") && numbers.length === 0 && kind !== GhKind.PrList && kind !== GhKind.IssueList) {
        const n = /^#?(\d+)$/.exec(t)?.[1] ?? /\/(?:issues|pull)\/(\d+)/.exec(t)?.[1];

        if (n) numbers.push(Number(n));
      }
    }

    // a quoted search has spaces the word split above cut: read it from the command as typed
    if (search !== undefined) {
      const q = /(?:--search[= ]|-S )\s*("[^"]*"|'[^']*'|\S+)/.exec(raw)?.[1];

      if (q) search = unquote(q);
    }

    const read: GhRead = { kind, numbers: loop && numbers.length === 0 ? loopNums : numbers, heads: heads.filter(Boolean), state: STATE_FIELDS.test(args), loop };

    if (repo) read.repo = repo;

    if (search) read.search = search;
    out.push(read);
  }

  for (const m of view.matchAll(SEARCH)) out.push({ kind: GhKind.Search, numbers: [], heads: [], state: false, loop, search: (m[2] ?? "").replace(/--\S+(?:\s+\S+)?/g, "").trim() });

  return out;
}

const shown = (r: string | undefined): string => (r ? " --repo " + r : "");

/** The one `overbridge` command that replaces `reads`, which are all one kind. */
export function bulkCommand(reads: readonly GhRead[]): string {
  const first = reads[0]!;
  const repos = new Set(reads.map((r) => r.repo));
  const single = repos.size <= 1;
  const refs = [...new Map(reads.flatMap((r) => r.numbers.map((n) => [(single ? "" : (r.repo ?? "<owner/repo>") + "#") + n, n] as const))).keys()];
  const nums = refs.length ? refs.join(" ") : "<n>...";
  const repo = single ? shown(first.repo) : "";

  switch (first.kind) {
    case GhKind.IssueView:
      return "overbridge gh issues " + nums + repo;
    case GhKind.PrView:
      return reads.some((r) => r.state) ? "overbridge gh pr-state " + (refs.length ? refs.join(" ") : "") + repo : "overbridge gh issues " + nums + repo;
    case GhKind.PrChecks:
      return "overbridge pr-checks" + (first.numbers[0] ? " --pr " + first.numbers[0] : "");
    case GhKind.PrList: {
      const heads = [...new Set(reads.flatMap((r) => r.heads))];
      const search = reads.find((r) => r.search)?.search;

      if (heads.length) return "overbridge gh prs " + heads.map((h) => "--head " + h).join(" ") + repo;

      return "overbridge gh prs --search " + JSON.stringify(search ?? "<words>") + repo;
    }

    case GhKind.IssueList:
      return "overbridge gh search --type issues " + JSON.stringify(first.search ?? "<words>") + repo;
    default:
      return "overbridge gh search " + JSON.stringify(first.search ?? "<words>");
  }
}

const WHY = "one GraphQL call for any number of issues and PRs, served from the server's shared cache with its age shown (--fresh reads live), instead of a network round trip, rate-limit points and transcript space per item";

/** The refusal for per-item reads run in one command, or undefined. */
export function loopRefusal(reads: readonly GhRead[]): string | undefined {
  const byKind = new Map<GhKind, GhRead[]>();

  for (const r of reads) byKind.set(r.kind, [...(byKind.get(r.kind) ?? []), r]);

  for (const [kind, rs] of byKind) {
    const looped = rs.some((r) => r.loop);

    // a loop of lists or a chain of two lists asks for different things: only per-item kinds repeat
    if ((looped && kind !== GhKind.Search) || (rs.length >= 2 && (kind === GhKind.IssueView || kind === GhKind.PrView || kind === GhKind.PrChecks))) {
      return "gh " + kind + " " + (looped ? "in a loop" : "called " + rs.length + " times in one command") + " is one round trip per item. Read them together: `" + bulkCommand(rs) + "` (" + WHY + ")";
    }
  }

  return undefined;
}

/** What the guard remembers of a workspace's recent reads. */
export interface NudgeState {
  reads: { kind: GhKind; at: number; read: GhRead }[];
  /** When each kind was last nudged. */
  nudged: Partial<Record<GhKind, number>>;
}

export interface NudgeDeps {
  load: () => NudgeState | undefined;
  save: (s: NudgeState) => void;
  now: () => number;
  windowMs: number;
}

/**
 * A second per-item read of a kind within the window, in a separate call, is answered once with the bulk command; the retry
 * (and any further call in that window) goes through. Records `reads` either way.
 */
export function sequentialNudge(reads: readonly GhRead[], d: NudgeDeps): string | undefined {
  const now = d.now();
  const state = d.load() ?? { reads: [], nudged: {} };
  const live = state.reads.filter((r) => now - r.at <= d.windowMs);
  let message: string | undefined;

  for (const read of reads) {
    const prior = live.filter((r) => r.kind === read.kind && r.read.repo === read.repo);
    const nudged = state.nudged[read.kind];
    const fresh = nudged === undefined || now - nudged > d.windowMs;

    if (prior.length >= 1 && fresh && message === undefined) {
      message = "a second gh " + read.kind + " within " + Math.round(d.windowMs / 1000) + "s: ask for them together. `" + bulkCommand([...prior.map((p) => p.read), read]) + "` (" + WHY + "). Run the same gh call again if you need exactly that output; this is said once";
      state.nudged[read.kind] = now;
    }
  }

  d.save({ reads: [...live, ...reads.map((read) => ({ kind: read.kind, at: now, read }))].slice(-60), nudged: state.nudged });

  return message;
}

/** The nudge store: one small file per workspace under `dir`. A file that cannot be read or written means no nudge, never an error. */
export function fileStore(dir: string, ws: string): Pick<NudgeDeps, "load" | "save"> {
  const file = join(dir, ws + ".json");

  return {
    load: () => {
      try {
        // SAFETY: written by `save` below; a bad shape only skips the nudge
        return JSON.parse(readFileSync(file, "utf8")) as NudgeState;
      } catch {
        return undefined;
      }
    },
    save: (s) => {
      try {
        mkdirSync(dirname(file), { recursive: true });
        const tmp = file + "." + process.pid;
        writeFileSync(tmp, JSON.stringify(s));
        renameSync(tmp, file);
      } catch {
        // best effort
      }
    },
  };
}

/** The guard's whole decision for `view` (the command with its data dropped): a refusal text, or undefined to allow. */
export function ghNudge(view: string, raw: string, d: NudgeDeps): string | undefined {
  const reads = ghReads(view, raw);

  if (reads.length === 0) return undefined;

  return loopRefusal(reads) ?? sequentialNudge(reads, d);
}
