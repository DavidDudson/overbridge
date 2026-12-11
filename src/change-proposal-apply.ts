/**
 * What approving, denying and editing a proposal do to the working tree: `git apply` of its diff forward or backward, and the user's
 * editor opened at the change. The runners are injected, so the tests need no editor.
 */
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { ideFromEnv } from "./ide";
import { exec, run, type RunResult } from "./util";

export type GitRunner = (cmd: string[]) => RunResult;

const APPLY_TIMEOUT_MS = 30_000;

const defaultGit: GitRunner = (cmd) => run(cmd, { timeoutMs: APPLY_TIMEOUT_MS });

export const ApplyMode = { Apply: "apply", Revert: "revert", CheckApply: "check-apply", CheckRevert: "check-revert" } as const;

export type ApplyMode = (typeof ApplyMode)[keyof typeof ApplyMode];

/**
 * Runs the diff against the repo at `dir`; the error git gave, or undefined when it went through. Two comments proposed a line apart
 * each carry the other's lines as context, so a refusal is tried again asking for one line of context.
 */
export function applyDiff(dir: string, diff: string, mode: ApplyMode, git: GitRunner = defaultGit): string | undefined {
  const tmp = mkdtempSync(join(tmpdir(), "overbridge-propose-"));
  const patch = join(tmp, "change.patch");

  try {
    writeFileSync(patch, diff.endsWith("\n") ? diff : `${diff}\n`);

    const flags = [...(mode === ApplyMode.Revert || mode === ApplyMode.CheckRevert ? ["-R"] : []), ...(mode.startsWith("check") ? ["--check"] : [])];
    const attempt = (context: string[]) => git(["git", "-C", dir, "apply", "--recount", "--whitespace=nowarn", ...flags, ...context, patch]);
    const first = attempt([]);

    if (first.ok) return undefined;

    const second = attempt(["-C1"]);

    return second.ok ? undefined : (first.stderr || first.stdout || "git apply failed").split("\n")[0];
  } finally {
    rmSync(tmp, { recursive: true, force: true });
  }
}

const words = (s: string): string[] => s.trim().split(/\s+/).filter(Boolean);

/**
 * The command that opens `abs` at `line` and waits until the user is done, or undefined when no editor is set. `$OVERBRIDGE_IDE`
 * (the editor the top panel's button uses) first, then `$VISUAL` and `$EDITOR`; a terminal editor takes `+line`, a graphical one
 * its own `--wait`, since the result is read once it closes.
 */
export function editorCommand(env: Record<string, string | undefined>, abs: string, line: number): string[] | undefined {
  const ide = ideFromEnv(env.OVERBRIDGE_IDE);

  if (ide === "vscode") return ["code", "--wait", "--goto", `${abs}:${line}`];

  if (ide === "zed") return ["zed", "--wait", `${abs}:${line}`];

  const [head, ...lead] = words(env.VISUAL?.trim() || env.EDITOR?.trim() || "");

  if (!head) return undefined;

  const name = head.slice(head.lastIndexOf("/") + 1);

  if (/^(code|codium|cursor)$/.test(name)) return [head, ...lead, "--wait", "--goto", `${abs}:${line}`];

  if (name === "zed") return [head, ...lead, "--wait", `${abs}:${line}`];

  return [head, ...lead, `+${line}`, abs];
}

/** Opens the editor at the change; an error message when there is no editor or it failed. The caller has handed the terminal over. */
export function openEditor(abs: string, line: number, env: Record<string, string | undefined> = process.env, runCommand: (cmd: string[]) => number = (cmd) => exec(cmd)): string | undefined {
  const cmd = editorCommand(env, abs, line);

  if (!cmd) return "no editor: set $VISUAL or $EDITOR";

  const code = runCommand(cmd);

  return code === 0 ? undefined : `${cmd[0]} exited with ${code}`;
}
