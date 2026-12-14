import { expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";

// The files crates/ob-cli/tests/golden hold are what this CLI prints over the fixture roots there; the Rust side replays them.
const golden = join(import.meta.dir, "..", "crates", "ob-cli", "tests", "golden");
const cli = join(import.meta.dir, "..", "src", "cli.ts");

const printed = (root: string, args: string[]): string => {
  const env = { ...process.env, OVERBRIDGE_ROOT: join(golden, root), OVERBRIDGE_NAME: "" };
  const p = Bun.spawnSync({ cmd: ["bun", cli, ...args], env, cwd: golden, stdout: "pipe", stderr: "pipe" });

  return p.stdout.toString();
};

const cases: [string, string, string[]][] = [
  ["status.txt", "root", ["status"]],
  ["status-json.txt", "root", ["status", "--json"]],
  ["repo-ls.txt", "root", ["repo", "ls"]],
  ["config-get-string.txt", "config-root", ["config", "get", "commands.test", "ws/app"]],
  ["config-get-map.txt", "config-root", ["config", "get", "commands", "ws/app"]],
];

test.each(cases)("%s is what the CLI prints", (file, root, args) => {
  const target = args.map((a) => (a.startsWith("ws/") ? join(golden, root, a) : a));

  expect(printed(root, target)).toBe(readFileSync(join(golden, file), "utf8"));
});
