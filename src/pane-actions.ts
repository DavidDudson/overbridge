import { said, sendAction, type PaneAction, type SendOptions } from "./action-client";
import { bounded, TIMED_OUT_CODE } from "./bounded";
import { reportError } from "./engine-error";
import { selfCommand } from "./paths";
import { timeoutMs } from "./timeouts";
import { errorMessage, spawnCwd } from "./util";

/** What an action said, for the message row. */
export interface Outcome {
  ok: boolean;
  message: string;
}

/** Runs `overbridge <args>` in a child, so the pane keeps drawing. Its message is the first line out, or of its errors. */
export async function selfInChild(args: readonly string[]): Promise<Outcome> {
  const child = Bun.spawn({ cmd: [...selfCommand(), ...args], cwd: spawnCwd(), stdin: "ignore", stdout: "pipe", stderr: "pipe", detached: true });
  const [code, out, err] = await Promise.all([bounded(child, timeoutMs("refresh")), new Response(child.stdout).text(), new Response(child.stderr).text()]);
  const first = (code === 0 ? out : err || out).split("\n").find((l) => l.trim())?.trim();

  return { ok: code === 0, message: code === TIMED_OUT_CODE ? `timed out after ${timeoutMs("refresh") / 1000}s: check the PR before retrying` : (first ?? `${args.join(" ")} exited with code ${code}`) };
}

interface ForwardDeps {
  send?: (action: PaneAction, args: Record<string, unknown>, o?: SendOptions) => ReturnType<typeof sendAction>;
  /** Runs the command here, when no daemon took the action. */
  local?: (args: readonly string[]) => Promise<Outcome>;
  human?: boolean;
}

/**
 * Ask the daemon to do `action`. With no daemon (or none hosting actions) the same command runs here as `overbridge <localArgs>`;
 * a refusal, or an answer that may or may not have run, is final and never retried.
 */
async function forward(action: PaneAction, args: Record<string, unknown>, localArgs: readonly string[], deps: ForwardDeps = {}): Promise<Outcome> {
  try {
    return await forwardOnce(action, args, localArgs, deps);
  } catch (e) {
    reportError("panes", e, { what: `forward ${action}` });

    return { ok: false, message: errorMessage(e) };
  }
}

async function forwardOnce(action: PaneAction, args: Record<string, unknown>, localArgs: readonly string[], deps: ForwardDeps): Promise<Outcome> {
  const sent = await (deps.send ?? sendAction)(action, args, deps.human ? { human: true } : {});

  switch (sent.kind) {
    case "done":
      return { ok: sent.ok || sent.running, message: sent.running ? "still running" : said(sent) };
    case "refused":
      return { ok: false, message: `refused: ${sent.error}` };
    case "indeterminate":
      return { ok: false, message: `${sent.why}; it may have run, check before repeating` };
    case "unreachable":
      return (deps.local ?? selfInChild)(localArgs);
  }
}

/** `overbridge prs act` arguments for one PR. */
const prsAct = (verb: string, ref: string, head?: string): string[] => ["prs", "act", verb, ref, ...(head ? ["--head", head] : [])];

const HEX = /^[0-9a-f]{1,64}$/i;

const PR_ACTION = { ready: "pr-ready", draft: "pr-draft", merge: "pr-merge" } as const;

/** Turn a PR ready for review or back to draft, or merge it (a person's press, so it carries the human token). */
export function forwardPr(verb: "ready" | "draft" | "merge", ref: string, head: string | undefined, deps: ForwardDeps = {}): Promise<Outcome> {
  if (head && !HEX.test(head)) return Promise.resolve({ ok: false, message: `${ref}: the head is not a commit hash, not acting` });
  const args = { ref, ...(head ? { head } : {}) };

  return forward(PR_ACTION[verb], args, prsAct(verb, ref, head), { ...deps, human: verb === "merge" });
}

/** Turn every layer of a stack ready, bottom first, stopping at the first that fails. `head` is the commit the person saw on `own`. */
export async function forwardReadyStack(slug: string, numbers: readonly number[], own: { number: number; head?: string | undefined }, deps: ForwardDeps = {}): Promise<Outcome> {
  for (const n of numbers) {
    const done = await forwardPr("ready", `${slug}#${n}`, n === own.number ? own.head : undefined, deps);

    if (!done.ok) return done;
  }

  return { ok: true, message: `${numbers.length} PRs ready for review` };
}

/** Run one configured button's command: the daemon finds it in the repo config by id, so no shell text crosses the socket. */
export const forwardButtonRun = (ws: string, repo: string, id: string, deps: ForwardDeps = {}): Promise<Outcome> =>
  forward("button-run", { workspace: ws, repo, id }, ["top", "run", id, "--ws", ws, "--repo", repo], { ...deps, human: true });

/** Pause or resume the watch of one PR. */
export const forwardWatchToggle = (ref: string, deps: ForwardDeps = {}): Promise<Outcome> => forward("watch-toggle", { ref }, ["watch", "toggle", ref], deps);

/** Record the rows pane `pane` needs and fit the panel heights to them, so the renderer runs no tmux command. */
export const forwardFitHeights = (pane: string, rows: number, deps: ForwardDeps = {}): Promise<Outcome> =>
  forward("fit-heights", { pane, rows }, ["layout", "fit", pane, String(rows)], deps);

/** Start or stop one app of a workspace. */
export const forwardApp = (verb: "start" | "stop", ws: string, repo: string, id: string, deps: ForwardDeps = {}): Promise<Outcome> =>
  forward(verb === "start" ? "app-start" : "app-stop", { workspace: ws, id, repo }, ["app", id, verb, "--ws", ws, "--repo", repo], deps);
