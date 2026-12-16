import { expect, test } from "bun:test";
import { cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

// `ob top refresh` answers natively over the fixture root in crates/ob-cli/tests/golden/top-root (crates/ob-cli/tests/top_refresh.rs
// replays the same cases against the Rust port). The golden files are what this CLI writes there: this fails when they go stale.
const golden = join(import.meta.dir, "..", "crates", "ob-cli", "tests", "golden");
const cli = join(import.meta.dir, "..", "src", "cli.ts");

/** A copy of the fixture root and a `gh` first on PATH that records every call and fails: the refresh must not need one. */
function sandbox() {
  const dir = mkdtempSync(join(tmpdir(), "top-refresh-"));
  const root = join(dir, "root");
  const bin = join(dir, "bin");
  cpSync(join(golden, "top-root"), root, { recursive: true });
  mkdirSync(bin);
  writeFileSync(join(bin, "gh"), `#!/bin/sh\necho "$@" >> ${join(dir, "gh.log")}\nexit 1\n`, { mode: 0o755 });

  return { root, bin, ghLog: join(dir, "gh.log") };
}

const masked = (text: string) => text.replace(/^ {2}"at": \d+,$/m, '  "at": 0,');

const cases: [string, string[], string][] = [
  ["claimed branch keeps links, headline and title", ["top", "refresh", "--ws", "ws"], "top-refresh.json"],
  ["forced refresh is the same", ["top", "refresh", "--force", "--ws", "ws"], "top-refresh.json"],
  ["no claim and no old cache", ["top", "refresh", "--ws", "bare"], "top-refresh-bare.json"],
];

test.each(cases)("%s", (_name, args, file) => {
  const { root, bin, ghLog } = sandbox();
  const env = { ...process.env, OVERBRIDGE_ROOT: root, OVERBRIDGE_NAME: "", PATH: `${bin}:${process.env.PATH}` };
  const p = Bun.spawnSync({ cmd: ["bun", cli, ...args], env, stdout: "pipe", stderr: "pipe" });
  const ws = args[args.length - 1];

  expect({ code: p.exitCode, stdout: p.stdout.toString(), stderr: p.stderr.toString() }).toEqual({ code: 0, stdout: "", stderr: "" });
  expect(existsSync(ghLog)).toBe(false);
  expect(masked(readFileSync(join(root, ".overbridge", "top", `${ws}.json`), "utf8"))).toBe(readFileSync(join(golden, file), "utf8"));
});
