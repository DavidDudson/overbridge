import { createHash } from "node:crypto";
import { existsSync, mkdirSync, readdirSync, readFileSync, statSync, writeFileSync } from "node:fs";
import { basename, extname, join } from "node:path";
import type { CheckRecord } from "./history";
import { handoffDir } from "./handoff";
import { historyStore } from "./history";
import { agentDirOf } from "./layout";
import { PLANS_DIR, metaDir, orchestrationPlansDir, worktreePath, wsTmpPath } from "./paths";
import { stripControl } from "./term";
import { isIceboxed, readState, tryReadState } from "./state";
import { isNumber, isRecord, isString, type Json } from "./util";

/**
 * What a workspace writes for the user besides code: plans, handoffs, review reports, PR bodies, check results and
 * scratch notes. Nothing is stored for the files the agent already writes somewhere (plan mode's folder, the handoff
 * folder, the workspace's TMPDIR); `scanWorkspace` finds them. Content with no file of its own (a PR body, a test plan)
 * is registered with `overbridge artifacts add` into `<meta>/artifacts/<ws>/`.
 */

export const ArtifactKind = {
  Plan: "plan",
  TestPlan: "test-plan",
  Handoff: "handoff",
  Review: "review",
  PrBody: "pr-body",
  Check: "check",
  Scratch: "scratch",
} as const;

export type ArtifactKind = (typeof ArtifactKind)[keyof typeof ArtifactKind];

export const ARTIFACT_KINDS: readonly ArtifactKind[] = Object.values(ArtifactKind);

export const isArtifactKind = (s: string): s is ArtifactKind => ARTIFACT_KINDS.some((k) => k === s);

/** Kinds `artifacts add` may register; the rest are found by scanning. */
export const REGISTERABLE: readonly ArtifactKind[] = [ArtifactKind.PrBody, ArtifactKind.TestPlan, ArtifactKind.Plan, ArtifactKind.Scratch];

export interface Artifact {
  /** Unique within a workspace; `<ws>:<id>` is unique everywhere. */
  id: string;
  ws: string;
  kind: ArtifactKind;
  title: string;
  /** Epoch ms of the file's last write, or of the check run's end. */
  at: number;
  /** Where it came from: `plan mode`, `handoff`, `tmp`, `registered`, `mob-review`, `check`. */
  source: string;
  /** The file holding it; absent for a check run, whose `body` is built from history. */
  path?: string;
  body?: string;
}

/** How many recent check runs show as artifacts. */
const CHECK_LIMIT = 10;

/** File types a scratch folder or plan folder contributes. */
const TEXT_EXTS: ReadonlySet<string> = new Set([".md", ".txt"]);

const idOf = (key: string) => createHash("sha1").update(key).digest("hex").slice(0, 8);

