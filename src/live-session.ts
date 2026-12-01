import { readFileSync } from "node:fs";
import { join } from "node:path";
import { type Mux, MuxKind, tmuxMux, zellijMux } from "./mux";
import { metaDir } from "./paths";
import { spawnCwd } from "./util";

/** The session `overbridge up` last launched (from `launch.log`), and whether its multiplexer reaches it. */
export interface LiveSession {
  kind: MuxKind;
  session: string;
  reachable: boolean;
}

/** The session `overbridge up` last launched, from the last line of `launch.log`: `<time> <kind> <session> <action> ...`. */
export function lastLaunch(text: string): { kind: MuxKind; session: string } | undefined {
  const line = text.trimEnd().split("\n").at(-1) ?? "";
  const [, word, session] = line.split(" ");
  const kind = Object.values(MuxKind).find((k) => k === word);

  return kind && session ? { kind, session } : undefined;
}

/** Whether `zellij list-sessions --no-formatting` lists `name` as running: an exited session it can resurrect says `EXITED`. */
export const zellijListsRunning = (output: string, name: string): boolean => output.split("\n").some((l) => l.split(" ")[0] === name && !l.includes("EXITED"));

/** Whether the zellij CLI reaches session `name`; undefined when `zellij list-sessions` fails, which proves nothing. */
export function zellijRunning(name: string): boolean | undefined {
  const r = Bun.spawnSync({ cmd: ["zellij", "list-sessions", "--no-formatting"], cwd: spawnCwd(), stdout: "pipe", stderr: "ignore" });

  return r.exitCode === 0 ? zellijListsRunning(r.stdout.toString(), name) : undefined;
}

export const muxOf = (kind: MuxKind): Mux => (kind === MuxKind.Tmux ? tmuxMux() : zellijMux());

/**
 * Whether `kind`'s CLI reaches `session`. A failed check counts as reachable: an unreachable live session makes every
 * server of its name a stray, so guessing wrong that way would end the session the user is in.
 */
export const sessionReachable = (kind: MuxKind, session: string): boolean =>
  kind === MuxKind.Zellij ? (zellijRunning(session) ?? true) : muxOf(kind).sessionExists(session);

/** The live session from `launch.log`; undefined when none was launched. */
export function liveFromLog(): LiveSession | undefined {
  try {
    const launch = lastLaunch(readFileSync(join(metaDir(), "launch.log"), "utf8"));

    return launch && { ...launch, reachable: sessionReachable(launch.kind, launch.session) };
  } catch {
    return undefined;
  }
}
