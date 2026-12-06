import { type Finding, findAssertionProblems, type GateMode, exitCodeFor, renderFindings, isTestFile } from "./assertion-gate";
import { parseDiff } from "./focused-diff";

export interface AssertionDeps {
  /** Runs git in the worktree and returns stdout; undefined when it fails. */
  git: (args: string[]) => string | undefined;
  readFile: (path: string) => string | undefined;
  log: (line: string) => void;
}

export interface AssertionArgs {
  base: string;
  mode: GateMode;
  helpers: readonly string[];
}

/** `overbridge check --assertions`: the gate over the worktree's changes since it left `base`. Returns the exit code. */
export function runAssertions(args: AssertionArgs, deps: AssertionDeps): number {
  if (args.mode === "off") return 0;

  const mergeBase = deps.git(["merge-base", args.base, "HEAD"])?.trim();

  if (!mergeBase) {
    deps.log(`overbridge check --assertions: could not find where this branch left ${args.base}`);

    return 1;
  }

  const diff = deps.git(["diff", "-U0", "--no-color", "-M", mergeBase]);

  if (diff === undefined) {
    deps.log("overbridge check --assertions: git diff failed");

    return 1;
  }

  const findings: Finding[] = findAssertionProblems(parseDiff(diff), { helpers: args.helpers, read: (p) => (isTestFile(p) ? deps.readFile(p) : undefined) });

  deps.log(renderFindings(findings, args.mode));

  return exitCodeFor(findings, args.mode);
}
