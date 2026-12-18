import { expect, test } from "bun:test";
import { cpSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

// `overbridge worklist refresh` over the fixture in crates/ob-cli/tests/refresh, with a fake `gh` and `jira` first on PATH.
// The files in `expected` are what this CLI writes; crates/ob-cli/tests/worklist_refresh.rs requires the Rust refresh to write the same.
// `UPDATE_GOLDEN=1` rewrites them.
const fixture = join(import.meta.dir, "..", "crates", "ob-cli", "tests", "refresh");
const cli = join(import.meta.dir, "..", "src", "cli.ts");

/** The clock is the only thing that differs between two runs. */
const unclocked = (text: string) => text.replace(/("at": )\d+/g, "$10");

/** A bare repo per `configs/<name>.yml`, with the file committed on `origin/main`. */
function seedBare(root: string) {
  const git = { GIT_AUTHOR_NAME: "t", GIT_AUTHOR_EMAIL: "t@t", GIT_COMMITTER_NAME: "t", GIT_COMMITTER_EMAIL: "t@t" };

  for (const file of new Bun.Glob("*.yml").scanSync(join(fixture, "configs"))) {
    const bare = join(root, ".bare", file.replace(/\.yml$/, ".git"));

    const run = (args: string[], input?: string) => {
      const p = Bun.spawnSync({ cmd: ["git", "-C", bare, ...args], env: { ...process.env, ...git }, stdin: input === undefined ? undefined : new TextEncoder().encode(input), stdout: "pipe", stderr: "pipe" });
      expect(p.exitCode).toBe(0);

      return p.stdout.toString().trim();
    };

    mkdirSync(bare, { recursive: true });
    expect(Bun.spawnSync({ cmd: ["git", "init", "--bare", "--quiet", bare] }).exitCode).toBe(0);
    const blob = run(["hash-object", "-w", "--stdin"], readFileSync(join(fixture, "configs", file), "utf8"));
    const tree = run(["mktree"], `100644 blob ${blob}\toverbridge.yml\n`);
    const commit = run(["commit-tree", tree, "-m", "config"]);
    run(["update-ref", "refs/remotes/origin/main", commit]);
  }
}

// the second variant: a token names the account (`token-<Bun.hash>` in the values key) and an argument after `refresh` is ignored
// SAFETY: `[] as string[]` only types the empty argument list; no value is cast.
const variants = [
  { name: "a signed-in gh account", expected: "expected", token: undefined, args: new Array<string>() },
  { name: "a GH_TOKEN and a stray argument", expected: "expected-token", token: "t", args: ["--force"] },
];

for (const variant of variants) {
  test(`worklist refresh writes the cache, the values and the log line the Rust refresh must: ${variant.name}`, () => {
    refreshAgainstFixture(variant);
  });
}

function refreshAgainstFixture(variant: (typeof variants)[number]) {
  const dir = mkdtempSync(join(tmpdir(), "refresh-parity-"));

  try {
    const root = join(dir, "root");
    cpSync(join(fixture, "root"), root, { recursive: true });
    seedBare(root);
    mkdirSync(join(dir, "gh"));

    const env = {
      ...process.env,
      PATH: `${join(fixture, "bin")}:${process.env.PATH}`,
      OVERBRIDGE_ROOT: root,
      OVERBRIDGE_NAME: "",
      GH_CONFIG_DIR: join(dir, "gh"),
      GH_TOKEN: variant.token,
      GITHUB_TOKEN: undefined,
    } satisfies Record<string, string | undefined>;

    const p = Bun.spawnSync({ cmd: ["bun", cli, "worklist", "refresh", ...variant.args], env, cwd: root, stdout: "pipe", stderr: "pipe" });

    const got = {
      "stderr.txt": p.stderr.toString(),
      "worklist.json": unclocked(readFileSync(join(root, ".overbridge", "worklist.json"), "utf8")),
      "values.json": unclocked(readFileSync(join(root, ".overbridge", "values.json"), "utf8")),
    };

    expect(p.exitCode).toBe(0);
    expect(p.stdout.toString()).toBe("");

    for (const [name, text] of Object.entries(got)) {
      const want = join(fixture, variant.expected, name);

      if (process.env.UPDATE_GOLDEN) writeFileSync(want, text);
      else expect({ name, text }).toEqual({ name, text: readFileSync(want, "utf8") });
    }
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}
