#!/usr/bin/env bun
// Entry point. Kept free of static imports: `hook` runs on every Claude tool call and `git-hook` on every
// git hook an agent's git runs, so neither may load the rest of the CLI; each branch imports only what it needs.
export {};

const argv = Bun.argv.slice(2);

if (argv[0] === "hook") {
  const [{ hookMain }, { AgentKind }] = await Promise.all([import("./agent-hook"), import("./agent-kind")]);
  process.exit(await hookMain(argv[1] === "--agy" ? AgentKind.Agy : AgentKind.Claude));
}

if (argv[0] === "git-hook") {
  const { gitHookMain } = await import("./git-hook");
  process.exit(await gitHookMain(argv.slice(1)));
}

const { run } = await import("./main");

await run(argv);
