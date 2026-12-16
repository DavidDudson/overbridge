/**
 * What `overbridge hook` and `overbridge guard` (without a subcommand) do now that the hooks run in Rust (`ob-hook`).
 * A workspace launched by an older build still has them in its settings: the guard blocks (it never fails open) and
 * says how to get the new hooks; the recorder says the same and lets the call through. No imports: it runs on every tool call of such a workspace.
 */

const GONE = "the TypeScript hooks were removed; relaunch this workspace so its settings call ob-hook (ob-hook is missing or rust.hook is off: there are no hooks)";

/** Print the notice in `agy`'s or Claude's shape and return the exit code. */
export function legacyHook(which: "hook" | "guard", agy: boolean): number {
  const message = `overbridge ${which}: ${GONE}`;

  if (agy) {
    console.log(which === "guard" ? JSON.stringify({ decision: "deny", reason: `${message}; blocking to be safe` }) : "{}");

    return 0;
  }

  console.error(which === "guard" ? `${message}; blocking to be safe` : message);

  return which === "guard" ? 2 : 0;
}
