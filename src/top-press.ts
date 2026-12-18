import { mkdirSync, readFileSync, renameSync, rmSync, watch } from "node:fs";
import { join } from "node:path";
import { PRESS_KEYS } from "./keys";
import { metaDir } from "./paths";

/**
 * The queue behind `overbridge top press <key>` (served by the Rust CLI): a press is one `<ms> <key>` line in
 * `<meta>/top-press/<tab>`, which the panel of that tab watches and empties. A line older than `PRESS_MAX_AGE_MS` is
 * dropped, so a press made while no panel ran never fires later.
 */
export const PRESS_MAX_AGE_MS = 3_000;

const pressDir = () => join(metaDir(), "top-press");

/** The keys a press may carry: a button key of the panel, listed once in `keys.ts` for the tmux bindings too. */
export const isPressKey = (key: string): boolean => PRESS_KEYS.includes(key);

/** The keys in `text` that are fresh at `now`. Pure. */
export function parsePresses(text: string, now: number, maxAgeMs = PRESS_MAX_AGE_MS): string[] {
  const keys: string[] = [];

  for (const line of text.split("\n")) {
    const m = /^(\d+) (.)$/.exec(line);

    if (m && now - Number(m[1]) <= maxAgeMs && isPressKey(m[2]!)) keys.push(m[2]!);
  }

  return keys;
}

/** Take the fresh presses queued for `tab`, emptying the queue. A rename claims the file, so two readers never both act on a line. */
export function drainPresses(tab: string, now = Date.now()): string[] {
  const file = join(pressDir(), tab);
  const taken = `${file}.${process.pid}.taken`;

  try {
    renameSync(file, taken);
  } catch (e) {
    // no file is the normal empty queue; anything else (permissions, a read-only folder) is worth hearing about
    if (e instanceof Error && "code" in e && e.code === "ENOENT") return [];
    throw e;
  }

  try {
    return parsePresses(readFileSync(taken, "utf8"), now);
  } catch {
    return [];
  } finally {
    rmSync(taken, { force: true });
  }
}

/** Call `onKey` for each press queued for `tab`, soon after it is written; returns a stop function. */
export function watchPresses(tab: string, onKey: (key: string) => void): () => void {
  mkdirSync(pressDir(), { recursive: true });

  const run = () => {
    try {
      for (const key of drainPresses(tab)) onKey(key);
    } catch {
      // an unreadable queue must not take the panel down; the next poll tries again
    }
  };

  const watcher = watch(pressDir(), (_event, filename) => {
    if (filename === tab) run();
  });

  // the poll below still catches presses when the watch fails (inotify limit, folder removed)
  watcher.on("error", () => watcher.close());

  // a missed watch event is caught here
  const poll = setInterval(run, 2_000);

  return () => {
    clearInterval(poll);
    watcher.close();
  };
}
