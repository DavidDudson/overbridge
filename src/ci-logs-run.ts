import { join } from "node:path";
import { bounded, TIMED_OUT_CODE } from "./bounded";
import { fileStore, type GhResult, type LogsDeps } from "./ci-logs";
import { metaDir } from "./paths";
import { timeoutMs } from "./timeouts";

/** The real `gh` and cache behind the server's `/ci/logs` and `pr context`. */

/** Where the trimmed logs are cached. */
export const logsDir = (meta: string) => join(meta, "ci-logs");

/** `gh` as an async child; a missing binary reads as a failure. */
export async function ghAsync(args: string[]): Promise<GhResult> {
  try {
    const p = Bun.spawn(["gh", ...args], { stdout: "pipe", stderr: "pipe", stdin: "ignore" });
    const [stdout, stderr, code] = await Promise.all([new Response(p.stdout).text(), new Response(p.stderr).text(), bounded(p, timeoutMs("refresh"))]);

    return { ok: code === 0, stdout, stderr: code === TIMED_OUT_CODE ? "gh timed out" : stderr };
  } catch (e) {
    return { ok: false, stdout: "", stderr: e instanceof Error ? e.message : String(e) };
  }
}

/** The deps the server runs on: the shared gate decides when gh may be called. */
export const serverLogsDeps = (gate: { paused: () => string | undefined; onLimited: (text: string) => void }, meta = metaDir()): LogsDeps => ({ gh: ghAsync, store: fileStore(logsDir(meta)), ...gate });
