// Rule-change proposals: an agent says what the guard or root config should allow and why, an admin workspace drafts a patch,
// and only the user applies it (`overbridge guard apply`). The patch is only ever applied to a temporary copy of the root
// config.yml, validated as a root config, shown as the diff it makes, and written after a confirmation. Pure but for the store files.
import { chmodSync, mkdirSync, readdirSync, readFileSync, renameSync, rmSync, writeFileSync } from "node:fs";
import { randomBytes } from "node:crypto";
import { join } from "node:path";
import { isNumber, isRecord, isString, type Json } from "./util";

export const ProposalStatus = { Proposed: "proposed", Drafted: "drafted", Applied: "applied", Rejected: "rejected" } as const;

export type ProposalStatus = (typeof ProposalStatus)[keyof typeof ProposalStatus];

export interface Proposal {
  v: 1;
  id: string;
  /** The workspace that asked. */
  ws: string;
  /** What the agent wants and why, in its words: shown to the user labelled as the agent's. */
  why: string;
  status: ProposalStatus;
  createdAt: number;
  /** A unified diff of the root config.yml, and the workspace that drafted it. */
  patch?: string;
  draftedBy?: string;
  decidedAt?: number;
}

/** The `overbridge guard` words that are not the PreToolUse hook. */
export const GUARD_SUBCOMMANDS = ["propose", "draft", "ls", "show", "apply", "reject"] as const;

export const isGuardSubcommand = (s: string | undefined): boolean => GUARD_SUBCOMMANDS.some((c) => c === s);

export const WHY_LIMIT = 2_000;
export const PATCH_LIMIT = 64 * 1024;
export const OPEN_LIMIT = 20;

/** The one file a patch may name. */
export const CONFIG_NAME = "config.yml";

export const proposalsDir = (meta: string): string => join(meta, "proposals");

const fileOf = (meta: string, id: string): string => join(proposalsDir(meta), `${id}.json`);

const ID_RE = /^[0-9a-f]{32}$/;

const isStatus = (v: Json | undefined): v is ProposalStatus => Object.values(ProposalStatus).some((s) => s === v);

/** A stored proposal, or undefined when the file is not one: nothing here trusts what is on disk. */
export function parseProposal(raw: Json): Proposal | undefined {
  if (!isRecord(raw) || raw.v !== 1 || !isString(raw.id) || !ID_RE.test(raw.id) || !isString(raw.ws) || !isString(raw.why) || !isStatus(raw.status) || !isNumber(raw.createdAt)) return undefined;
  const out: Proposal = { v: 1, id: raw.id, ws: raw.ws, why: raw.why, status: raw.status, createdAt: raw.createdAt };

  if (isString(raw.patch)) out.patch = raw.patch;

  if (isString(raw.draftedBy)) out.draftedBy = raw.draftedBy;

  if (isNumber(raw.decidedAt)) out.decidedAt = raw.decidedAt;

  return out;
}

export function readProposal(meta: string, id: string): Proposal | undefined {
  if (!ID_RE.test(id)) return undefined;

  try {
    return parseProposal(JSON.parse(readFileSync(fileOf(meta, id), "utf8")));
  } catch {
    return undefined;
  }
}

export function listProposals(meta: string): Proposal[] {
  try {
    return readdirSync(proposalsDir(meta))
      .filter((f) => f.endsWith(".json"))
      .flatMap((f) => {
        const p = readProposal(meta, f.slice(0, -5));

        return p ? [p] : [];
      })
      .toSorted((a, b) => a.createdAt - b.createdAt);
  } catch {
    return [];
  }
}

export function writeProposal(meta: string, p: Proposal): void {
  mkdirSync(proposalsDir(meta), { recursive: true, mode: 0o700 });
  const tmp = `${fileOf(meta, p.id)}.${process.pid}.tmp`;
  writeFileSync(tmp, JSON.stringify(p, null, 2) + "\n", { mode: 0o600 });
  chmodSync(tmp, 0o600);
  renameSync(tmp, fileOf(meta, p.id));
}

export type Made = { ok: true; proposal: Proposal } | { ok: false; reason: string };