/** The first heading, else the first non-blank line (cut to 80 columns), else `fallback`. */
export function titleOf(contents: string, fallback: string): string {
  const lines = contents.split("\n").map((l) => stripControl(l).trim()).filter(Boolean);
  const heading = lines.find((l) => /^#{1,6}\s+\S/.test(l));
  const line = (heading ?? lines.find((l) => !l.startsWith("```") && l !== "---") ?? "").replace(/^#{1,6}\s+/, "").replace(/[*_`]/g, "");

  return (line || fallback).slice(0, 80);
}

/** A scratch file's kind from its name: a test plan, a handoff, a PR body, else scratch. */
export function kindOfName(name: string): ArtifactKind {
  const n = name.toLowerCase();

  if (/test[-_ ]?plan/.test(n)) return ArtifactKind.TestPlan;

  if (n.includes("handoff")) return ArtifactKind.Handoff;

  if (/pr[-_ ]?(body|description)/.test(n)) return ArtifactKind.PrBody;

  return ArtifactKind.Scratch;
}

/** Where scanning looks; tests replace it. */
export interface ArtifactDeps {
  handoffDir: (ws: string) => string;
  /** Folders holding plan-mode plans for `ws`. */
  planDirs: (ws: string) => string[];
  tmpDir: (ws: string) => string;
  registeredDir: (ws: string) => string;
  checks: (ws: string) => CheckRecord[];
  workspaces: () => string[];
}

export const ORCHESTRATOR = "@root";

/** The workspaces with something to list: every live one in state, plus the orchestrator. */
function stateWorkspaces(): string[] {
  const { workspaces } = tryReadState().state;

  return [ORCHESTRATOR, ...Object.entries(workspaces).filter(([, w]) => !isIceboxed(w)).map(([name]) => name)];
}

const registeredDirOf = (ws: string) => join(metaDir(), "artifacts", ws);

const defaultArtifactDeps = (): ArtifactDeps => ({
  handoffDir,
  planDirs: (ws) => {
    if (ws === ORCHESTRATOR) return [orchestrationPlansDir()];
    const repos = Object.keys(readState().workspaces[ws]?.repos ?? {});

    // plans sit under the folder the agent starts in; the worktrees are listed too since a re-bound agent may have moved
    return [...new Set([join(agentDirOf(ws), PLANS_DIR), ...repos.map((r) => join(worktreePath(ws, r), PLANS_DIR))])];
  },
  tmpDir: wsTmpPath,
  registeredDir: registeredDirOf,
  checks: (ws) => historyStore().read(ws, Date.now() - 7 * 24 * 3600 * 1000).filter((r): r is CheckRecord => r.kind === "check"),
  workspaces: stateWorkspaces,
});

const mtime = (file: string): number => {
  try {
    return statSync(file).mtimeMs;
  } catch {
    return 0;
  }
};

const readText = (file: string): string => {
  try {
    return readFileSync(file, "utf8");
  } catch {
    return "";
  }
};

const entries = (dir: string): string[] => {
  try {
    return readdirSync(dir).toSorted();
  } catch {
    return [];
  }
};

/** Files of `dir` with a text extension, as artifacts of `kind`. */
function filesIn(ws: string, dir: string, kind: (name: string) => ArtifactKind, source: string): Artifact[] {
  return entries(dir)
    .filter((f) => TEXT_EXTS.has(extname(f)))
    .flatMap((f): Artifact[] => {
      const path = join(dir, f);

      try {
        const st = statSync(path);

        // a file removed between the listing and here is skipped, not a failure of the whole scan
        return st.isFile() ? [{ id: idOf(path), ws, kind: kind(f), title: titleOf(readText(path), f), at: st.mtimeMs, source, path }] : [];
      } catch {
        return [];
      }
    });
}

/** A mob-review scratch folder (`aggregate.json` beside `plan.json`) as one review artifact. */
function reviewIn(ws: string, dir: string): Artifact | undefined {
  const path = join(dir, "aggregate.json");
  const at = mtime(path);

  if (!at) return undefined;
  const found = parseAggregate(readText(path))?.findings.length;

  return { id: idOf(path), ws, kind: ArtifactKind.Review, title: `mob-review report${found === undefined ? "" : ` · ${found} finding${found === 1 ? "" : "s"}`}`, at, source: "mob-review", path };
}

/** The parts of `aggregate.json` the viewer shows. */
interface Report {
  table: string;
  notes: string[];
  findings: { severity: string; summary: string; file: string; line: string; persona: string; category: string; detail: string; suggestion: string }[];
}

const jsonString = (v: Json | undefined): string => (isString(v) ? v : isNumber(v) ? String(v) : "");

/** `aggregate.json` read at the file boundary; undefined when it is not a report. */
function parseAggregate(raw: string): Report | undefined {
  try {
    const v: Json = JSON.parse(raw);

    if (!isRecord(v) || !Array.isArray(v.findings)) return undefined;

    return {
      table: jsonString(v.table),
      notes: Array.isArray(v.notes) ? v.notes.map(jsonString) : [],
      findings: v.findings.filter(isRecord).map((f) => ({
        severity: jsonString(f.severity),
        summary: jsonString(f.summary),
        file: jsonString(f.file),
        line: jsonString(f.line),
        persona: jsonString(f.persona),
        category: jsonString(f.category),
        detail: jsonString(f.detail),
        suggestion: jsonString(f.suggestion),
      })),
    };
  } catch {
    return undefined;
  }
}

/** A check run as the text the viewer shows. */
function renderCheck(r: CheckRecord): string {
  const status = r.killed ? "stopped" : r.exit === 0 ? "passed" : `failed (exit ${r.exit})`;

  return [
    `# ${r.command} · ${status}`,
    "",
    `- repo: ${r.repo}`,
    `- command: \`${r.full ?? r.command}\``,
    `- ran: ${(r.runMs / 1000).toFixed(1)}s, queued ${(r.queuedMs / 1000).toFixed(1)}s`,
    `- ended: ${new Date(r.at).toISOString()}`,
  ].join("\n");
}

function checksOf(ws: string, deps: ArtifactDeps): Artifact[] {
  return deps
    .checks(ws)
    .toSorted((a, b) => b.at - a.at)
    .slice(0, CHECK_LIMIT)
    .map((r) => {
      const body = renderCheck(r);

      return { id: `check-${r.at}-${idOf(`${r.repo} ${r.full ?? r.command}`).slice(0, 4)}`, ws, kind: ArtifactKind.Check, title: titleOf(body, r.command), at: r.at, source: "check", body };
    });
}

/** Every artifact of `ws`, newest first. */
export function scanWorkspace(ws: string, deps: ArtifactDeps = defaultArtifactDeps()): Artifact[] {
  const tmp = deps.tmpDir(ws);

  const reviews = entries(tmp).flatMap((d) => {
    const found = existsSync(join(tmp, d, "plan.json")) ? reviewIn(ws, join(tmp, d)) : undefined;

    return found ? [found] : [];
  });

  const all = [
    ...filesIn(ws, deps.handoffDir(ws), () => ArtifactKind.Handoff, "handoff"),
    ...deps.planDirs(ws).flatMap((d) => filesIn(ws, d, () => ArtifactKind.Plan, "plan mode")),
    ...filesIn(ws, deps.registeredDir(ws), kindOfRegistered, "registered"),
    ...filesIn(ws, tmp, kindOfName, "tmp"),
    ...reviews,
    ...checksOf(ws, deps),
  ];

  return all.toSorted((a, b) => b.at - a.at);
}

/** Artifacts of `ws`, or of every workspace when it is undefined; newest first. */
export function scanArtifacts(ws: string | undefined, deps: ArtifactDeps = defaultArtifactDeps()): Artifact[] {
  return (ws === undefined ? deps.workspaces() : [ws]).flatMap((w) => {
    try {
      return scanWorkspace(w, deps);
    } catch {
      // one workspace that cannot be read leaves the others listed
      return ws === undefined ? [] : scanWorkspace(w, deps);
    }
  }).toSorted((a, b) => b.at - a.at);
}

/** The text of an artifact: its file, with a review's JSON turned into its report. */
export function artifactText(a: Artifact): string {
  if (a.body !== undefined) return a.body;

  const text = a.path ? readText(a.path) : "";

  if (a.kind === ArtifactKind.Review) {
    const agg = parseAggregate(text);

    if (agg) return renderReview(agg);
  }

  return text;
}

function renderReview(agg: Report): string {
  const out = ["# mob-review report", "", agg.table, "", ...agg.notes.map((n) => `- ${n}`)];

  for (const f of agg.findings) {
    out.push("", `## [${f.severity}] ${f.summary}`, `${f.file}:${f.line} · ${f.persona} · ${f.category}`, "", f.detail, "", ...(f.suggestion ? [`Suggestion: ${f.suggestion}`] : []));
  }

  return out.join("\n");
}

/** Find one artifact: `<ws>:<id>`, a listed artifact's path, or an id or id prefix that matches exactly one artifact. */
export function findArtifact(ref: string, all: readonly Artifact[]): Artifact | undefined {
  const exact = all.find((a) => `${a.ws}:${a.id}` === ref || a.path === ref);

  if (exact) return exact;
  const bare = all.filter((a) => a.id === ref || a.id.startsWith(ref));

  return bare.length === 1 ? bare[0] : undefined;
}

const slug = (s: string) => s.toLowerCase().replace(/[^a-z0-9]+/g, "-").replace(/^-|-$/g, "").slice(0, 40) || "artifact";

/** What `registerArtifact` writes: its kind, a title for the heading and file name, and the text. */
export interface RegisteredContent {
  kind: ArtifactKind;
  title: string;
  text: string;
}

/** Register content as an artifact of `ws` and return its file. A `title` with no heading in the text is added as one. */
export function registerArtifact(ws: string, content: RegisteredContent, now = Date.now(), deps: Pick<ArtifactDeps, "registeredDir"> = defaultArtifactDeps()): string {
  const { kind, title, text } = content;
  const dir = deps.registeredDir(ws);
  mkdirSync(dir, { recursive: true, mode: 0o700 });
  const body = /^#{1,6}\s+\S/m.test(text) || !title ? text : `# ${title}\n\n${text}`;
  const file = join(dir, `${now}~${kind}-${slug(title || titleOf(text, kind))}.md`);
  writeFileSync(file, body.endsWith("\n") ? body : `${body}\n`, { mode: 0o600 });

  return file;
}

/** The kind a registered file's name carries (`<ms>~<kind>-<slug>.md`); longest kind name first so `test-plan` beats `plan`. */
export function kindOfRegistered(file: string): ArtifactKind {
  const rest = basename(file).replace(/^\d+~/, "");

  return [...ARTIFACT_KINDS].toSorted((a, b) => b.length - a.length).find((k) => rest.startsWith(`${k}-`)) ?? ArtifactKind.Scratch;
}
