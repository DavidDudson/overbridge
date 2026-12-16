/**
 * `overbridge hook` and `overbridge guard` (no subcommand) for a workspace launched by an older build: `ob` answers
 * (`crates/ob/src/legacy.rs`, which the kill switch cannot reach). Only when `ob` cannot run does this print the notice itself,
 * because the guard must never fail open: it blocks (exit 2), the recorder lets the call through. No imports: it runs on every tool call of such a workspace.
 */

const GONE = "the TypeScript hooks were removed; relaunch this workspace so its settings call ob-hook (ob-hook is missing or rust.hook is off: there are no hooks)";

/** Run `ob <which> ...args` with this process's stdio and return its exit code; without `ob`, print the notice and return the code a missing `ob` gets. */
export function legacyHook(which: "hook" | "guard", args: readonly string[]): number {
  try {
    const ran = Bun.spawnSync({ cmd: [process.env.OVERBRIDGE_OB || "ob", which, ...args], stdin: "inherit", stdout: "inherit", stderr: "inherit" });

    if (ran.exitCode !== null) return ran.exitCode;
  } catch {
    // ob is not on PATH: fall through to the notice
  }

  const message = `overbridge ${which}: ${GONE}`;

  if (args.includes("--agy")) {
    console.log(which === "guard" ? JSON.stringify({ decision: "deny", reason: `${message}; blocking to be safe` }) : "{}");

    return 0;
  }

  console.error(which === "guard" ? `${message}; blocking to be safe` : message);

  return which === "guard" ? 2 : 0;
}
