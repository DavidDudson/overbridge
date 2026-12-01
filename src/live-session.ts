import { readFileSync, realpathSync } from "node:fs";
import { join } from "node:path";
import { type Mux, MuxKind, tmuxMux, zellijMux } from "./mux";
import { metaDir } from "./paths";

/** The session `overbridge up` last launched (from `launch.log`), and whether its multiplexer reaches it. */
export interface LiveSession {
  kind: MuxKind;
  session: string;
  /** undefined when the check failed, which proves nothing either way. */
  reachable: boolean | undefined;
  /** Whether a server's executable is the one the CLI on PATH runs, so the server it reaches; undefined when unknown. */
  isLiveExe?: (exe: string) => boolean;
}

/** The session `overbridge up` last launched, from the last line of `launch.log`: `<time> <kind> <session> <action> ...`. */
export function lastLaunch(text: string): { kind: MuxKind; session: string } | undefined {
  const line = text.trimEnd().split("\n").at(-1) ?? "";
  const [, word, session] = line.split(" ");
  const kind = Object.values(MuxKind).find((k) => k === word);

  return kind && session ? { kind, session } : undefined;
}

export const muxOf = (kind: MuxKind): Mux => (kind === MuxKind.Tmux ? tmuxMux() : zellijMux());

function realpathOf(path: string): string | undefined {
  try {
    return realpathSync(path);
  } catch {
    return undefined;
  }
}

/** A check that a server runs the same executable as `kind`'s CLI on PATH; undefined when the CLI is not found. */
export function liveExeCheck(kind: MuxKind): ((exe: string) => boolean) | undefined {
  const cli = Bun.which(kind);
  const real = cli ? realpathOf(cli) : undefined;

  if (!real) {
    return undefined;
  }

  return (exe) => {
    const path = exe.includes("/") ? exe : Bun.which(exe);

    return path !== null && realpathOf(path) === real;
  };
}

/** What `mux` knows of `session`: whether it reaches it, and which server executable is its own. */
export const liveSessionOf = (mux: Mux, session: string): LiveSession => ({ kind: mux.kind, session, reachable: mux.sessionRunning(session), isLiveExe: liveExeCheck(mux.kind) });

/** The live session from `launch.log`; undefined when none was launched. */
export function liveFromLog(): LiveSession | undefined {
  try {
    const launch = lastLaunch(readFileSync(join(metaDir(), "launch.log"), "utf8"));

    return launch && liveSessionOf(muxOf(launch.kind), launch.session);
  } catch {
    return undefined;
  }
}
