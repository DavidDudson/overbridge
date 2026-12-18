import { describe, expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { errorMessage } from "../src/util";
import { defaultConfig, getConfigValue, loadRepoConfig, parseConfig, suggest, validateConfig } from "../src/project-config";

const err = (yaml: string): string => {
  try {
    parseConfig(yaml, "overbridge.yml");
  } catch (e) {
    return errorMessage(e);
  }

  throw new Error("expected parseConfig to throw");
};

describe("parseConfig", () => {
  test("empty file gives defaults", () => {
    expect(parseConfig("")).toEqual(defaultConfig());
    expect(parseConfig("# only a comment\n")).toEqual(defaultConfig());
  });

  test("parses a full config", () => {
    const c = parseConfig(`
version: 1
project-management:
  name: jira
  project: ENG
  url: https://example.atlassian.net
apps:
  - id: web
    start: pnpm dev --port {port}
    ports: [3000, 3001]
ide: zed
`);

    expect(c.projectManagement).toEqual({ name: "jira", project: "ENG", url: "https://example.atlassian.net" });
    expect(c.apps).toHaveLength(1);
    expect(c.apps[0]!.ports).toEqual([3000, 3001]);
    expect(c.ide?.name).toBe("zed");
  });

  test("parses project-management.tech-debt", () => {
    const pm = (yaml: string) => parseConfig(`project-management: { name: github, project: o/r${yaml} }`).projectManagement;
    expect(pm(", tech-debt: 42")?.techDebt).toBe("42");
    expect(pm(", tech-debt: 'label:debt'")?.techDebt).toBe("label:debt");
    expect(pm("")).not.toHaveProperty("techDebt");
  });

  test("accepts a numeric GitHub project number", () => {
    expect(parseConfig("project-management: { name: github, project: 4 }").projectManagement?.project).toBe("4");
  });

  test("rejects unknown keys with a suggestion", () => {
    const m = err("project-managment: { name: github, project: x }");
    expect(m).toContain("overbridge.yml");
    expect(m).toContain("project-managment: unknown key, did you mean 'project-management'?");
  });

  test("lists allowed keys when nothing is close", () => {
    expect(err("zzzzzzzzzz: 1")).toContain("allowed: version, project-management, board, apps, commands, review, ci, ide");
  });

  test("names the key for a bad provider", () => {
    expect(err("project-management: { name: gitlab, project: x }")).toContain(
      'project-management.name: expected one of github, jira (got "gitlab")',
    );
  });

  test("reports every problem at once", () => {
    const m = err("project-management: { name: github }\nide: emacs\nversion: 2");
    expect(m).toContain("project-management.project: required");
    expect(m).toContain("ide: expected one of");
    expect(m).toContain("version: unsupported version 2");
  });

  test("validates apps", () => {
    const m = err("apps:\n  - id: a\n  - id: b\n    start: x\n    stat: y\n  - id: b\n    start: x");
    expect(m).toContain("apps[0].start: required");
    expect(m).toContain("apps[1].stat: unknown key, did you mean 'start'?");
    expect(m).toContain("apps[2].id: duplicate app id 'b'");
  });

  test("parses commands and review", () => {
    const c = parseConfig(`
commands:
  test: pnpm test
  format: pnpm format
review:
  personas: [security, naming]
  exclude: [pr-size]
  local-dir: .review
`);

    expect(c.commands).toEqual({ test: "pnpm test", format: "pnpm format" });
    expect(c.review).toEqual({ personas: ["security", "naming"], exclude: ["pr-size"], localDir: ".review", shipPr: true, maxParallel: 0, record: true, coderabbit: { enabled: "auto", flags: [], timeoutSeconds: 300, pendingSeconds: 300 } });
  });
});

describe("parseConfig, review and icebox", () => {
  test("review.ship-pr defaults on, can be turned off, and must be a boolean", () => {
    expect(parseConfig("commands: {}").review.shipPr).toBe(true);
    expect(parseConfig("review:\n  ship-pr: false\n").review.shipPr).toBe(false);
    expect(() => parseConfig("review:\n  ship-pr: maybe\n")).toThrow("review.ship-pr: expected true or false");
  });

  test("pre-commit skips by default; skip and run come from the file", () => {
    expect(parseConfig("version: 1").preCommit).toEqual({ skip: true });
    expect(parseConfig("pre-commit: { skip: false }").preCommit).toEqual({ skip: false });
    expect(parseConfig("pre-commit: { run: 'pnpm fix {base}' }").preCommit).toEqual({ skip: true, run: "pnpm fix {base}" });
    expect(err("pre-commit: { skip: maybe }")).toContain("pre-commit.skip: expected true or false");
    expect(err("pre-commit: { skp: true }")).toContain("did you mean 'skip'");
  });

  test("icebox.prune lists repo-relative paths and defaults to none", () => {
    expect(parseConfig("icebox: { prune: [node_modules, target/debug] }").icebox.prune).toEqual(["node_modules", "target/debug"]);
    expect(parseConfig("version: 1").icebox.prune).toEqual([]);
  });

  test("icebox.idle-days is a positive whole number and unset by default", () => {
    expect(parseConfig("icebox: { idle-days: 14 }").icebox.idleDays).toBe(14);
    expect(parseConfig("version: 1").icebox.idleDays).toBeUndefined();
    expect(err("icebox: { idle-days: 0 }")).toContain("icebox.idle-days");
    expect(err("icebox: { idle-days: soon }")).toContain("icebox.idle-days");
  });

  test("browser defaults to manual, workspace profile and a 10 minute idle close", () => {
    expect(parseConfig("version: 1").browser).toEqual({ mode: "manual", idleCloseMinutes: 10, profile: "workspace" });
    expect(parseConfig("browser: { mode: auto, idle-close-minutes: 0, profile: repo }").browser).toEqual({ mode: "auto", idleCloseMinutes: 0, profile: "repo" });
  });

  test("a bare false mode is off, as YAML 1.1 reads an unquoted off", () => {
    expect(parseConfig("browser: { mode: false }").browser.mode).toBe("off");
  });

  test.each([
    ["browser: { mode: sometimes }", "browser.mode"],
    ["browser: { profile: shared }", "browser.profile"],
    ["browser: { idle-close-minutes: -1 }", "browser.idle-close-minutes"],
    ["browser: { idle-close-minutes: 1.5 }", "browser.idle-close-minutes"],
    ["browser: { zap: 1 }", "browser.zap"],
  ])("%s is refused naming %s", (text, key) => {
    expect(err(text)).toContain(key);
  });

  test("icebox.prune refuses paths that leave the repo or glob", () => {
    for (const bad of ["/etc", "../x", "a/../../x", ".", "*.o", "a[b]", ".git", "./.git/", ".claude", ":(exclude)x", "a//b"]) {
      expect(err(`icebox: { prune: ["${bad}"] }`)).toContain("icebox.prune");
    }

    expect(err("icebox: { zap: 1 }")).toContain("icebox");
  });

  test("review defaults: auto-select personas, no excludes, standard local dir", () => {
    expect(parseConfig("review: {}").review).toEqual({ exclude: [], localDir: ".overbridge/personas", shipPr: true, maxParallel: 0, record: true, coderabbit: { enabled: "auto", flags: [], timeoutSeconds: 300, pendingSeconds: 300 } });
  });

  test("review.coderabbit defaults to auto, and parses enabled, flags and timeout-seconds", () => {
    expect(parseConfig("review: {}").review.coderabbit).toEqual({ enabled: "auto", flags: [], timeoutSeconds: 300, pendingSeconds: 300 });
    const c = parseConfig("review:\n  coderabbit:\n    enabled: true\n    flags: [--deep, --fresh]\n    timeout-seconds: 1800\n").review.coderabbit;
    expect(c).toEqual({ enabled: true, flags: ["--deep", "--fresh"], timeoutSeconds: 1800, pendingSeconds: 300 });
    expect(parseConfig("review:\n  coderabbit: { enabled: false }\n").review.coderabbit.enabled).toBe(false);
  });

  test("review.coderabbit rejects a bad value, an unknown key, a key in flags and the flags overbridge sets", () => {
    expect(() => parseConfig("review:\n  coderabbit: { enabled: sometimes }\n")).toThrow("review.coderabbit.enabled: expected true, false or auto");
    expect(() => parseConfig("review:\n  coderabbit: { timeout-seconds: 0 }\n")).toThrow("review.coderabbit.timeout-seconds");
    expect(() => parseConfig("review:\n  coderabbit: { timeout: 5 }\n")).toThrow("review.coderabbit.timeout: unknown key");
    expect(() => parseConfig("review:\n  coderabbit: { flags: ['--api-key=abc'] }\n")).toThrow("never put an API key");
    expect(() => parseConfig("review:\n  coderabbit: { flags: ['--base', main] }\n")).toThrow("overbridge sets --base");
    expect(() => parseConfig("review:\n  coderabbit: yes\n")).toThrow("review.coderabbit: expected a mapping");
  });

  test("review.max-parallel and review.record parse and validate", () => {
    const c = parseConfig("review:\n  max-parallel: 3\n  record: false\n").review;
    expect([c.maxParallel, c.record]).toEqual([3, false]);
    expect(() => parseConfig("review:\n  max-parallel: 0\n")).toThrow("review.max-parallel");
    expect(() => parseConfig("review:\n  record: maybe\n")).toThrow("review.record: expected true or false");
  });

  test("validates commands and review", () => {
    const m = err("commands:\n  tset: x\n  lint: ''\nreview:\n  personas: security\n  exclude: [a, 1]\n  dir: x");
    expect(m).toContain("commands.tset: unknown key, did you mean 'test'?");
    expect(m).toContain("commands.lint: expected a non-empty string");
    expect(m).toContain("review.personas: expected a list of strings");
    expect(m).toContain("review.exclude[1]: expected a non-empty string");
    expect(m).toContain("review.dir: unknown key");
    expect(err("commands: pnpm test")).toContain("commands: expected a mapping");
  });

  test("invalid YAML names the file", () => {
    expect(err("a: [unclosed")).toContain("overbridge.yml: invalid YAML");
  });
});

describe("loadRepoConfig", () => {
  test("missing file means defaults", () => {
    const dir = mkdtempSync(join(tmpdir(), "overbridge-cfg-"));
    const saved = process.env.OVERBRIDGE_ROOT;
    process.env.OVERBRIDGE_ROOT = join(dir, "no-root"); // keep a real root config.yml out of the test

    try {
      expect(loadRepoConfig(dir)).toEqual(defaultConfig());
      mkdirSync(join(dir, "sub"));
      writeFileSync(join(dir, "overbridge.yml"), "ide: vscode\n");
      expect(loadRepoConfig(dir).ide?.name).toBe("vscode");
    } finally {
      saved === undefined ? delete process.env.OVERBRIDGE_ROOT : (process.env.OVERBRIDGE_ROOT = saved);
      rmSync(dir, { recursive: true, force: true });
    }
  });
});

describe("suggest", () => {
  test("finds near misses only", () => {
    expect(suggest("aps", ["apps", "ide"])).toBe("apps");
    expect(suggest("qqqqqq", ["apps", "ide"])).toBeUndefined();
  });
});

describe("getConfigValue", () => {
  const c = parseConfig("project-management: { name: github, project: o/r }\ncommands: { test: pnpm test }");
  test("reads dotted keys in file spelling", () => {
    expect(getConfigValue(c, "commands.test")).toBe("pnpm test");
    expect(getConfigValue(c, "project-management.name")).toBe("github");
    expect(getConfigValue(c, "review.local-dir")).toBe(".overbridge/personas");
    expect(getConfigValue(c, "review.exclude")).toEqual([]);
    expect(getConfigValue(c, "review.ship-pr")).toBe(true);
  });
  test("unset or missing paths are undefined", () => {
    expect(getConfigValue(c, "commands.build")).toBeUndefined();
    expect(getConfigValue(c, "nope.deeper")).toBeUndefined();
    expect(getConfigValue(c, "commands.test.deeper")).toBeUndefined();
  });
});

describe("board columns", () => {
  test("maps column names, lower-cased, to work statuses", () => {
    expect(parseConfig("board:\n  columns:\n    Ready: todo\n    In Review: in-progress\n").boardColumns).toEqual({ ready: "todo", "in review": "in-progress" });
    expect(parseConfig("").boardColumns).toEqual({});
  });

  test("rejects an unknown status and an unknown key", () => {
    expect(() => parseConfig("board:\n  columns:\n    Ready: soon\n")).toThrow("board.columns.Ready");
    expect(() => parseConfig("board:\n  column: {}\n")).toThrow("board");
  });
});

describe("worklist-scope", () => {
  const pm = (extra: string) => `project-management:\n  name: github\n  project: o/r\n${extra}`;
  test("reads a scope and defaults to none set", () => {
    expect(parseConfig(pm("  worklist-scope: all\n")).projectManagement?.worklistScope).toBe("all");
    expect(parseConfig(pm("")).projectManagement?.worklistScope).toBeUndefined();
  });
  test("rejects an unknown scope", () => {
    expect(() => parseConfig(pm("  worklist-scope: everyone\n"))).toThrow("worklist-scope");
  });
});

describe("ci config", () => {
  test("gates come from the root config only", () => {
    expect(validateConfig({ ci: { gates: ["policy"] } }, "config.yml", { root: true }).ci.gates).toEqual(["policy"]);
    expect(() => validateConfig({ ci: { gates: ["policy"] } }, "overbridge.yml")).toThrow(/only allowed in the root config/);
    expect(() => validateConfig({ ci: null }, "overbridge.yml")).toThrow(/only allowed in the root config/);
  });

  test("rejects a bad regex, a non-mapping and unknown keys", () => {
    expect(() => validateConfig({ ci: { gates: ["("] } }, "config.yml", { root: true })).toThrow(/not a valid regular expression/);
    expect(() => validateConfig({ ci: "x" }, "config.yml", { root: true })).toThrow(/expected a mapping/);
    expect(() => validateConfig({ ci: { nope: 1 } }, "config.yml", { root: true })).toThrow(/nope/);
  });
});
