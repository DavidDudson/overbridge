import { expect, test } from "bun:test";
import { readFileSync, utimesSync } from "node:fs";
import { dirname, join } from "node:path";

// The files crates/ob-cli/tests/golden hold are what this CLI prints over the fixture roots there; the Rust side replays them.
const golden = join(import.meta.dir, "..", "crates", "ob-cli", "tests", "golden");
const cli = join(import.meta.dir, "..", "src", "cli.ts");

const printed = (root: string, args: string[]): string => {
  const env = { ...process.env, OVERBRIDGE_ROOT: join(golden, root), OVERBRIDGE_NAME: "" };

  // `help` lists the `overbridge-<name>` executables found on PATH, so its golden is read with none but bun's folder
  if (args[0] === "help") env.PATH = dirname(Bun.which("bun") ?? "/usr/bin/bun");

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
  ["help.txt", "root", ["help"]],
  ["native-tools-ls.txt", "root", ["native-tools", "ls"]],
  ["native-tools-md.txt", "root", ["native-tools", "md"]],
];

test.each(cases)("%s is what the CLI prints", (file, root, args) => {
  const target = args.map((a) => (a.startsWith("ws/") ? join(golden, root, a) : a));

  expect(printed(root, target)).toBe(readFileSync(join(golden, file), "utf8"));
});

// the logs-root files are stamped far ahead of now (as tests/golden.rs does), so `logs ls` prints "0s ago"
const logStamps: [string, number][] = [
  ["server.s1.1.log", 0],
  ["server.s1.2.log", 60],
  ["sidebar-pane.s2.1.log", 30],
  ["cli.s3.1.log", 10],
];

const logCases: [string, string, string[]][] = [
  ["logs-ls.txt", "logs-root", ["logs", "ls"]],
  ["logs-tail.txt", "logs-root", ["logs", "tail"]],
  ["logs-tail-server-3.txt", "logs-root", ["logs", "tail", "server", "--lines", "3"]],
  ["logs-tail-server-warn.txt", "logs-root", ["logs", "tail", "server", "--level", "warn"]],
  ["logs-tail-n2-error.txt", "logs-root", ["logs", "tail", "-n", "2", "--level", "error"]],
  ["logs-tail-none.txt", "logs-root", ["logs", "tail", "nosuch"]],
  ["logs-path-server.txt", "logs-root", ["logs", "path", "server"]],
  ["logs-path.txt", "logs-root", ["logs", "path"]],
  ["logs-path-none.txt", "logs-root", ["logs", "path", "nosuch"]],
  ["logs-ls-empty.txt", "root", ["logs", "ls"]],
  ["logs-tail-empty.txt", "root", ["logs", "tail"]],
  ["logs-tail-empty-component.txt", "root", ["logs", "tail", "server"]],
  ["logs-path-empty.txt", "root", ["logs", "path"]],
];

test.each(logCases)("%s is what the CLI prints", (file, root, args) => {
  for (const [name, secs] of logStamps) {
    const at = new Date((4_102_444_800 + secs) * 1000);

    utimesSync(join(golden, "logs-root", ".overbridge", "logs", name), at, at);
  }

  expect(printed(root, args)).toBe(readFileSync(join(golden, file), "utf8").replaceAll("@ROOT@", join(golden, root)));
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
