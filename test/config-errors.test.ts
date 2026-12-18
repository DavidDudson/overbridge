import { describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { DEFAULT_CLASSES } from "../src/check-priority";
import { checkClassNames, getConfigValue, parseConfig, resolveConfig, rootLayersFrom, validateConfig } from "../src/project-config";
import { errorMessage } from "../src/util";

/** The message `parseConfig` throws for `yaml`, without the file-name header. */
function problems(yaml: string): string[] {
  try {
    parseConfig(yaml, "f.yml");
  } catch (e) {
    return errorMessage(e)
      .split("\n")
      .map((l) => l.trim())
      .filter((l) => l && l !== "f.yml:");
  }

  throw new Error("expected the config to be rejected");
}

const app = (extra: string) => `apps:\n  - id: a\n    start: x\n${extra}`;

describe("config validation messages", () => {
  test("each problem names its key path", () => {
    expect(problems("version: 2\n")).toEqual(["version: unsupported version 2 (this overbridge reads version 1)"]);
    expect(problems("ide: emacs\n")).toEqual(['ide: expected one of vscode, zed, webstorm, none (got "emacs")']);
    expect(problems("ide: 3\n")).toEqual(["ide: expected one of vscode, zed, webstorm, none, or a mapping with name, link, github"]);
    expect(problems("ide:\n  link: x://{path}\n")).toEqual(["ide.name: required"]);
    expect(problems("ide:\n  name: zed\n  github: yes please\n  lnk: x\n")).toEqual(["ide.lnk: unknown key, did you mean 'link'?", "ide.github: expected true or false"]);
    expect(problems('ide:\n  name: zed\n  link: "x://{file}"\n')).toEqual([
      "ide.link: unknown placeholder {file} (allowed: {path}, {line}, {relpath}, {owner}, {repo}, {sha})",
      "ide.link: needs {path} or {relpath}, so the link names a file",
    ]);
    expect(problems("project-management:\n  name: trello\n  project: x\n")).toEqual([
      'project-management.name: expected one of github, jira (got "trello")',
    ]);
    expect(problems("project-management:\n  name: github\n")).toEqual(["project-management.project: required"]);
    expect(problems("review:\n  personas: security\n")).toEqual(["review.personas: expected a list of strings"]);
  });

  test("check-inputs: a mapping of command to a non-empty glob list", () => {
    expect(problems("check-inputs: x\n")).toEqual(["check-inputs: expected a mapping of check command to a list of globs"]);
    expect(problems('check-inputs:\n  "bun install": []\n')).toEqual(["check-inputs.bun install: expected at least one glob"]);
    expect(problems('check-inputs:\n  "bun install": package.json\n')).toEqual(["check-inputs.bun install: expected a list of strings"]);
    expect(parseConfig('check-inputs:\n  "bun install": [package.json, bun.lock]\n', "f.yml").checkInputs).toEqual({ "bun install": ["package.json", "bun.lock"] });
  });

  test("loop.pr: a boolean that defaults to true", () => {
    expect(parseConfig("", "f.yml").loop).toEqual({ pr: true, approve: "ask" });
    expect(parseConfig("loop:\n  pr: false\n", "f.yml").loop).toEqual({ pr: false, approve: "ask" });
    expect(problems("loop:\n  pr: maybe\n")).toEqual(["loop.pr: expected true or false"]);
    expect(getConfigValue(parseConfig("loop:\n  pr: false\n", "f.yml"), "loop.pr")).toBe(false);
    expect(getConfigValue(parseConfig("", "f.yml"), "loop.pr")).toBe(true);
    expect(problems("loop: x\n")).toEqual(["loop: expected a mapping with pr, approve"]);
    expect(problems("loop:\n  nopr: true\n")[0]).toContain("loop.nopr: unknown key");
  });

  test("loop.approve: ask (default) or auto, and nothing else", () => {
    expect(parseConfig("loop:\n  approve: auto\n", "f.yml").loop).toEqual({ pr: true, approve: "auto" });
    expect(getConfigValue(parseConfig("", "f.yml"), "loop.approve")).toBe("ask");
    expect(getConfigValue(parseConfig("loop:\n  approve: auto\n", "f.yml"), "loop.approve")).toBe("auto");
    expect(problems("loop:\n  approve: true\n")).toEqual(["loop.approve: expected ask or auto"]);
    expect(problems("loop:\n  approve: yes\n")).toEqual(["loop.approve: expected ask or auto"]);
  });

  test("loop.approve set in the root defaults and overridden per repo", () => {
    const layers = rootLayersFrom({ defaults: { loop: { approve: "auto" } } }, "config.yml");
    expect(getConfigValue(resolveConfig(undefined, "app", "f.yml", layers), "loop.approve")).toBe("auto");
    expect(getConfigValue(resolveConfig({ loop: { approve: "ask" } }, "app", "f.yml", layers), "loop.approve")).toBe("ask");
  });

  test("loop.pr set in the root defaults reaches the resolved config", () => {
    const layers = rootLayersFrom({ defaults: { loop: { pr: false } } }, "config.yml");
    expect(getConfigValue(resolveConfig(undefined, "app", "f.yml", layers), "loop.pr")).toBe(false);
    expect(getConfigValue(resolveConfig({ loop: { pr: true } }, "app", "f.yml", layers), "loop.pr")).toBe(true);
  });

  test("a file that is not a mapping says so", () => {
    expect(() => parseConfig("- a\n", "f.yml")).toThrow("f.yml: expected a mapping at the top level");
  });
});

describe("config validation messages, typos and apps", () => {
  test("a typo gets a suggestion, a stranger lists the allowed keys", () => {
    expect(problems("commands:\n  tset: x\n")).toEqual(["commands.tset: unknown key, did you mean 'test'?"]);
    expect(problems("commands:\n  deploy: x\n")).toEqual([
      "commands.deploy: unknown key (allowed: lint, typecheck, test, build, format)",
    ]);
  });

  test("app errors carry the list index", () => {
    expect(problems("apps:\n  - id: a\n")).toEqual(["apps[0].start: required"]);
    expect(problems("apps:\n  - id: a\n    start: x\n  - id: a\n    start: y\n")).toEqual(["apps[1].id: duplicate app id 'a'"]);
    expect(problems(app("    prot: [1]\n"))).toEqual([
      "apps[0].prot: unknown key (allowed: id, label, dir, start, stop, prepare, ports, ready, open, when)",
    ]);
  });

  test("app ports, when and ready are checked", () => {
    expect(problems(app("    ports: [0, 70000]\n"))).toEqual(["apps[0].ports: expected a list of ports (1-65535)"]);
    expect(problems(app("    when: never\n"))).toEqual(['apps[0].when: expected one of always, feature-branch (got "never")']);
    expect(problems(app("    ready: { http: 'http://x', tcp: 1 }\n"))).toEqual(["apps[0].ready: set exactly one of http or tcp"]);
    expect(problems(app("    ready: { ftp: x }\n"))).toEqual([
      "apps[0].ready.ftp: unknown key, did you mean 'http'?",
      "apps[0].ready: set exactly one of http or tcp",
    ]);
  });

  test("an app id cannot reach outside the app's files", () => {
    for (const id of ["../x", "a/b", ".", "..", "a b", ".hidden"]) {
      const out = problems(`apps:\n  - id: ${JSON.stringify(id)}\n    start: x\n`);
      expect(out).toHaveLength(1);
      expect(out[0]).toStartWith("apps[0].id: ");
      expect(out[0]).toContain("must start with a letter or digit");
    }

    for (const id of ["web", "web-2", "db_1", "api.v2", "9lives"]) {
      expect(() => parseConfig(`apps:\n  - id: ${id}\n    start: x\n`, "f.yml")).not.toThrow();
    }
  });

  test("every problem is reported at once", () => {
    const out = problems("ide: emacs\nversion: 3\ncommands:\n  tset: x\n");
    expect(out).toHaveLength(3);
  });
});

describe("shell", () => {
  test("a string is a command prefix; a mapping adds the env command and key files", () => {
    expect(parseConfig("shell: nix develop --command\n", "f.yml").shell).toEqual({ enter: "nix develop --command", key: [] });
    expect(parseConfig("shell:\n  enter: e\n  env: v\n  key: [a, b]\n", "f.yml").shell).toEqual({ enter: "e", env: "v", key: ["a", "b"] });
    expect(parseConfig("version: 1\n", "f.yml").shell).toBeUndefined();
  });

  test("bad shapes name the key", () => {
    expect(problems("shell: 3\n")).toEqual(["shell: expected a command prefix or a mapping with enter, env, key"]);
    expect(problems("shell:\n  env: v\n")).toEqual(["shell.enter: required"]);
    expect(problems("shell:\n  enter: e\n  key: [a]\n")).toEqual(["shell.key: needs shell.env: the key only invalidates a cached env"]);
    expect(problems("shell:\n  enter: e\n  entr: x\n")).toEqual(["shell.entr: unknown key, did you mean 'enter'?"]);
    expect(problems("shell:\n  enter: e\n  env: v\n  key: [1, '']\n")).toHaveLength(2);
  });
});

describe("shipped example", () => {
  test("overbridge.example.yml is valid and exercises every top-level key", () => {
    const text = readFileSync(join(import.meta.dir, "..", "overbridge.example.yml"), "utf8");
    const config = parseConfig(text, "overbridge.example.yml");
    expect(config.projectManagement?.name).toBe("github");
    expect(config.apps.map((a) => a.id)).toEqual(["web"]);
    expect(Object.keys(config.commands).sort()).toEqual(["build", "format", "lint", "test", "typecheck"]);
    expect(config.ide?.name).toBe("vscode");
    expect(config.shell).toEqual({ enter: "direnv exec .", key: [] });
  });

  test("the repo's own overbridge.yml is valid", () => {
    const text = readFileSync(join(import.meta.dir, "..", "overbridge.yml"), "utf8");
    const config = parseConfig(text, "overbridge.yml");
    expect(config.projectManagement?.name).toBe("github");
    expect(config.apps).toEqual([]);
    expect(config.commands.test).toBe("just test");
  });
});

describe("check-queue", () => {
  test("a repo file's timeout-seconds is ignored, so a branch can't raise the limit", () => {
    expect(parseConfig("check-queue:\n  timeout-seconds: 600\n", "f.yml").checkQueue.timeoutSeconds).toBe(120);
    const rootLimit = rootLayersFrom({ defaults: { "check-queue": { "timeout-seconds": 90 } } }, "config.yml");
    expect(resolveConfig({ "check-queue": { "timeout-seconds": 600 } }, "app", "f.yml", rootLimit).checkQueue.timeoutSeconds).toBe(90);
    expect(resolveConfig({ "check-queue": null }, "app", "f.yml", rootLimit).checkQueue.timeoutSeconds).toBe(90);
  });

  test("a repo file's heavy caps are ignored too, so a branch can't turn them off", () => {
    const root = rootLayersFrom({ defaults: { "check-queue": { "heavy-max-parallel": 2, "heavy-threads": 3, "heavy-memory-mb": 2048 } } }, "config.yml");
    const repo = { "check-queue": { "heavy-max-parallel": 0, "heavy-threads": 0, "heavy-memory-mb": 0, "max-parallel": 3 } };
    expect(resolveConfig(repo, "app", "f.yml", root).checkQueue).toMatchObject({ heavyMaxParallel: 2, heavyThreads: 3, heavyMemoryMb: 2048 });
    expect(resolveConfig(repo, "app", "f.yml", root).checkQueue.maxParallel).toBe(3);
  });

  test("a repo file's timeout-rules, heavy-timeout-seconds, headroom and max keys are ignored", () => {
    const root = rootLayersFrom({ defaults: {} }, "config.yml");
    const repo = { "check-queue": { "heavy-timeout-seconds": 3000, "timeout-headroom": 50, "max-timeout-seconds": 9000, "timeout-rules": [{ match: "x", seconds: 3600 }] } };
    expect(resolveConfig(repo, "app", "f.yml", root).checkQueue).toMatchObject({ heavyTimeoutSeconds: 360, timeoutHeadroom: 2, maxTimeoutSeconds: 480, timeoutRules: [] });
  });

  test("timeout-rules, heavy and headroom keys are root-only and validated", () => {
    const q = validateConfig({ "check-queue": { "heavy-timeout-seconds": 600, "timeout-headroom": 3, "max-timeout-seconds": 900, "timeout-rules": [{ match: "nx run portal:build", seconds: 420 }] } }, "f.yml", { root: true }).checkQueue;

    expect(q).toMatchObject({ heavyTimeoutSeconds: 600, timeoutHeadroom: 3, maxTimeoutSeconds: 900, timeoutRules: [{ match: "nx run portal:build", seconds: 420 }] });
    expect(() => validateConfig({ "check-queue": { "timeout-rules": [{ match: "x" }] } }, "f.yml", { root: true })).toThrow(/timeout-rules\[0\]/);
  });

  test("defaults apply and each key overrides its own value", () => {
    expect(parseConfig("", "f.yml").checkQueue).toEqual({ maxLoadPercent: 300, maxCpuPercent: 75, timeoutSeconds: 120, heavyTimeoutSeconds: 360, timeoutRules: [], timeoutHeadroom: 2, maxTimeoutSeconds: 480, stallSeconds: 60, waitSeconds: 900, skipQueueSeconds: 10, reuseRefChecks: true, binDirs: ["node_modules/.bin"], threads: 2, heavyMaxParallel: 1, heavyThreads: 1, heavyMemoryMb: 4096, priorityRules: [], classes: DEFAULT_CLASSES });
    expect(validateConfig({ "check-queue": { "timeout-seconds": 360, "max-load-percent": 50 } }, "f.yml", { root: true }).checkQueue).toEqual({
      maxLoadPercent: 50,
      maxCpuPercent: 75,
      timeoutSeconds: 360,
      heavyTimeoutSeconds: 360,
      timeoutRules: [],
      timeoutHeadroom: 2,
      maxTimeoutSeconds: 480,
      stallSeconds: 60,
      waitSeconds: 900,
      skipQueueSeconds: 10,
      reuseRefChecks: true,
      binDirs: ["node_modules/.bin"],
      threads: 2,
      heavyMaxParallel: 1,
      heavyThreads: 1,
      heavyMemoryMb: 4096,
      priorityRules: [],
      classes: DEFAULT_CLASSES,
    });
  });
});

describe("check-queue defaults and root-only keys", () => {
  test("reuse-ref-checks defaults on, turns off, and must be a boolean", () => {
    expect(parseConfig("check-queue:\n  reuse-ref-checks: false\n", "f.yml").checkQueue.reuseRefChecks).toBe(false);
    expect(problems("check-queue:\n  reuse-ref-checks: 1\n")).toEqual(["check-queue.reuse-ref-checks: expected true or false (got 1)"]);
  });

  test("threads is read from the root config only, and 0 is allowed", () => {
    expect(validateConfig({ "check-queue": { threads: 4 } }, "f.yml", { root: true }).checkQueue.threads).toBe(4);
    expect(validateConfig({ "check-queue": { threads: 4 } }, "f.yml").checkQueue.threads).toBe(2);
    expect(validateConfig({ "check-queue": { threads: 0 } }, "f.yml", { root: true }).checkQueue.threads).toBe(0);
  });

  test("the heavy caps are read from the root config only, and 0 turns each off", () => {
    const heavy = { "check-queue": { "heavy-max-parallel": 2, "heavy-threads": 3, "heavy-memory-mb": 2048 } };
    expect(validateConfig(heavy, "f.yml", { root: true }).checkQueue).toMatchObject({ heavyMaxParallel: 2, heavyThreads: 3, heavyMemoryMb: 2048 });
    expect(validateConfig(heavy, "f.yml").checkQueue).toMatchObject({ heavyMaxParallel: 1, heavyThreads: 1, heavyMemoryMb: 4096 });
    expect(validateConfig({ "check-queue": { "heavy-max-parallel": 0, "heavy-memory-mb": 0 } }, "f.yml", { root: true }).checkQueue).toMatchObject({ heavyMaxParallel: 0, heavyMemoryMb: 0 });
  });

  test("priority and priority-rules parse, and bad ones name their key", () => {
    const yml = "check-queue:\n  priority: low\n  priority-rules:\n    - { priority: high, item: '^TIP-' }\n    - { priority: low, branch: '^chore/' }\n";
    const queue = parseConfig(yml, "f.yml").checkQueue;
    expect(queue.priority).toBe("low");
    expect(queue.priorityRules).toEqual([
      { priority: "high", item: "^TIP-" },
      { priority: "low", branch: "^chore/" },
    ]);
    expect(checkClassNames(queue, DEFAULT_CLASSES)).toEqual([]);
    expect(checkClassNames({ priority: "urgent", priorityRules: [{ priority: "soon", branch: "x" }] }, DEFAULT_CLASSES)).toEqual([
      'check-queue.priority: unknown class "urgent" (priority-classes in the root config.yml lists high, normal, low)',
      'check-queue.priority-rules[0].priority: unknown class "soon" (priority-classes in the root config.yml lists high, normal, low)',
    ]);
    expect(problems("check-queue:\n  priority-rules: tip\n")).toEqual(["check-queue.priority-rules: expected a list of { priority, branch?, item?, type?, label? }"]);
    expect(problems("check-queue:\n  priority-rules:\n    - { priority: high }\n")).toEqual([
      "check-queue.priority-rules[0]: needs branch, item, type or label: a rule with none matches every claim (use check-queue.priority for that)",
    ]);
    expect(problems("check-queue:\n  priority-rules:\n    - { priority: high, branch: '(' }\n")[0]).toStartWith("check-queue.priority-rules[0].branch: not a valid regex");
    expect(problems("check-queue:\n  priority-rules:\n    - { priority: high, branch: x, colour: y }\n")[0]).toStartWith("check-queue.priority-rules[0].colour: unknown key");
    expect(parseConfig("check-queue:\n  priority-rules:\n    - { priority: high, type: '^Story$' }\n    - { priority: low, label: tech-debt }\n", "f.yml").checkQueue.priorityRules).toEqual([
      { priority: "high", type: "^Story$" },
      { priority: "low", label: "tech-debt" },
    ]);
    expect(problems("check-queue:\n  priority-rules:\n    - { priority: high, type: '(' }\n")[0]).toStartWith("check-queue.priority-rules[0].type: not a valid regex");
    expect(problems("check-queue:\n  priority-rules:\n    - { priority: high, type: null, label: null }\n")).toContain(
      "check-queue.priority-rules[0]: needs branch, item, type or label: a rule with none matches every claim (use check-queue.priority for that)",
    );
  });

  test("bad values name their key", () => {
    expect(problems("check-queue: 5\n")).toEqual([
      "check-queue: expected a mapping with max-load-percent, max-cpu-percent, max-parallel, timeout-seconds, heavy-timeout-seconds, timeout-rules, timeout-headroom, max-timeout-seconds, stall-seconds, wait-seconds, skip-queue-seconds, reuse-ref-checks, bin-dirs, threads, heavy-max-parallel, heavy-threads, heavy-memory-mb, priority, priority-rules",
    ]);
    expect(problems("check-queue:\n  max-load-percent: 1.5\n")).toEqual(["check-queue.max-load-percent: expected a whole number from 1 up (got 1.5)"]);
    expect(parseConfig("check-queue:\n  max-load-percent: 400\n", "f.yml").checkQueue.maxLoadPercent).toBe(400);
    expect(parseConfig("check-queue:\n  max-parallel: 3\n", "f.yml").checkQueue.maxParallel).toBe(3);
    expect(problems("check-queue:\n  max-parallel: 0\n")).toEqual(["check-queue.max-parallel: expected a whole number from 1 up (got 0)"]);
    expect(parseConfig("check-queue:\n  skip-queue-seconds: 0\n", "f.yml").checkQueue.skipQueueSeconds).toBe(0);
    expect(parseConfig("check-queue:\n  max-cpu-percent: 90\n", "f.yml").checkQueue.maxCpuPercent).toBe(90);
    expect(parseConfig("check-queue:\n  bin-dirs: []\n", "f.yml").checkQueue.binDirs).toEqual([]);
    expect(parseConfig("check-queue:\n  bin-dirs: [bin, tools/bin]\n", "f.yml").checkQueue.binDirs).toEqual(["bin", "tools/bin"]);
    expect(problems("check-queue:\n  skip-queue-seconds: -1\n")).toEqual(["check-queue.skip-queue-seconds: expected a whole number from 0 up (got -1)"]);
    expect(problems("check-queue:\n  stall-seconds: 0\n")).toEqual(["check-queue.stall-seconds: expected a whole number from 1 up (got 0)"]);
    expect(problems("check-queue:\n  wait-seconds: '10'\n")).toEqual(['check-queue.wait-seconds: expected a whole number from 1 up (got "10")']);
    expect(problems("check-queue:\n  timeout-secs: 10\n")).toEqual(["check-queue.timeout-secs: unknown key, did you mean 'timeout-seconds'?"]);
  });
});
