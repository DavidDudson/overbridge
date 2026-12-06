import { commandInvocations, flagValues, type Invocation, PROJECTS_FLAG, TARGETS_FLAG } from "./check-scope";
import { shellQuote } from "./util";

/** The exact `overbridge check` command an agent should run in place of a bare compile: built from the call the guard refused. Pure. */

/** Targets that compile: they go through `--graph-build`, one project at a time in dependency order, instead of one compound nx run. */
const BUILD_TARGET = /^(?:build|compile)(?:[:-].*)?$/;

const positionals = (args: readonly string[]) => args.filter((a) => !a.startsWith("-"));

/** How an nx call names what it builds, or undefined when it is no build: `run-many -t build -p a,b`, `run a:build`, `affected -t build`, `build a`. */
export interface NxBuild {
  target: string;
  projects?: string[];
  affected?: boolean;
  base?: string;
}

/** The only flags `--graph-build` can carry over; any other (`--configuration`, `--parallel`, `--skip-nx-cache`) means the call stays a plain check with its own arguments. */
const GRAPH_FLAG = /^(?:-t|--targets?|-p|--projects?|--base|--output-style)(?:=|$)/;

export function nxBuildOf(args: readonly string[]): NxBuild | undefined {
  const [sub, ...rest] = positionals(args);

  if (sub === undefined) return undefined;

  if (args.some((a) => a.startsWith("-") && !GRAPH_FLAG.test(a))) return undefined;

  const base = flagValues(args, /^--base(?:=(.*))?$/)?.[0];

  const only = (target: string, extra: { projects?: string[]; affected?: boolean } = {}) => {
    const out: NxBuild = { target, ...extra };

    if (base) out.base = base;

    return out;
  };

  if (sub === "run") {
    // `project:target[:configuration]`
    const [project, target, configuration] = (rest[0] ?? "").split(":");

    // a configuration (`web:build:production`) cannot be passed on
    return project && target && configuration === undefined && BUILD_TARGET.test(target) ? only(target, { projects: [project] }) : undefined;
  }

  if (sub === "run-many" || sub === "affected") {
    const target = (flagValues(args, TARGETS_FLAG) ?? []).find((t) => BUILD_TARGET.test(t)) ?? flagValues(args, /^--target(?:=(.*))?$/)?.find((t) => BUILD_TARGET.test(t));

    if (!target) return undefined;

    const projects = flagValues(args, PROJECTS_FLAG);

    const extra: Pick<NxBuild, "projects" | "affected"> = {};

    if (projects) extra.projects = projects;

    if (sub === "affected") extra.affected = true;

    return only(target, extra);
  }

  // `nx build app` is `nx run app:build`
  if (BUILD_TARGET.test(sub) && rest[0]) return only(sub, { projects: [rest[0]] });

  return undefined;
}

/** The words that run `inv` again, with the package manager and runner dropped where the check can run the program by name. */
export function wordsOf(inv: Invocation): string[] {
  if (inv.isPackageScript) return [inv.manager ?? "npm", ...(inv.managerFlags ?? []), "run", inv.program, ...inv.args];

  return [...inv.program.split(" "), ...inv.args];
}

/** `NAME=value` words for the front of the command: they set the check's own environment, so they cannot follow `--`. */
const envPrefix = (env: readonly string[]): string => env.map((w) => w.replace(/^([A-Za-z_]\w*)=(.*)$/s, (_, k: string, v: string) => `${k}=${shellQuote(v)}`)).join(" ");

/**
 * The check command for `cmd` (the refused Bash command): `overbridge check <repo> -- <words>`, or
 * `overbridge check <repo> --graph-build <target> ...` when it builds several projects at once. `unchecked` names the program the guard matched.
 */
export function suggestCheck(cmd: string, unchecked: string, repo: string): string | undefined {
  const inv = commandInvocations(cmd).find((i) => i.program === unchecked);

  if (!inv) return undefined;

  const build = inv.program === "nx" ? nxBuildOf(inv.args) : undefined;
  const lead = inv.env.length ? `${envPrefix(inv.env)} ` : "";
  const base = `${lead}overbridge check ${repo}`;

  if (build) {
    const parts = [`--graph-build ${shellQuote(build.target)}`];

    if (build.projects?.length) parts.push(`-p ${shellQuote(build.projects.join(","))}`);

    if (build.affected) parts.push(`--affected${build.base ? ` --base ${shellQuote(build.base)}` : ""}`);

    return `${base} ${parts.join(" ")}`;
  }

  return `${base} -- ${wordsOf(inv).map(shellQuote).join(" ")}`;
}
