import { commandInvocations, invocations } from "./check-scope";
import { DEFAULT_REQUIRE_CHECK_SCRIPTS } from "./project-config";
import { isString } from "./util";

/**
 * Which `overbridge check` commands are heavy: the ones that compile Angular or run a whole toolchain (ngc, `ng build`,
 * `nx run`/`run-many`/`affected`, tsc, bundlers, test runners). They queue under `check-queue.heavy-max-parallel` and
 * run with `heavy-threads` and `heavy-memory-mb`. Pure.
 */

/** Programs that compile or bundle code or run a test suite; one of them in command position makes a check heavy. */
export const HEAVY_PROGRAMS: ReadonlySet<string> = new Set(["ng", "ngc", "ng-packagr", "nx", "tsc", "vue-tsc", "karma", "cypress", "playwright", "webpack", "vite", "esbuild", "rollup", "rspack", "turbo", "storybook", "vitest", "jest", "bun test"]);

/** `nx` subcommands that only read the project graph or configuration. */
const LIGHT_NX = new Set(["graph", "show", "list", "report", "reset", "daemon", "format:check", "format:write", "format", "connect", "login", "logout", "init", "--version", "-v", "--help", "-h"]);

const isLight = (program: string, args: readonly string[]): boolean => {
  const first = args.find((a) => !a.startsWith("-") || a === "--version" || a === "--help");

  if (program === "nx") return first === undefined ? false : LIGHT_NX.has(first);

  return args.includes("--version") || args.includes("--help");
};

/** Whether the shell command (as `overbridge check` words, or one string) runs a heavy compile or test. */
export function isHeavy(cmd: string | readonly string[]): boolean {
  const invs = isString(cmd) ? commandInvocations(cmd) : invocations(cmd);

  return invs.some((inv) => {
    if (inv.isPackageScript) return DEFAULT_REQUIRE_CHECK_SCRIPTS.includes(inv.program.split(":")[0]!) && inv.program !== "check";

    return HEAVY_PROGRAMS.has(inv.program) && !isLight(inv.program, inv.args);
  });
}
