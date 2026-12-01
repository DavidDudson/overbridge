import { readFileSync } from "node:fs";
import { join } from "node:path";
import { metaDir } from "./paths";

/** The session `overbridge up` last launched (from `launch.log`). */
export interface LiveSession {
  session: string;
}

/** The session `overbridge up` last launched, from the last line of `launch.log`: `<time> tmux <session> <action> ...`. */
export function lastLaunch(text: string): LiveSession | undefined {
  const line = text.trimEnd().split("\n").at(-1) ?? "";
  const [, word, session] = line.split(" ");

  return word === "tmux" && session ? { session } : undefined;
}

/** The live session from `launch.log`; undefined when none was launched. */
export function liveFromLog(): LiveSession | undefined {
  try {
    return lastLaunch(readFileSync(join(metaDir(), "launch.log"), "utf8"));
  } catch {
    return undefined;
  }
}
