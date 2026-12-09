/**
 * A PR title or commit subject longer than `TITLE_MAX` is cut in lists, sidebars and `git log --oneline`, so the guard refuses
 * one and the agent writes a shorter one. Pure over the shell command line.
 */
import { commandInvocations } from "./check-scope";

export const TITLE_MAX = 72;

const refusal = (what: string, text: string) => `${what} is ${text.length} characters; keep it to ${TITLE_MAX} or fewer (aim for 50): a longer one is cut in PR lists, the sidebar and \`git log\`. Put the detail in the body`;

/** The value of the first `--flag value`, `--flag=value` or `-f value` among `args`. */
function flagValue(args: readonly string[], long: string, short: string): string | undefined {
  for (let i = 0; i < args.length; i++) {
    const a = args[i]!;

    if (a === long || a === short) return args[i + 1];

    if (a.startsWith(`${long}=`)) return a.slice(long.length + 1);

    if (a.startsWith(short) && a.length > short.length && !a.startsWith("--")) return a.slice(short.length);
  }

  return undefined;
}

/** Why `cmd` is refused for a PR title or commit subject over the limit, or undefined. A commit read from a file (`-F`) is not checked. */
export function titleRefusal(cmd: string): string | undefined {
  for (const inv of commandInvocations(cmd)) {
    if (inv.program === "gh" && inv.args[0] === "pr" && (inv.args[1] === "create" || inv.args[1] === "edit")) {
      const title = flagValue(inv.args, "--title", "-t")?.split("\n")[0];

      if (title && title.length > TITLE_MAX) return refusal("the PR title", title);
    }

    if (inv.program === "git" && inv.args.includes("commit")) {
      const subject = flagValue(inv.args, "--message", "-m")?.split("\n")[0];

      if (subject && subject.length > TITLE_MAX) return refusal("the commit subject", subject);
    }
  }

  return undefined;
}
