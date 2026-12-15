/** Watches the meta dir's folders and publishes the GUI view keys their writes change (`gui-keys.ts` decides which). */
import { mkdirSync, watch } from "node:fs";
import { join } from "node:path";
import { createKeyBatcher, keysForChange, WATCHED_DIRS } from "./gui-keys";

/** Returns a stop function. A folder that cannot be watched is skipped: the GUI then polls its view, nothing else breaks. */
export function startGuiWatch(meta: string, publish: (key: string) => void, log: (msg: string) => void = () => undefined): () => void {
  const batch = createKeyBatcher({ publish, set: (fn, ms) => setTimeout(fn, ms), clear: (h) => clearTimeout(h) });
  const watchers: { close: () => void }[] = [];

  for (const dir of WATCHED_DIRS) {
    try {
      const path = join(meta, dir);
      mkdirSync(path, { recursive: true });
      const watcher = watch(path, (_event, filename) => (filename ? batch.add(keysForChange(dir, String(filename))) : undefined));

      // a folder removed or replaced later reports here, not from watch(): drop it, the GUI polls that view
      watcher.on("error", (e) => {
        log(`gui watch: ${join(meta, dir)} stopped: ${e.message}`);
        watcher.close();
      });
      watchers.push(watcher);
    } catch (e) {
      log(`gui watch: cannot watch ${join(meta, dir)}: ${e instanceof Error ? e.message : String(e)}`);
    }
  }

  return () => {
    batch.stop();

    for (const w of watchers) w.close();
  };
}
