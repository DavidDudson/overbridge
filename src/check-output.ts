import { TailBuffer } from "./check-pass";

/**
 * What `overbridge check` prints of a run's own output, so an agent never pipes the check through `tail`, `head` or `rg`
 * (a pipe hides the exit code unless `pipefail` is on, and a wrapper for that is refused). The exit code is the command's
 * own whatever the view.
 */
export interface OutputView {
  /** Print nothing of the output on a pass, and only a trimmed one on a failure. */
  quiet?: boolean | undefined;
  /** Print only the last N lines of the output (after `grep`). On a failure, `quiet` alone means `DEFAULT_TAIL`. */
  tail?: number | undefined;
  /** Print only the lines that match this regular expression. */
  grep?: RegExp | undefined;
}

export const DEFAULT_TAIL = 40;

/** Most of a run's output kept to filter: the end is what matters. */
const CAPTURE_CHARS = 4_000_000;

/** A `TailBuffer` that also keeps the whole output (up to `CAPTURE_CHARS`) and tells the run not to print it. */
export class CaptureBuffer extends TailBuffer {
  override readonly silent = true;
  private all = "";

  override push(chunk: string): void {
    super.push(chunk);
    this.all += chunk;

    if (this.all.length > CAPTURE_CHARS) this.all = this.all.slice(-CAPTURE_CHARS);
  }

  output(): string {
    return this.all;
  }
}

/** The pattern of `--grep`, or an error message when it is not a regular expression. */
export function parseGrep(source: string): { regex: RegExp; error?: undefined } | { regex?: undefined; error: string } {
  try {
    return { regex: new RegExp(source) };
  } catch {
    return { error: `--grep expects a regular expression (got '${source}')` };
  }
}

/** Whether any view option is set, so the run's output is captured rather than passed through. */
export const hasView = (v: OutputView): boolean => !!v.quiet || v.tail !== undefined || v.grep !== undefined;

/**
 * The lines to print for a finished run: nothing on a pass under `quiet` (the caller prints one summary line), else the
 * `grep` matches cut to the last `tail` lines (`DEFAULT_TAIL` for a failing `quiet` run).
 */
export function renderOutput(output: string, exit: number, v: OutputView): string {
  if (exit === 0 && v.quiet) return "";

  const lines = output.replace(/\r\n?/g, "\n").trimEnd().split("\n");
  const kept = v.grep ? lines.filter((l) => v.grep!.test(l)) : lines;
  const n = v.tail ?? (v.quiet ? DEFAULT_TAIL : undefined);
  const cut = n === undefined ? kept : kept.slice(-n);
  const dropped = kept.length - cut.length;

  return [...(dropped > 0 ? [`... ${dropped} earlier lines not shown (--tail ${n})`] : []), ...cut].join("\n");
}
