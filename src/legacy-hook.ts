/**
 * `overbridge hook` and `overbridge guard` (no subcommand) for a workspace launched by an older build: `ob` answers
 * (`crates/ob/src/legacy.rs`, which the kill switch cannot reach). The guard must never fail open, so `ob`'s answer counts only when it
 * is the one `ob` gives (exit 2, or exit 0 with the deny JSON for agy); anything else, or no `ob`, prints the notice here.
 * No imports: it runs on every tool call of such a workspace.
 */

const GONE = "the TypeScript hooks were removed; relaunch this workspace so its settings call ob-hook (ob-hook is missing or rust.hook is off: there are no hooks)";

/** Set on the `ob` child so an `ob` that hands the call back here cannot start another. */
const FORWARDED = "OVERBRIDGE_LEGACY_HOOK";

/** Run `ob <which> ...args` and return its exit code when it answered as expected, else print the notice and return the code for it. */
export function legacyHook(which: "hook" | "guard", args: readonly string[]): number {
  const agy = which === "guard" ? args.includes("--agy") : args[0] === "--agy";

  if (!process.env[FORWARDED]) {
    try {
      const ran = Bun.spawnSync({ cmd: [process.env.OVERBRIDGE_OB || "ob", which, ...args], env: { ...process.env, [FORWARDED]: "1" }, stdin: "inherit", stdout: "pipe", stderr: "pipe" });
      const out = ran.stdout.toString();
      const blocked = which === "guard" && (agy ? ran.exitCode === 0 && out.includes('"decision":"deny"') : ran.exitCode === 2);

      if (which === "hook" ? ran.exitCode === 0 : blocked) {
        process.stdout.write(out);
        process.stderr.write(ran.stderr.toString());

        return ran.exitCode ?? 0;
      }
    } catch {
      // ob is not on PATH: fall through to the notice
    }
  }

  const message = `overbridge ${which}: ${GONE}`;

  if (agy) {
    console.log(which === "guard" ? JSON.stringify({ decision: "deny", reason: `${message}; blocking to be safe` }) : "{}");

    return 0;
  }

  console.error(which === "guard" ? `${message}; blocking to be safe` : message);

  return which === "guard" ? 2 : 0;
}
