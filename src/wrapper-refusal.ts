/**
 * The guard's refusal of a shell wrapper around `overbridge`: `set -o pipefail; overbridge check ... | tail`,
 * `bash -o pipefail -c '...'` and any `bash -c '...overbridge...'`. Such a wrapper hides the command's own output and
 * exit code behind a pipe, and breaks `overbridge check`'s command parsing; overbridge filters its own output natively.
 * Pure: `view` is the command as `shellView` shows it, and `callsOverbridge` whether it invokes `overbridge`.
 */

const PIPEFAIL = /\bpipefail\b/;
const SHELL_C = /(?:^|[\s;&|(`])(?:ba|z|da|k)?sh\s+(?:-{1,2}\S+\s+|\+o\s+\S+\s+)*-[a-zA-Z]*c\b/;

export const WRAPPER_REASON = [
  "do not wrap or pipe overbridge commands (no `set -o pipefail`, no `bash -c '...'`, no `| tail`/`| head`/`| rg`): the wrapper hides the exit code and the output overbridge already shapes.",
  "Call overbridge directly and use its own flags, which keep the command's exit code:",
  "  overbridge check <repo> --quiet -- <cmd>           one line on a pass, the last 40 lines on a failure",
  "  overbridge check <repo> --tail 30 -- <cmd>         only the last 30 lines",
  "  overbridge check <repo> --grep 'error|FAIL' -- <cmd>  only matching lines",
  "Other commands have native tools that return compact results (`pr_checks`, `pr_status`, `pr_context`, `status`, `history`); for another folder give the path (`overbridge check <repo> --dir <path>`, `git -C <dir>`), not a `cd`.",
].join("\n");

/** The reason `view` is refused, or undefined when it is not a wrapper around overbridge. */
export function wrapperRefusal(view: string, callsOverbridge: boolean): string | undefined {
  if (!callsOverbridge) return undefined;

  return PIPEFAIL.test(view) || SHELL_C.test(view) ? WRAPPER_REASON : undefined;
}
