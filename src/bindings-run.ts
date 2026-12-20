import { readFileSync, statSync } from "node:fs";
import { type AgentState, readAgentState } from "./agent-state";
import type { Bindings } from "./binding-types";
import { BINDING_TIMEOUT_MS, bindingEnv, bindingFault, type BindingOutcome, type BindingTarget, type ClaimedBranch, type KeyBinding, runOutcome, sendTargetOf, sendTextOf } from "./bindings";
import { bounded } from "./bounded";
import { defaultMux } from "./mux";
import { root, selfCommand } from "./paths";
import { loadRootLayers, rootConfigPath } from "./config-read";
import { sendInto } from "./send";
import { isIceboxed, isRemoving, tryReadState } from "./state";
import { errorMessage } from "./util";

/** The effects running a binding needs, injectable so tests run nothing real. */
export interface BindingRunDeps {
  /** Run `cmd` with `env` added, no stdin or stdout, killed after `timeoutMs`; resolves to its exit code and stderr. */
  spawn: (cmd: string[], env: Record<string, string>, timeoutMs: number) => Promise<{ code: number; stderr: string }>;
  /** Type `text` into `target`'s agent pane and submit it; throws with the reason when it cannot. */
  type: (target: string, text: string) => void | Promise<void>;
  /** Whether workspace `target` is iceboxed, so no agent runs there. */
  iceboxed: (target: string) => boolean;
  /** What `target`'s agent is doing, as its hooks last recorded it; `waiting` means it is asking the user something. */
  agentState: (target: string) => AgentState | undefined;
  /** `OVERBRIDGE_ROOT` and `OVERBRIDGE_SELF`, as an external command gets them. */
  baseEnv: () => Record<string, string>;
}

/** How long a `run` child's stderr is read for once the child itself has exited. */
const STDERR_DRAIN_MS = 200;

/** The most stderr kept: the footer shows one line, so more is never read into memory. */
const STDERR_MAX_BYTES = 64 * 1024;

/** A child's stderr, read as it comes. */
interface StderrReader {
  /** Wait at most `ms` for the stream's end, then stop reading and give what was read. */
  settle: (ms: number) => Promise<string>;
}

function readStderr(stream: ReadableStream<Uint8Array>): StderrReader {
  const reader = stream.getReader();
  const decoder = new TextDecoder();
  let text = "";
  let bytes = 0;

  const pump = (async () => {
    try {
      for (;;) {
        const { done, value } = await reader.read();

        if (done) return;

        if (bytes < STDERR_MAX_BYTES) {
          text += decoder.decode(value, { stream: true });
          bytes += value.byteLength;
        }
      }
    } catch {
      // cancelled after the drain, or the pipe broke: what was read so far is kept
    }
  })();

  return {
    settle: async (ms) => {
      await Promise.race([pump, Bun.sleep(ms)]);
      void reader.cancel().catch(() => undefined);

      return text;
    },
  };
}

/**
 * A `run` binding's child: its own process group, so the time limit stops everything it started. The limit and the
 * outcome follow the child itself. A process it starts in the background (`cmd &`) inherits stderr and can hold the pipe
 * open long after, so stderr is read only for `STDERR_DRAIN_MS` once the child exited; that process is left running.
 */
export async function spawnBounded(cmd: string[], env: Record<string, string>, timeoutMs: number): Promise<{ code: number; stderr: string }> {
  const child = Bun.spawn({ cmd, cwd: root(), env: { ...process.env, ...env }, stdin: "ignore", stdout: "ignore", stderr: "pipe", detached: true });
  const stderr = readStderr(child.stderr);
  const code = await bounded(child, timeoutMs);

  return { code, stderr: await stderr.settle(STDERR_DRAIN_MS) };
}

const realBindingDeps: BindingRunDeps = {
  spawn: spawnBounded,
  type: (target, text) => sendInto(target, text, defaultMux()),
  iceboxed: (target) => {
    const w = tryReadState().state.workspaces[target];

    return w !== undefined && isIceboxed(w);
  },
  agentState: (target) => readAgentState(target),
  baseEnv: () => ({ OVERBRIDGE_ROOT: root(), OVERBRIDGE_SELF: selfCommand().join(" ") }),
};

/**
 * Carry out binding `b` for `target`, with the prompt's text as `input`: `run` as a bounded `sh -c` child, or `send`
 * typed into the target's agent pane. The input is trimmed here, once; a binding that asked for text and got none does
 * nothing, as the new-workspace prompt does. Never throws; the outcome is the pane's footer.
 */
