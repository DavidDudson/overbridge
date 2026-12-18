#!/usr/bin/env bun
// Entry point. Kept free of static imports: `hook` runs on every Claude tool call and `git-hook` on every
// git hook an agent's git runs, so neither may load the rest of the CLI; each branch imports only what it needs.
export {};

const argv = Bun.argv.slice(2);

{
  const { removedEnvError } = await import("./removed-env");
  const stale = removedEnvError(process.env);

  if (stale !== undefined) {
    console.error(stale);
    process.exit(1);
  }
}

if (argv[0] === "git-hook") {
  const { gitHookMain } = await import("./git-hook");
  process.exit(await gitHookMain(argv.slice(1)));
}

const { run } = await import("./main");

await run(argv);
