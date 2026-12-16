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
  ["worklist-show.txt", "worklist-root", ["worklist", "show"]],
  ["config-get-string.txt", "config-root", ["config", "get", "commands.test", "ws/app"]],
  ["config-get-map.txt", "config-root", ["config", "get", "commands", "ws/app"]],
];

test.each(cases)("%s is what the CLI prints", (file, root, args) => {
  const target = args.map((a) => (a.startsWith("ws/") ? join(golden, root, a) : a));

  expect(printed(root, target)).toBe(readFileSync(join(golden, file), "utf8"));
});

// the files name the fixture root as @ROOT@, so they hold on any machine
const rooted: [string, string[]][] = [
  ["ext-list.txt", ["ext", "list"]],
  ["ext-loop-item-plan.txt", ["ext", "loop-item", "plan"]],
  ["ext-loop-item-read-item.txt", ["ext", "loop-item", "read-item"]],
  ["ext-other-plan.txt", ["ext", "other", "plan"]],
  ["ext-all-plan.txt", ["ext", "all", "plan"]],
  ["ext-none.txt", ["ext", "loop-item", "missing"]],
];

test.each(rooted)("%s is what the CLI prints", (file, args) => {
  const root = join(golden, "ext-root");

  expect(printed("ext-root", args)).toBe(readFileSync(join(golden, file), "utf8").replaceAll("@ROOT@", root));
});
