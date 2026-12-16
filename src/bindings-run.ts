import { statSync } from "node:fs";
import type { Bindings } from "./binding-types";
import { BINDING_TIMEOUT_MS, bindingEnv, type BindingOutcome, type BindingTarget, type ClaimedBranch, type KeyBinding, runOutcome, sendTargetOf, sendTextOf } from "./bindings";
import { bounded } from "./bounded";
import { defaultMux } from "./mux";
import { root, selfCommand } from "./paths";
import { loadRootLayers, rootConfigPath } from "./project-config";
import { typeInto } from "./send";
import { isIceboxed, tryReadState } from "./state";
import { errorMessage } from "./util";

/** The effects running a binding needs, injectable so tests run nothing real. */
export interface BindingRunDeps {
  /** Run `cmd` with `env` added, no stdin or stdout, killed after `timeoutMs`; resolves to its exit code and stderr. */
  spawn: (cmd: string[], env: Record<string, string>, timeoutMs: number) => Promise<{ code: number; stderr: string }>;
  /** Type `text` into `target`'s agent pane and submit it; throws with the reason when it cannot. */
  type: (target: string, text: string) => void;
  /** Whether workspace `target` is iceboxed, so no agent runs there. */
  iceboxed: (target: string) => boolean;
  /** `OVERBRIDGE_ROOT` and `OVERBRIDGE_SELF`, as an external command gets them. */
  baseEnv: () => Record<string, string>;
}

/** A `run` binding's child: its own process group, so the limit stops everything it started. */
async function spawnBounded(cmd: string[], env: Record<string, string>, timeoutMs: number): Promise<{ code: number; stderr: string }> {
  const child = Bun.spawn({ cmd, cwd: root(), env: { ...process.env, ...env }, stdin: "ignore", stdout: "ignore", stderr: "pipe", detached: true });
  const [code, stderr] = await Promise.all([bounded(child, timeoutMs), new Response(child.stderr).text()]);

  return { code, stderr };
}

export const realBindingDeps: BindingRunDeps = {
  spawn: spawnBounded,
  type: (target, text) => typeInto(target, text, defaultMux()),
  iceboxed: (target) => {
    const w = tryReadState().state.workspaces[target];

    return w !== undefined && isIceboxed(w);
  },
  baseEnv: () => ({ OVERBRIDGE_ROOT: root(), OVERBRIDGE_SELF: selfCommand().join(" ") }),
};

/**
 * Carry out binding `b` for `target`, with the prompt's text as `input`: `run` as a bounded `sh -c` child, or `send`
 * typed into the target's agent pane. Never throws; the outcome is the pane's footer.
 */
export async function runBinding(b: KeyBinding, target: BindingTarget, input: string | undefined, deps: BindingRunDeps = realBindingDeps): Promise<BindingOutcome> {
  if (b.run !== undefined) {
    try {
      return runOutcome(b.label, await deps.spawn(["sh", "-c", b.run], { ...deps.baseEnv(), ...bindingEnv(target, input) }, BINDING_TIMEOUT_MS));
    } catch (e) {
      return { ok: false, message: `${b.label}: ${errorMessage(e)}` };
    }
  }

  const text = sendTextOf(b, input);
  const to = sendTargetOf(b, target);

  if (text === "") {
    return { ok: false, message: `${b.label}: nothing to send` };
  }

  // a leading ! runs a shell command in the agent's own TUI, outside every tool call the guard sees
  if (text.startsWith("!")) {
    return { ok: false, message: `${b.label}: refused, text starting with '!' would run a shell command outside the guard` };
  }

  if (to === undefined) {
    return { ok: false, message: `${b.label}: no workspace holds this row; set \`to\` on the binding` };
  }

  if (deps.iceboxed(to)) {
    return { ok: false, message: `${b.label}: ${to} is iceboxed, so no agent is running; thaw it first` };
  }

  try {
    deps.type(to, text);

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
}

/**
 * The root config's bindings for a pane. A read happens at creation and on `reload` (the pane's refresh key, an unbound
 * key, the help panel) when the file's mtime moved, never on a draw. A config that does not load leaves no bindings and
 * says why.
 */
export function bindingSource(file = rootConfigPath(), load: (file: string) => Bindings | undefined = (f) => loadRootLayers(f).bindings, mtime: (file: string) => number | undefined = mtimeOf): BindingSource {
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
      fault = `bindings not loaded: ${errorMessage(e)}`;
    }

    return fault;
  };

  reload();

  return { bindings: () => current, reload };
}

function mtimeOf(file: string): number | undefined {
  try {
    return statSync(file).mtimeMs;
  } catch {
    return undefined;
  }
}

/** Every workspace's claimed branches, for `workspaceForItem`. */
export function claimedBranches(): ClaimedBranch[] {
  const { state } = tryReadState();

  return Object.entries(state.workspaces).flatMap(([ws, w]) => Object.entries(w.repos).flatMap(([repo, claim]) => (claim.branch ? [{ ws, repo, branch: claim.branch }] : [])));
}
