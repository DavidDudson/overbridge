/** Package runners that download and run code on the fly. An agent that thinks it needs one stops and asks the user. */

const WRAPPERS = String.raw`(?:\w+=\S*\s+|(?:env|sudo|time|nice|nohup|exec|command|timeout)\s+(?:-\S+\s+|\d+\s+)*|(?:ba|z|da|k)?sh\s+-\w*c\s+['"]?)*`;
const LEAD = String.raw`(?:^|[;&|(\x60\n])\s*`;
const PATH = String.raw`(?:\S*/)?`;
const RUNNER = new RegExp(
  LEAD + WRAPPERS + PATH + String.raw`(?:npx|bunx|pnpx|(?:pnpm|yarn)\s+dlx|bun\s+x|npm\s+exec)(?=\s|$|['"])`,
);

/** Reason to refuse `cmd` when it runs npx, bunx, pnpx or an equivalent (`pnpm dlx`, `yarn dlx`, `bun x`, `npm exec`); undefined otherwise. */
export function runnerRefusal(cmd: string): string | undefined {
  return RUNNER.test(cmd)
    ? "npx, bunx, pnpx and their equivalents download and run unpinned code: use a tool that is already installed (a package bin by name, or the repo's dev shell). If none fits, stop and ask the user."
    : undefined;
}
