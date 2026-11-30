import { exportArgs } from "./export-status";
import type { ExportJob, ExportResult } from "./server-export";
import { statsExport } from "./stats-cmd";
import { errorMessage } from "./util";

/** One live stats export, off the server's main thread: it reads every workspace's history. Posts the lines written, or the error text. */
declare const self: Worker;

self.onmessage = (event: MessageEvent<ExportJob>) => {
  try {
    const value: ExportResult = { lines: statsExport(exportArgs(event.data.mode)).lines };
    postMessage({ ok: true, value });
  } catch (e) {
    postMessage({ ok: false, error: errorMessage(e) });
  }
};
