import { expect, test } from "bun:test";
import { cpSync, mkdtempSync, readFileSync, realpathSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { ghCommand, type GhDeps } from "../src/gh-bulk-cmd";

// crates/ob-work/tests/golden holds what this CLI prints over the fixture root there; the Rust side replays it.
// `UPDATE_GOLDEN=1 bun test test/ob-work-golden.test.ts` rewrites the files.
const golden = join(import.meta.dir, "..", "crates", "ob-work", "tests", "golden");
const cli = join(import.meta.dir, "..", "src", "cli.ts");

const printed = (args: string[], read: string): string => {
  const root = realpathSync(mkdtempSync(join(tmpdir(), "ob-work-golden-")));

  cpSync(join(golden, "root"), root, { recursive: true });
  const env = { ...process.env, OVERBRIDGE_ROOT: root, OVERBRIDGE_NAME: "w", HOME: join(root, "home"), CLAUDE_CONFIG_DIR: join(root, "claude") };
  const p = Bun.spawnSync({ cmd: ["bun", cli, ...args], env, cwd: join(root, "w", "app"), stdout: "pipe", stderr: "pipe" });
  const out = read === "" ? p.stdout.toString() : readFileSync(join(root, read), "utf8");

  return out.replaceAll(root, "<ROOT>").replace(/"at":\d+/, '"at":0');
};

const cases: [string, string[], string][] = [
  ["whoami.txt", ["whoami"], ""],
  ["ahead.txt", ["ahead"], ""],
  ["ahead-json.txt", ["ahead", "--json"], ""],
  ["prereqs.txt", ["prereqs"], ""],
  ["skill-begin.txt", ["skill", "begin", "loop-item", "--phase", "plan,read-item", "--config", "commands.test,loop.pr"], ""],
  ["phase-implement.txt", ["phase", "implement", "--stack", "2/3"], ".overbridge/phase/w.json"],
];

// `gh` asks the server: both sides answer from gh-reply.json, so the printed text is the command's alone.
const ghCases: [string, string[]][] = [
  ["gh-issues.txt", ["issues", "12", "13", "--repo", "acme/app"]],
  ["gh-issues-json.txt", ["issues", "12", "13", "--repo", "acme/app", "--json"]],
];

test.each(ghCases)("%s is what gh prints", async (file, args) => {
  const reply = JSON.parse(readFileSync(join(golden, "gh-reply.json"), "utf8"));
  let got = "";
  const deps: GhDeps = { send: async () => reply, repo: () => undefined, claimed: () => undefined, out: (t) => void (got += t), err: (t) => void (got += t) };

  await ghCommand(args, deps);
  if (process.env.UPDATE_GOLDEN) writeFileSync(join(golden, file), got);
  expect(got).toBe(readFileSync(join(golden, file), "utf8"));
});

test.each(cases)("%s is what the CLI prints", (file, args, read) => {
  const got = printed(args, read);

  if (process.env.UPDATE_GOLDEN) writeFileSync(join(golden, file), got);
  expect(got).toBe(readFileSync(join(golden, file), "utf8"));
});
