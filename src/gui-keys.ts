/**
 * Which GUI view keys a write under the meta dir changes. Pure: the server watches the folders and asks this, so the
 * table is tested without a file system. A key is a view path with `:` for its workspace (`top:ws1`), as in `changed` frames.
 */

/** The folders the server watches, relative to the meta dir ("" is the meta dir itself). */
export const WATCHED_DIRS: readonly string[] = ["", "agent", "requests", "turn"];

const SIDE = ["sidebar"];

/** `<ws>.json` or `<ws>.turn.json`, for a workspace name without a dot. */
const AGENT_FILE = /^([A-Za-z0-9][A-Za-z0-9_-]*)(?:\.turn)?\.json$/;

/** The view keys that a change to `dir/filename` makes stale; none for a file no view reads. */
export function keysForChange(dir: string, filename: string): string[] {
  if (dir === "" && filename === "state.json") return ["sidebar", "review"];

  if (dir === "agent") {
    // a dot in the name is a sidecar (`<ws>.launcher.json`, `<ws>.relaunch.json`), never an agent record
    const ws = AGENT_FILE.exec(filename)?.[1];

    return ws === undefined ? [] : [`agent:${ws}`, ...SIDE];
  }

  if (dir === "requests") return filename.endsWith(".json") ? ["requests"] : [];

  if (dir === "turn") {
    const ring = /^(.+)\.ring\.json$/.exec(filename);

    return ring?.[1] === undefined ? [] : [`turns:${ring[1]}`];
  }

  return [];
}

export interface BatchDeps<Handle> {
  publish: (key: string) => void;
  /** `setTimeout` and `clearTimeout`, injected so a test drives the clock. */
  set: (fn: () => void, ms: number) => Handle;
  clear: (handle: Handle) => void;
}

/** Collects keys and publishes each once, `ms` after the first of a burst. */
export function createKeyBatcher<Handle>(deps: BatchDeps<Handle>, ms = 50) {
  const held = new Set<string>();
  let timer: Handle | undefined;

  const flush = () => {
    timer = undefined;
    const keys = [...held];
    held.clear();

    for (const key of keys) deps.publish(key);
  };

  return {
    add(keys: readonly string[]): void {
      for (const key of keys) held.add(key);

      if (timer === undefined && held.size > 0) timer = deps.set(flush, ms);
    },
    stop(): void {
      if (timer !== undefined) deps.clear(timer);

      timer = undefined;
      held.clear();
    },
  };
}
