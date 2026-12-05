import { runnerIn } from "./check-scope";

/** Reason to refuse `cmd` when it runs npx, bunx, pnpx or an equivalent (`pnpm dlx`, `yarn dlx`, `bun x`, `npm exec`); undefined otherwise. An agent that thinks it needs one stops and asks the user. */
export function runnerRefusal(cmd: string): string | undefined {
  const runner = runnerIn(cmd);

  return runner
    ? `\`${runner}\` downloads and runs unpinned code: use a tool that is already installed (a package bin by name, or the repo's dev shell). If none fits, stop and ask the user.`
    : undefined;
}