export async function runBinding(b: KeyBinding, target: BindingTarget, input: string | undefined, deps: BindingRunDeps = realBindingDeps): Promise<BindingOutcome> {
  const text = input?.trim();

  if (b.prompt !== undefined && !text) {
    return { ok: false, message: `${b.label}: nothing typed, so nothing done` };
  }

  if (b.run !== undefined) {
    try {
      return runOutcome(b.label, await deps.spawn(["sh", "-c", b.run], { ...deps.baseEnv(), ...bindingEnv(target, text) }, BINDING_TIMEOUT_MS));
    } catch (e) {
      return { ok: false, message: `${b.label}: ${errorMessage(e)}` };
    }
  }

  const typed = sendTextOf(b, text);
  const to = sendTargetOf(b, target);

  if (typed === "") {
    return { ok: false, message: `${b.label}: nothing to send` };
  }

  // a leading ! runs a shell command in the agent's own TUI, outside every tool call the guard sees
  if (typed.startsWith("!")) {
    return { ok: false, message: `${b.label}: refused, text starting with '!' would run a shell command outside the guard` };
  }

  if (to === undefined) {
    return { ok: false, message: `${b.label}: no workspace holds this row; set \`to\` on the binding` };
  }

  if (deps.iceboxed(to)) {
    return { ok: false, message: `${b.label}: ${to} is iceboxed, so no agent is running; thaw it first` };
  }

  // the Enter that submits the text would answer a permission or question dialog the user cannot see from here
  if (deps.agentState(to) === "waiting") {
    return { ok: false, message: `${b.label}: ${to} is asking you something; answer it there first` };
  }

  try {
    await deps.type(to, typed);

    return { ok: true, message: `${b.label}: sent to ${to}` };
  } catch (e) {
    return { ok: false, message: `${b.label}: ${errorMessage(e)}` };
  }
}

/** A pane's view of the `bindings` block: read once at start, and again when the root config changed. */
export interface BindingSource {
  bindings: () => Bindings | undefined;
  /** Re-read the block when the file changed since the last read; returns the read error, if any. */
  reload: () => string | undefined;
  /** The last read error, as one line, or undefined. */
  fault: () => string | undefined;
}

/** Whether `text` has a top-level `bindings:` key: a config that would not load only says so to a user who has a block. */
export const hasBindingsBlock = (text: string): boolean => /^bindings\s*:/m.test(text);

/** The effects `bindingSource` needs, injectable so tests read no file. */
export interface BindingSourceDeps {
  load: (file: string) => Bindings | undefined;
  mtime: (file: string) => number | undefined;
  /** Whether the file has a `bindings` block, read only after a failed load. */
  hasBlock: (file: string) => boolean;
}

const realSourceDeps: BindingSourceDeps = {
  load: () => loadRootLayers().bindings,
  mtime: mtimeOf,
  hasBlock: (f) => {
    try {
      return hasBindingsBlock(readFileSync(f, "utf8"));
    } catch {
      return false;
    }
  },
};

/**
 * The root config's bindings for a pane. A read happens at creation and on `reload` (the pane's refresh key, an unbound
 * key, the help panel) when the file's mtime moved, never on a draw. A config that does not load leaves no bindings, and
 * when the file has a `bindings` block, its fault says why in one line (`bindingFault`).
 */
export function bindingSource(file = rootConfigPath(), deps: Partial<BindingSourceDeps> = {}): BindingSource {
  const { load, mtime, hasBlock } = { ...realSourceDeps, ...deps };
  let current: Bindings | undefined;
  let seen: number | undefined;
  let fault: string | undefined;

  const reload = (): string | undefined => {
    const stamp = mtime(file);

    if (stamp === seen && seen !== undefined) {
      return fault;
    }

    seen = stamp;

    try {
      current = stamp === undefined ? undefined : load(file);
      fault = undefined;
    } catch (e) {
      current = undefined;
      fault = hasBlock(file) ? bindingFault(errorMessage(e), file) : undefined;
    }

    return fault;
  };

  reload();

  return { bindings: () => current, reload, fault: () => fault };
}

function mtimeOf(file: string): number | undefined {
  try {
    return statSync(file).mtimeMs;
  } catch {
    return undefined;
  }
}

/** Every workspace's claimed branches, for `workspaceForItem`; a workspace being removed holds nothing any more. */
export function claimedBranches(): ClaimedBranch[] {
  const { state } = tryReadState();

  return Object.entries(state.workspaces).flatMap(([ws, w]) => (isRemoving(w) ? [] : Object.entries(w.repos).flatMap(([repo, claim]) => (claim.branch ? [{ ws, repo, branch: claim.branch }] : []))));
}
