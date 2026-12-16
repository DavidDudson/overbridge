#!/usr/bin/env bun
// Entry point. Kept free of static imports: `hook` runs on every Claude tool call and `git-hook` on every
// git hook an agent's git runs, so neither may load the rest of the CLI; each branch imports only what it needs.
export {};

const argv = Bun.argv.slice(2);

// the hooks run in Rust now: a workspace launched by an older build still calls these, so they answer without loading the CLI
if (argv[0] === "hook") {
  const { legacyHook } = await import("./legacy-hook");
  process.exit(legacyHook("hook", argv[1] === "--agy"));
}

// the words after `guard` that name a subcommand (`propose`, `apply`...) need the CLI, the flags do not
if (argv[0] === "guard" && (argv[1] === undefined || argv[1].startsWith("--"))) {
  const { legacyHook } = await import("./legacy-hook");
  process.exit(legacyHook("guard", argv.includes("--agy")));
}

if (argv[0] === "git-hook") {
  const { gitHookMain } = await import("./git-hook");
  process.exit(await gitHookMain(argv.slice(1)));
}

const { run } = await import("./main");

await run(argv);
