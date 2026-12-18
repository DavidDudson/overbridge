/** The real readers behind `GET /view/<path>`, and the `ob view` call for the views Rust builds. Never loaded by the hook. */
import { bounded } from "./bounded";
import { childError } from "./child";
import type { ViewReaders, ViewReply } from "./gui-views";
import { isJsonObject, parseJson } from "./json";
import { localReviewRows } from "./local-review";
import { loadPerf } from "./perf-cache";
import { findingsView } from "./perf-findings";
import { readState } from "./state";
import { timeoutMs } from "./timeouts";
import { spawnCwd } from "./util";

export const realViewReaders = (now: () => number = Date.now): ViewReaders => ({
  state: () => readState(),
  stats: () => {
    const perf = loadPerf();

    return { at: perf.at, idleDays: perf.idleDays, idle: perf.idle, findings: findingsView(0, now()).stats };
  },
  review: (state) => localReviewRows(state),
});

const WORD = /^[\w.-]+$/;

/** `ob view <path>`: the model of a view Rust builds. A view or workspace it does not know is a 404; any other failure throws. */
export async function obView(path: string): Promise<ViewReply> {
  const words = path.split("/");

  if (words.length > 2 || words.some((word) => !WORD.test(word))) return { status: 404, body: { error: `no view ${path}` } };

  const ob = process.env.OVERBRIDGE_OB || Bun.which("ob");

  if (!ob) throw new Error("the ob binary is not installed (set OVERBRIDGE_OB or put ob on PATH)");

  const proc = Bun.spawn({ cmd: [ob, "view", ...words], cwd: spawnCwd(), stdin: "ignore", stdout: "pipe", stderr: "pipe" });
  const [code, out, err] = await Promise.all([bounded(proc, timeoutMs("query")), new Response(proc.stdout).text(), new Response(proc.stderr).text()]);

  if (code === 0) {
    const body = parseJson(out);

    if (isJsonObject(body)) return { status: 200, body };

    throw new Error(`ob view ${path}: the reply is not an object`);
  }

  const unknown = /^overbridge: (no (?:view|workspace) .*)$/m.exec(err);

  if (unknown?.[1]) return { status: 404, body: { error: unknown[1] } };

  throw new Error(childError(`ob view ${path}`, { code, stderr: err }));
}
