/**
 * What an Nx run's output says about its cache, read as it streams past: one `> nx run project:target [note]` header per task.
 * Pure and node-free, so the check queue can tee a run's stdout through it. A task with no cache note ran (`miss`); a note that says the
 * outputs were left as they were is `replay`; any other cache note (`local cache`, `remote cache`) restored them from the cache (`hit`).
 */
export interface NxCache {
  hit: number;
  miss: number;
  replay: number;
  /** Ms from the run's start to its first task header: Nx's own start-up (project graph, hashing) before any task. Unset when no task ran. */
  startupMs?: number;
  /** Whether the Nx daemon was on, when the run's environment said (`NX_DAEMON`). */
  daemon?: boolean;
}

/** Whether a check command runs Nx: `nx` as a command word (bare, by path, or after `exec`/`x`/`run`), not as an argument. */
export const isNxCommand = (command: string): boolean => /(?:^|[;&|(]\s*|\/|\b(?:exec|x|run)\s+)nx(?:\s|$)/.test(command);

// eslint-disable-next-line no-control-regex
const ANSI = /\x1b\[[0-9;]*m/g;

const HEADER = /^\s*>\s*nx run \S+(?:\s+\[([^\]]*)\])?\s*$/;

export interface NxScan {
  /** Feed the next chunk of output; a line split across chunks is joined. */
  feed(text: string): void;
  /** The counts so far, or undefined when no task header has been seen (not an Nx task run, or output Nx did not label). */
  result(): NxCache | undefined;
  /** Forget everything: the output was cut short, so its counts would be partial. */
  drop(): void;
}

/** A scanner for a run that began at `startedMs`; `now` is injected so tests need no clock. */
export function createNxScan(startedMs: number, daemon: boolean | undefined, now: () => number = Date.now): NxScan {
  const stats: NxCache = { hit: 0, miss: 0, replay: 0 };
  let pending = "";
  let tasks = 0;
  let dropped = false;

  const line = (text: string) => {
    const m = HEADER.exec(text.replace(ANSI, ""));

    if (!m) return;

    stats.startupMs ??= Math.max(0, now() - startedMs);
    tasks++;
    const note = m[1];

    if (note === undefined) stats.miss++;
    else if (/left as is/i.test(note)) stats.replay++;
    else if (/cache/i.test(note)) stats.hit++;
    else stats.miss++;
  };

  return {
    feed(text) {
      const parts = (pending + text).split("\n");
      pending = parts.pop() ?? "";
      parts.forEach(line);
    },
    drop() {
      dropped = true;
    },
    result() {
      if (dropped) return undefined;

      if (pending) {
        line(pending);
        pending = "";
      }

      if (tasks === 0) return undefined;

      return daemon === undefined ? { ...stats } : { ...stats, daemon };
    },
  };
}

/** The `NX_DAEMON` setting of an environment as a flag: unset or unrecognised is unknown. */
export const daemonOf = (value: string | undefined): boolean | undefined => (value === "false" ? false : value === "true" ? true : undefined);
