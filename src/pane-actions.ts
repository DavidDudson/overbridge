import { said, sendAction, type PaneAction, type SendOptions } from "./action-client";
import { bounded, TIMED_OUT_CODE } from "./bounded";
import { selfCommand } from "./paths";
import { timeoutMs } from "./timeouts";
import { spawnCwd } from "./util";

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
  const sent = await (deps.send ?? sendAction)(action, args, deps.human ? { human: true } : {});

  switch (sent.kind) {
    case "done":
      return { ok: sent.ok, message: sent.running ? "still running" : said(sent) };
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

/** Turn a PR ready for review, or merge it (a person's press, so it carries the human token). */
export function forwardPr(verb: "ready" | "merge", ref: string, head: string | undefined, deps: ForwardDeps = {}): Promise<Outcome> {
  const args = { ref, ...(head && HEX.test(head) ? { head } : {}) };

  return forward(verb === "ready" ? "pr-ready" : "pr-merge", args, prsAct(verb, ref, head), { ...deps, human: verb === "merge" });
}

/** Pause or resume the watch of one PR. */
export const forwardWatchToggle = (ref: string, deps: ForwardDeps = {}): Promise<Outcome> => forward("watch-toggle", { ref }, ["watch", "toggle", ref], deps);

/** Start or stop one app of a workspace. */
export const forwardApp = (verb: "start" | "stop", ws: string, repo: string, id: string, deps: ForwardDeps = {}): Promise<Outcome> =>
  forward(verb === "start" ? "app-start" : "app-stop", { workspace: ws, id, repo }, ["app", id, verb, "--ws", ws, "--repo", repo], deps);
