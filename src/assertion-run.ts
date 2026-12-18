import { addedFile, type Finding, findAssertionProblems, GateMode, exitCodeFor, isCodeFile, isTestFile, renderFindings } from "./assertion-gate";
import { type FileDiff, parseDiff } from "./focused-diff";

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

/** `overbridge check --assertions`: the gate over the worktree's changes since it left `base`, new untracked files included. Returns the exit code. */
export function runAssertions(args: AssertionArgs, deps: AssertionDeps): number {
  if (args.mode === GateMode.Off) return 0;

  // the gate's own failure is not a finding: only mode `fail` turns it into a failed run
  const broken = (why: string) => {
    deps.log(`overbridge check --assertions: ${why}`);

    return args.mode === GateMode.Fail ? 1 : 0;
  };

  const mergeBase = deps.git(["merge-base", args.base, "HEAD"])?.trim();

  if (!mergeBase) return broken(`could not find where this branch left ${args.base}`);

  const diff = deps.git(["diff", "-U0", "--no-color", "-M", mergeBase]);

  if (diff === undefined) return broken(`git diff against ${mergeBase} failed`);

  const untracked = deps.git(["ls-files", "--others", "--exclude-standard"]);

  if (untracked === undefined) return broken("git ls-files failed");

  const files: FileDiff[] = parseDiff(diff);

  for (const path of untracked.split("\n").filter((p) => isTestFile(p) || isCodeFile(p))) {
    const text = deps.readFile(path);

    if (text !== undefined) files.push(addedFile(path, text));
  }

  const findings: Finding[] = findAssertionProblems(files, { helpers: args.helpers, read: (p) => (isTestFile(p) ? deps.readFile(p) : undefined) });

  deps.log(renderFindings(findings, args.mode));

  return exitCodeFor(findings, args.mode);
}
