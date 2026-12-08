import { appendFileSync, mkdirSync, rmSync, statSync, writeFileSync } from "node:fs";
import { join } from "node:path";

/** How many Bash calls inside one REPL call before the advice. */
export const CHAIN_AT = 30;

/** A chain with no call for this long is a REPL call that never reported its end. */
export const STALE_MS = 10 * 60_000;

/** The advice text. Its example is a call the native tool table accepts (a test checks it). */
export const CHAIN_ADVICE =
  "This REPL script has made " + CHAIN_AT + " Bash calls. A loop of Bash calls pays a process and a hook round trip each; one bulk tool call answers the same question. " +
  "Use mcp__overbridge__gh_issues for several issues or PRs, mcp__overbridge__item_brief for one item, mcp__overbridge__pr_status for a PR and mcp__overbridge__status (all: true) for every workspace. " +
  'Example: mcp__overbridge__gh_issues {"numbers":[12,34],"repo":"acme/app"}. Advice only; the script keeps running.';

/**
 * The hook's decision for one event. A REPL call starting opens a chain: an empty file that each finished Bash call appends one
 * byte to (an append is atomic, so scripts that run `$` in parallel from separate hook processes lose no count), and the call
 * that sees the `CHAIN_AT`th byte claims an exclusive marker, so exactly one advises. A REPL call ending, a new prompt or a
 * Stop closes it. Returns the advice, or undefined. Any file error means no advice.
 */
export function chainAdviceFor(event: string, tool: string | undefined, dir: string, ws: string, now: number = Date.now()): string | undefined {
  const chain = join(dir, ws + ".chain");
  const advised = join(dir, ws + ".advised");

  try {
    if (tool === "REPL" && event === "PreToolUse") {
      mkdirSync(dir, { recursive: true });
      writeFileSync(chain, "");
      rmSync(advised, { force: true });
    } else if ((tool === "REPL" && (event === "PostToolUse" || event === "PostToolUseFailure")) || event === "UserPromptSubmit" || event === "Stop") rmSync(chain, { force: true });
    else if (tool === "Bash" && (event === "PostToolUse" || event === "PostToolUseFailure")) {
      if (now - statSync(chain).mtimeMs > STALE_MS) return undefined;

      appendFileSync(chain, "x");

      if (statSync(chain).size < CHAIN_AT) return undefined;

      writeFileSync(advised, "", { flag: "wx" });

      return CHAIN_ADVICE;
    }
  } catch {
    // best effort: no chain (ENOENT), an advice already given (EEXIST) or an unwritable folder all mean no advice
  }

  return undefined;
}

/** What the agent hook calls. Off when `OVERBRIDGE_NO_REPL_CHAIN_NUDGE` is set. */
export function hookChainAdvice(event: string, tool: string | undefined, metaDir: string, ws: string, env: NodeJS.ProcessEnv = process.env): string | undefined {
  if (env.OVERBRIDGE_NO_REPL_CHAIN_NUDGE) return undefined;

  return chainAdviceFor(event, tool, join(metaDir, "repl-chain"), ws);
}
