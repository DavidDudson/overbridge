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

/** A step's value, or the failure result that stops the run. */
type Guarded<T> = { value: T } | { failure: BeginResult };

const failed = (step: BeginStep, error: string, done: BeginStep[], next: string): BeginResult => ({ ok: false, step, error, done, next });

/** Run the steps in order; a throw from a step is that step's failure. */
export function beginSkill(deps: BeginDeps, o: BeginOptions): BeginResult {
  const done: BeginStep[] = [];
  const phases = [...new Set(o.phases ?? [])];
  const keys = [...new Set([...DEFAULT_CONFIG_KEYS, ...(o.configKeys ?? [])])];

  const guarded = <T>(step: BeginStep, next: string, fn: () => T): Guarded<T> => {
    try {
      return { value: fn() };
    } catch (e) {
      return { failure: failed(step, e instanceof Error ? e.message : String(e), done, next) };
    }
  };

  const prereqs = guarded("prereqs", "overbridge prereqs", deps.prereqs);

  if ("failure" in prereqs) return prereqs.failure;

  if (prereqs.value.length) return failed("prereqs", prereqs.value.join("; "), done, "overbridge prereqs");
  done.push("prereqs");

  const who = guarded("whoami", "overbridge whoami", deps.workspace);

  if ("failure" in who) return who.failure;

  if (!who.value) return failed("whoami", "not inside a workspace", done, "overbridge whoami");
  done.push("whoami");
  const workspace = who.value;

  const claim = guarded("claim", "overbridge status", () => deps.claims(workspace));

  if ("failure" in claim) return claim.failure;
  done.push("claim");

  const ext: Record<string, string> = {};

  for (const phase of phases) {
    const text = guarded("ext", `overbridge ext ${o.skill} ${phase}`, () => deps.ext(o.skill, phase));

    if ("failure" in text) return text.failure;

    if (text.value) ext[phase] = text.value;
  }

  done.push("ext");

  const config: Record<string, string | null> = {};

  for (const key of keys) {
    const read = guarded("config", `overbridge config get ${key}`, () => deps.config(key));

    if ("failure" in read) return read.failure;
    config[key] = read.value ?? null;
  }

  return { ok: true, workspace, claim: claim.value, ext, config };
}

/** `--phase a,b` (or repeated) as a list of phase names. */
export const splitList = (values: readonly string[]): string[] => values.flatMap((v) => v.split(",").flatMap((w) => (w.trim() ? [w.trim()] : [])));
