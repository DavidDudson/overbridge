/**
 * `overbridge skill begin <skill> [--phase a,b]`: what a skill's preamble reads, in one call. Pure over injected steps,
 * so a test needs no workspace. Read-only, so a rerun gives the same answer; the first failing step stops it and says
 * which steps passed and the exact command that goes next.
 */

/** The config key every skill reads; `--config` adds more. */
export const DEFAULT_CONFIG_KEYS: readonly string[] = ["project-management.name"];

export type BeginStep = "prereqs" | "whoami" | "claim" | "ext" | "config";

export interface ClaimView {
  repo: string;
  branch: string;
  pr?: number;
}

export interface BeginDeps {
  /** Missing required skills, empty when fine. */
  prereqs(): string[];
  /** The workspace for this session. */
  workspace(): string | undefined;
  /** This workspace's claims. */
  claims(workspace: string): ClaimView[];
  /** The extension text for a phase, "" when none. */
  ext(skill: string, phase: string): string;
  /** A config value, undefined when unset. */
  config(key: string): string | undefined;
}

export type BeginResult =
  | { ok: true; workspace: string; claim: ClaimView[]; ext: Record<string, string>; config: Record<string, string | null> }
  | { ok: false; step: BeginStep; error: string; done: BeginStep[]; next: string };

export interface BeginOptions {
  skill: string;
  phases?: readonly string[];
  configKeys?: readonly string[];
}

const failed = (step: BeginStep, error: string, done: BeginStep[], next: string): BeginResult => ({ ok: false, step, error, done, next });

/** Run the steps in order; a throw from a step is that step's failure. */
export function beginSkill(deps: BeginDeps, o: BeginOptions): BeginResult {
  const done: BeginStep[] = [];
  const phases = [...new Set(o.phases ?? [])];
  const keys = [...new Set([...DEFAULT_CONFIG_KEYS, ...(o.configKeys ?? [])])];

  const guarded = <T>(step: BeginStep, next: string, fn: () => T): { v: T } | { r: BeginResult } => {
    try {
      return { v: fn() };
    } catch (e) {
      return { r: failed(step, e instanceof Error ? e.message : String(e), done, next) };
    }
  };

  const pre = guarded("prereqs", "overbridge prereqs", deps.prereqs);

  if ("r" in pre) return pre.r;

  if (pre.v.length) return failed("prereqs", pre.v.join("; "), done, "overbridge prereqs");
  done.push("prereqs");

  const who = guarded("whoami", "overbridge whoami", deps.workspace);

  if ("r" in who) return who.r;

  if (!who.v) return failed("whoami", "not inside a workspace", done, "overbridge whoami");
  done.push("whoami");
  const workspace = who.v;

  const claim = guarded("claim", "overbridge status", () => deps.claims(workspace));

  if ("r" in claim) return claim.r;
  done.push("claim");

  const ext: Record<string, string> = {};

  for (const phase of phases) {
    const t = guarded("ext", `overbridge ext ${o.skill} ${phase}`, () => deps.ext(o.skill, phase));

    if ("r" in t) return t.r;

    if (t.v) ext[phase] = t.v;
  }

  done.push("ext");

  const config: Record<string, string | null> = {};

  for (const key of keys) {
    const c = guarded("config", `overbridge config get ${key}`, () => deps.config(key));

    if ("r" in c) return c.r;
    config[key] = c.v ?? null;
  }

  return { ok: true, workspace, claim: claim.v, ext, config };
}

/** `--phase a,b` (or repeated) as a list of phase names. */
export const splitList = (values: readonly string[]): string[] => values.flatMap((v) => v.split(",").flatMap((w) => (w.trim() ? [w.trim()] : [])));
