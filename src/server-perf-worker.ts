import { historyStore } from "./history";
import { computePerf, perfCacheFile, writePerfCache } from "./perf-cache";
import { defaultViewDeps, rootPerf } from "./perf-deps";
import { perfDepsFile, refreshWithRust, spawnObHistory } from "./perf-rust";
import { metaDir } from "./paths";
import { errorText } from "./server-cache";
import { tryReadState } from "./state";

/** One rebuild of `perf.json`, off the server's main thread. Posts when the views were built, or the error text. */
declare const self: Worker;

self.onmessage = () => {
  try {
    const now = Date.now();
    const store = historyStore();
    const deps = defaultViewDeps();
    const root = rootPerf();
    const rust = (out: string) => spawnObHistory({ meta: metaDir(), depsFile: perfDepsFile(store, deps, tryReadState().state, root.idleDays, now), now, out });
    postMessage({ ok: true, at: refreshWithRust({ now, ts: () => computePerf(store, now, deps), rust, file: perfCacheFile(), write: writePerfCache }) });
  } catch (e) {
    postMessage({ ok: false, error: errorText(e) });
  }
};