export function createProposal(meta: string, input: { ws: string; why: string }, now: number): Made {
  const why = input.why.trim();

  if (!why) return { ok: false, reason: "say what rule should change and why (--why)" };

  if (why.length > WHY_LIMIT) return { ok: false, reason: `the reason is over ${WHY_LIMIT} characters` };

  if (listProposals(meta).filter((p) => p.status === ProposalStatus.Proposed || p.status === ProposalStatus.Drafted).length >= OPEN_LIMIT) return { ok: false, reason: `${OPEN_LIMIT} proposals are already open: the user has to apply or reject some first` };
  const proposal: Proposal = { v: 1, id: randomBytes(16).toString("hex"), ws: input.ws, why, status: ProposalStatus.Proposed, createdAt: now };
  writeProposal(meta, proposal);

  // no lock: when two proposals raced past the cap, the later one takes its own back
  const open = listProposals(meta).filter((p) => p.status === ProposalStatus.Proposed || p.status === ProposalStatus.Drafted);

  if (open.length > OPEN_LIMIT && open.toSorted((a, b) => a.createdAt - b.createdAt || a.id.localeCompare(b.id)).findIndex((p) => p.id === proposal.id) >= OPEN_LIMIT) {
    rmSync(fileOf(meta, proposal.id), { force: true });

    return { ok: false, reason: `${OPEN_LIMIT} proposals are already open: the user has to apply or reject some first` };
  }

  return { ok: true, proposal };
}

/** Why `patch` may not be applied at all, from its text alone: only a plain content change to the root config.yml. */
export function patchProblem(patch: string): string | undefined {
  if (!patch.trim()) return "the patch is empty";

  if (patch.length > PATCH_LIMIT) return `the patch is over ${PATCH_LIMIT / 1024} KiB`;

  if (patch.includes("\0")) return "the patch has a NUL byte";
  const lines = patch.split("\n");
  const headers = lines.filter((l) => l.startsWith("--- ") || l.startsWith("+++ "));

  if (headers.length === 0 || headers.length % 2 !== 0) return "the patch has no file headers";

  for (const h of headers) {
    const path = h.slice(4).split("\t")[0]!.trim();

    if (path !== `a/${CONFIG_NAME}` && path !== `b/${CONFIG_NAME}` && path !== CONFIG_NAME) return `the patch names ${JSON.stringify(path)}: it may only change ${CONFIG_NAME}`;
  }

  const forbidden = lines.find((l) => /^(rename |copy |old mode|new mode|deleted file|new file|GIT binary|Binary files|similarity index)/.test(l));

  return forbidden ? `the patch is not a plain content change (${forbidden.slice(0, 40)})` : undefined;
}

const BACKSLASH = String.fromCharCode(92);

/** Control and direction characters other than newline and tab, written as escapes, so text from an agent cannot move the cursor or fake a line. */
export const plainText = (s: string): string =>
  s.replace(/[\x00-\x08\x0b-\x1f\x7f-\x9f\u{2028}\u{2029}\u{202a}-\u{202e}\u{2066}-\u{2069}]/gu, (c) => `${BACKSLASH}u${c.charCodeAt(0).toString(16).padStart(4, "0")}`);

export interface PatchDeps {
  /** Apply `patch` to `current` (the config text) in a scratch folder; `ok: false` carries git's message. */
  apply: (current: string, patch: string) => { ok: true; text: string } | { ok: false; reason: string };
  /** Throws when `text` is not a valid root config. */
  validate: (text: string) => void;
  /** A unified diff from `before` to `after`. */
  diff: (before: string, after: string) => string;
}

export type Applied = { ok: true; text: string; diff: string } | { ok: false; reason: string };

/** The config the patch would make, checked as a root config, and the diff it makes against `current`. */
export function tryPatch(current: string, patch: string, deps: PatchDeps): Applied {
  const problem = patchProblem(patch);

  if (problem) return { ok: false, reason: problem };
  const applied = deps.apply(current, patch);

  if (!applied.ok) return { ok: false, reason: `the patch does not apply to the current ${CONFIG_NAME}: ${applied.reason}` };

  try {
    deps.validate(applied.text);
  } catch (e) {
    return { ok: false, reason: `the result is not a valid root config: ${e instanceof Error ? e.message : String(e)}` };
  }

  if (applied.text === current) return { ok: false, reason: "the patch changes nothing" };

  return { ok: true, text: applied.text, diff: deps.diff(current, applied.text) };
}
