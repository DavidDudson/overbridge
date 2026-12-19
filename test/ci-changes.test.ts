import { describe, expect, test } from "bun:test";

const run = (script: string, input: string, env: Record<string, string>) => {
  const p = Bun.spawnSync(["bash", `.github/scripts/${script}`], {
    stdin: new TextEncoder().encode(input),
    env: { PATH: process.env.PATH ?? "", ...env },
  });

  return { code: p.exitCode, out: p.stdout.toString(), err: p.stderr.toString() };
};

const areas = (paths: string[], env: Record<string, string> = { CI_PR: "true" }) =>
  Object.fromEntries(
    run("changes.sh", paths.join("\n"), env)
      .out.trim()
      .split("\n")
      .map((l) => l.split("=")),
  );

const off = { rust: "false", ts: "false", nix: "false", macos: "false", gui: "false" };

describe("changes.sh", () => {
  const table: [string, string[], Record<string, string>][] = [
    ["docs only", ["docs/stats-export.md", "README.md", "CLAUDE.md"], off],
    ["rust style guide is rust input", ["docs/rust-style.md"], { ...off, rust: "true" }],
    ["rust source", ["crates/ob-work/src/lib.rs"], { ...off, rust: "true" }],
    ["crate manifest reaches nix", ["crates/ob/Cargo.toml"], { ...off, rust: "true", nix: "true" }],
    ["lockfile reaches nix and the gui", ["Cargo.lock"], { ...off, rust: "true", nix: "true", gui: "true" }],
    ["gui crate", ["crates/ob-gui/src/shell.rs"], { ...off, rust: "true", gui: "true" }],
    ["a crate the gui links", ["crates/ob-proto/src/lib.rs"], { ...off, rust: "true", gui: "true" }],
    ["other crates leave the gui alone", ["crates/ob-work/src/lib.rs"], { ...off, rust: "true" }],
    ["gui bench harness", ["tools/gui-bench.ts"], { ...off, ts: "true", macos: "true", gui: "true" }],
    ["ts source runs macos on a PR", ["src/main.ts"], { ...off, ts: "true", macos: "true" }],
    ["skills are ts, not rust", ["plugin/skills/whip/SKILL.md"], { ...off, ts: "true", macos: "true" }],
    ["proto feeds both", ["proto/native-tools.json"], { ...off, rust: "true", ts: "true", macos: "true" }],
    ["workflow change runs all", [".github/workflows/ci.yml"], { rust: "true", ts: "true", nix: "true", macos: "true", gui: "true" }],
    ["unknown path runs all", ["something/new.bin"], { rust: "true", ts: "true", nix: "true", macos: "true", gui: "true" }],
    ["empty diff runs all", [], { rust: "true", ts: "true", nix: "true", macos: "true", gui: "true" }],
  ];

  test.each(table)("%s", (_n, paths, want) => {
    expect(areas(paths)).toEqual(want);
  });

  test("a push to main runs everything but macos", () => {
    expect(areas(["docs/a.md"], { CI_FULL: "true" })).toEqual({ rust: "true", ts: "true", nix: "true", macos: "false", gui: "true" });
  });
});

describe("no-new-ts.sh", () => {
  const table: [string, string, number][] = [
    ["no added files", "", 0],
    ["rust and docs", "crates/ob/src/lib.rs\ndocs/a.md", 0],
    ["a new source file", "src/new.ts", 1],
    ["a new test", "crates/x/src/lib.rs\ntest/new.test.ts", 1],
    ["a tsx file", "mods/x/ui.tsx", 1],
    ["a name that only contains ts", "docs/tsconfig.json\nnotes.tsv", 0],
  ];

  test.each(table)("%s", (_n, added, code) => {
    expect(run("no-new-ts.sh", added, {}).code).toBe(code);
  });
});

describe("ci-ok.sh", () => {
  const needs = (r: Record<string, string>) => JSON.stringify(Object.fromEntries(Object.entries(r).map(([k, v]) => [k, { result: v }])));
  const gates = { CHANGES_RESULT: "success", RUST: "false", TS: "true", NIX: "false", MACOS: "true" };

  const table: [string, Record<string, string>, Record<string, string>, number][] = [
    ["intended skips pass", { changes: "success", "rs-test": "skipped", "nix-linux": "skipped", typecheck: "success", "test-macos": "success" }, {}, 0],
    ["a failed job fails", { changes: "success", typecheck: "failure" }, {}, 1],
    ["a cancelled job fails", { changes: "success", typecheck: "cancelled" }, {}, 1],
    ["a skipped job in a changed area fails", { changes: "success", typecheck: "skipped" }, {}, 1],
    ["a broken changes job fails the gate", { changes: "failure", typecheck: "skipped" }, { CHANGES_RESULT: "failure" }, 1],
    ["config lint runs for ts-only changes", { changes: "success", "lint-config": "skipped" }, {}, 1],
    ["oxlint skipped without ts changes passes", { changes: "success", "lint-oxlint": "skipped" }, { TS: "false", MACOS: "false" }, 0],
    ["oxlint skipped with ts changes fails", { changes: "success", "lint-oxlint": "skipped" }, {}, 1],
    ["macos skipped on main passes", { changes: "success", "test-macos": "skipped" }, { MACOS: "false" }, 0],
  ];

  test.each(table)("%s", (_n, r, env, code) => {
    expect(run("ci-ok.sh", needs(r), { ...gates, ...env }).code).toBe(code);
  });
});
