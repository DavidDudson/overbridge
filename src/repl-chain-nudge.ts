import { mkdirSync, readFileSync, renameSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { isJsonBoolean, isJsonNumber, isJsonObject, parseJson } from "./json";

/** How many Bash calls inside one REPL call before the advice. */
export const CHAIN_AT = 30;

/** A chain that saw no call for this long is a REPL call that never reported its end. */
const STALE_MS = 10 * 60_000;

/** What the hook remembers of the REPL call a workspace is running. */
export interface ChainState {
  active: boolean;
  count: number;
  advised: boolean;
  at: number;
}

export interface ChainDeps {
  load: () => ChainState | undefined;
  save: (s: ChainState) => void;
  now: () => number;
}

/** The advice text. Its example is a call the native tool table accepts (a test checks it). */
export const CHAIN_ADVICE =
  "This REPL script has made " + CHAIN_AT + " Bash calls. A loop of Bash calls pays a process and a hook round trip each; one bulk tool call answers the same question. " +
  "Use mcp__overbridge__gh_issues for several issues or PRs, mcp__overbridge__item_brief for one item, mcp__overbridge__pr_status for a PR and mcp__overbridge__status (all: true) for every workspace. " +
  'Example: mcp__overbridge__gh_issues {"numbers":[12,34],"repo":"acme/app"}. Advice only; the script keeps running.';

/**
 * The hook's decision for one event: a REPL call starting or ending, or a Bash call finishing. Returns the advice on the
 * `CHAIN_AT`th Bash call of a REPL call, once, else undefined.
 */
export function chainAdviceFor(event: string, tool: string | undefined, d: ChainDeps): string | undefined {
  const now = d.now();

  if (tool === "REPL") {
    if (event === "PreToolUse") d.save({ active: true, count: 0, advised: false, at: now });
    else if (event === "PostToolUse" || event === "PostToolUseFailure") d.save({ active: false, count: 0, advised: false, at: now });

    return undefined;
  }

  if (event !== "PostToolUse" || tool !== "Bash") return undefined;

  const s = d.load();

  if (!s?.active || now - s.at > STALE_MS) return undefined;

  const count = s.count + 1;
  const advise = count >= CHAIN_AT && !s.advised;

  d.save({ active: true, count, advised: s.advised || advise, at: now });

  return advise ? CHAIN_ADVICE : undefined;
}

/** One small file per workspace under `dir`. A file that cannot be read or written means no advice, never an error. */
export function chainStore(dir: string, ws: string): Pick<ChainDeps, "load" | "save"> {
  const file = join(dir, ws + ".json");

  return {
    load: () => {
      try {
        const s = parseJson(readFileSync(file, "utf8"));

        if (!isJsonObject(s)) return undefined;

        const { active, count, advised, at } = s;

        return isJsonBoolean(active) && isJsonNumber(count) && isJsonBoolean(advised) && isJsonNumber(at) ? { active, count, advised, at } : undefined;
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

/** What the agent hook calls: the advice text or undefined. Off when `OVERBRIDGE_NO_REPL_CHAIN_NUDGE` is set. */
export function hookChainAdvice(event: string, tool: string | undefined, metaDir: string, ws: string, env: NodeJS.ProcessEnv = process.env): string | undefined {
  if (env.OVERBRIDGE_NO_REPL_CHAIN_NUDGE) return undefined;

  return chainAdviceFor(event, tool, { ...chainStore(join(metaDir, "repl-chain"), ws), now: Date.now });
}
