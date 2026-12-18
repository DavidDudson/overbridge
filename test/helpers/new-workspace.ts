import { join } from "node:path";

const CLI = join(import.meta.dir, "..", "..", "src", "cli.ts");
const COMMANDS = join(import.meta.dir, "..", "..", "src", "commands");

/**
 * The argv that runs `overbridge <args>` with bun alone. `new` is Rust-only now (no tab opens in these suites), so it runs the
 * TypeScript `createWorkspace` that `start` and the PM flow still share, in a child so cwd and env apply; every other command
 * is the TypeScript CLI.
 */
export function tsCli(args: string[]): string[] {
  const [command, name, ...flags] = args;

  if (command !== "new") return [process.execPath, CLI, ...args];
  const repos = flags.flatMap((flag, at) => (flags[at - 1] === "-r" ? [flag] : []));
  const at = flags.indexOf("--agent");
  const agent = at < 0 ? undefined : flags[at + 1];
  const script = `import { createWorkspace } from ${JSON.stringify(COMMANDS)}; createWorkspace(${JSON.stringify(name)}, ${JSON.stringify(repos)}, ${JSON.stringify(agent)});`;

  return [process.execPath, "-e", script];
}
