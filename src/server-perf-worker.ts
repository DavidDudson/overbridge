import { rmSync } from "node:fs";
import { historyStore } from "./history";
import { computePerf, perfCacheFile, writePerfCache } from "./perf-cache";
import { defaultViewDeps, rootPerf } from "./perf-deps";
import { appendLog, perfDepsFile, perfRustMode, perfShadowLog, readText, refreshWithRust, spawnObHistory } from "./perf-rust";
import { loadRootLayers } from "./project-config";
import { metaDir } from "./paths";
import { errorText } from "./server-cache";
import { tryReadState } from "./state";

/** One rebuild of `perf.json`, off the server's main thread. Posts when the views were built, or the error text. */
declare const self: Worker;

/** `rust.server` from the root config; `off` when it cannot be read. */
function rustMode() {
  try {
    return perfRustMode(loadRootLayers().rust.server, process.env);
  } catch {
    return "off";
  }
}

self.onmessage = () => {
  try {
    const now = Date.now();
    const store = historyStore();
    const file = perfCacheFile();
    const mode = rustMode();
    const deps = defaultViewDeps();
    const root = rootPerf();
    const rust = (out: string) => (mode === "off" ? false : spawnObHistory({ meta: metaDir(), depsFile: perfDepsFile(store, deps, tryReadState().state, root.idleDays, now), now, out }));
    postMessage({ ok: true, at: refreshWithRust({ mode, now, ts: () => computePerf(store, now, deps), rust, file, shadowFile: `${file}.shadow`, write: writePerfCache, readText, remove: (f) => rmSync(f, { force: true }), log: (line) => appendLog(perfShadowLog(), line) }) });
  } catch (e) {
    postMessage({ ok: false, error: errorText(e) });
  }
};
