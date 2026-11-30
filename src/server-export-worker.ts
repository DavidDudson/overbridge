import { ExportMode } from "./export-status";
import { errorText } from "./server-cache";
import { statsExport } from "./stats-cmd";

/** One live stats export, off the server's main thread: it reads every workspace's history. Posts the lines written, or the error text. */
declare const self: Worker;

self.onmessage = (event: MessageEvent<{ mode: ExportMode }>) => {
  try {
    const { lines } = statsExport(event.data.mode === ExportMode.Offline ? ["--offline"] : []);
    postMessage({ ok: true, value: { lines } });
  } catch (e) {
    postMessage({ ok: false, error: errorText(e) });
  }
};
