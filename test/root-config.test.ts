import { DEFAULT_TIMEOUT_SECONDS } from "../src/bounded";
import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { DEFAULT_REQUIRE_CHECK, DEFAULT_REQUIRE_CHECK_SCRIPTS, defaultAgentGate, defaultCheckWake, defaultNativeTools } from "../src/project-config";
import { mkdirSync, mkdtempSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { defaultLogConfig, MB } from "../src/log";
import { join } from "node:path";
import { classInfo, DEFAULT_CLASSES, defaultClassName } from "../src/check-priority";
import { configCheck, configGet } from "../src/commands";
import { repoOf } from "../src/paths";
import {
  checkClassNames,
  defaultGhBulkConfig, defaultMachineConfig, defaultReclaimConfig, defaultRequestConfig, defaultRustConfig,
  defaultReviewEnvConfig,
  defaultWatchConfig,
  getConfigValue,
  loadRepoConfig,
  loadRootLayers,
  overlay,
  parseConfig,
  parseYaml,
  resolveConfig,
  rootConfigPath,
  rootLayersFrom,
  rootMcpServers,
} from "../src/project-config";

let tmp: string;
let saved: string | undefined;

beforeEach(() => {
  saved = process.env.OVERBRIDGE_ROOT;
  tmp = realpathSync(mkdtempSync(join(tmpdir(), "overbridge-root-config-")));
  process.env.OVERBRIDGE_ROOT = tmp;
});

afterEach(() => {
  saved === undefined ? delete process.env.OVERBRIDGE_ROOT : (process.env.OVERBRIDGE_ROOT = saved);
  rmSync(tmp, { recursive: true, force: true });
});

const writeRoot = (yaml: string) => writeFileSync(rootConfigPath(), yaml);

/** A worktree `<root>/<ws>/<repo>`, with `yaml` as its overbridge.yml when given. */
function worktree(ws: string, repo: string, yaml?: string): string {
  const dir = join(tmp, ws, repo);
  mkdirSync(dir, { recursive: true });

  if (yaml !== undefined) writeFileSync(join(dir, "overbridge.yml"), yaml);

  return dir;
}

const thrown = (fn: () => void): string => {
  try {
    fn();
  } catch (e) {
    return e instanceof Error ? e.message : String(e);
  }

  throw new Error("expected a throw");
};

describe("overlay", () => {
  test("mappings merge, lists and scalars replace, null removes", () => {
    const base = { a: { x: 1, y: 2 }, list: [1, 2], keep: "k", drop: "d" };
    const over = { a: { y: 3, z: 4 }, list: [9], drop: null };
    expect(overlay(base, over)).toEqual({ a: { x: 1, y: 3, z: 4 }, list: [9], keep: "k" });
  });

  test("a missing or empty layer leaves the base alone", () => {
    expect(overlay({ a: 1 }, undefined)).toEqual({ a: 1 });
    expect(overlay({ a: 1 }, null)).toEqual({ a: 1 });
    expect(overlay(undefined, { a: 1 })).toEqual({ a: 1 });
  });
});

describe("root x- keys", () => {
  const layersOf = (yaml: string) => rootLayersFrom(parseYaml(yaml, "config.yml"), "config.yml");

  test("are kept as written at the top of the root config, and left out when there are none", () => {
    expect(layersOf("x-acme:\n  squad: core\nx-list: [1, 2]\n").extensions).toEqual({ "x-acme": { squad: "core" }, "x-list": [1, 2] });
    expect(layersOf("version: 1\n")).not.toHaveProperty("extensions");
  });

  test("a bare x- prefix is still an unknown key", () => {
    expect(() => layersOf("x-: 1\n")).toThrow("x-: unknown key");
  });

  test("sit under defaults, owners, the repo file and repos when resolved", () => {
    const layers = layersOf("x-acme: { squad: core, team: a }\ndefaults:\n  x-acme: { team: b }\nowners:\n  acme:\n    x-acme: { tier: o, lead: o }\nrepos:\n  app:\n    x-acme: { lead: c }\n");

    expect(getConfigValue(resolveConfig(undefined, "app", "overbridge.yml", layers, "acme"), "x-acme")).toEqual({ squad: "core", team: "b", lead: "c", tier: "o" });
    expect(getConfigValue(resolveConfig(parseYaml("x-acme: { squad: web }\n", "f.yml"), "app", "overbridge.yml", layers, "acme"), "x-acme.squad")).toBe("web");
  });
});

describe("loadRootLayers", () => {
  test("a missing or empty file has no layers", () => {
    expect(loadRootLayers()).toEqual({ file: rootConfigPath(), owners: {}, repos: {}, skillExtensions: [], personaDirs: [], guard: { readPaths: [], readRootConfig: true, deny: [], requireCheck: DEFAULT_REQUIRE_CHECK, requireCheckScripts: DEFAULT_REQUIRE_CHECK_SCRIPTS }, githubOrgs: [], checkClasses: DEFAULT_CLASSES, agent: "claude", agentRules: [], cpuPriority: true, reap: true, agentGate: defaultAgentGate(), checkWake: defaultCheckWake(), agentLaunch: {}, bundledMods: true, prices: {}, perf: { idleDays: 7, liveExport: true, usageIntervalSeconds: 60 }, logs: defaultLogConfig(), timeouts: DEFAULT_TIMEOUT_SECONDS, watch: defaultWatchConfig(), reviewEnv: defaultReviewEnvConfig(), reclaim: defaultReclaimConfig(), ghBulk: defaultGhBulkConfig(), nativeTools: defaultNativeTools(), request: defaultRequestConfig(), rust: defaultRustConfig() });
    writeRoot("");
    expect(loadRootLayers()).toEqual({ file: rootConfigPath(), owners: {}, repos: {}, skillExtensions: [], personaDirs: [], guard: { readPaths: [], readRootConfig: true, deny: [], requireCheck: DEFAULT_REQUIRE_CHECK, requireCheckScripts: DEFAULT_REQUIRE_CHECK_SCRIPTS }, githubOrgs: [], checkClasses: DEFAULT_CLASSES, agent: "claude", agentRules: [], cpuPriority: true, reap: true, agentGate: defaultAgentGate(), checkWake: defaultCheckWake(), agentLaunch: {}, bundledMods: true, prices: {}, perf: { idleDays: 7, liveExport: true, usageIntervalSeconds: 60 }, logs: defaultLogConfig(), timeouts: DEFAULT_TIMEOUT_SECONDS, watch: defaultWatchConfig(), reviewEnv: defaultReviewEnvConfig(), reclaim: defaultReclaimConfig(), ghBulk: defaultGhBulkConfig(), nativeTools: defaultNativeTools(), request: defaultRequestConfig(), rust: defaultRustConfig() });
  });

  test("reads defaults and per-repo layers", () => {
    writeRoot("version: 1\ndefaults:\n  ide: zed\nrepos:\n  app:\n    commands:\n      test: bun test\n  empty: ~\n");
    expect(loadRootLayers()).toEqual({
      file: rootConfigPath(),
      defaults: { ide: "zed" },
      owners: {},
      repos: { app: { commands: { test: "bun test" } } },
      skillExtensions: [],
      personaDirs: [],
      guard: { readPaths: [], readRootConfig: true, deny: [], requireCheck: DEFAULT_REQUIRE_CHECK, requireCheckScripts: DEFAULT_REQUIRE_CHECK_SCRIPTS },
      githubOrgs: [],
      checkClasses: DEFAULT_CLASSES,
      agent: "claude",
      agentRules: [],
      cpuPriority: true,
      reap: true,
      agentGate: defaultAgentGate(),
      checkWake: defaultCheckWake(),
      agentLaunch: {},
      bundledMods: true,
      prices: {},
      perf: { idleDays: 7, liveExport: true, usageIntervalSeconds: 60 },
      timeouts: DEFAULT_TIMEOUT_SECONDS,
      logs: defaultLogConfig(),
      watch: defaultWatchConfig(),
      reviewEnv: defaultReviewEnvConfig(),
      reclaim: defaultReclaimConfig(),
      ghBulk: defaultGhBulkConfig(),
      nativeTools: defaultNativeTools(),
      request: defaultRequestConfig(),
      rust: defaultRustConfig(),
    });
  });

  test("working-hours reads days, times and breaks, and rejects bad values", () => {
    writeRoot('working-hours:\n  days: [mon, tue, wed, thu, fri]\n  start: "09:00"\n  end: "17:00"\n  breaks:\n    - { start: "12:00", end: "13:00" }\n');
    expect(loadRootLayers().workingHours).toEqual({ days: ["mon", "tue", "wed", "thu", "fri"], startMin: 540, endMin: 1020, breaks: [{ startMin: 720, endMin: 780 }] });
    writeRoot("");
    expect(loadRootLayers().workingHours).toBeUndefined();
    writeRoot('working-hours:\n  days: [mon, funday]\n  start: "17:00"\n  end: "09:00"\n  breaks:\n    - { start: "08:00", end: "08:30" }\n');
    const message = thrown(() => loadRootLayers());
    expect(message).toContain('working-hours.days: expected days from sun, mon, tue, wed, thu, fri, sat (got "funday")');
    expect(message).toContain("working-hours.end: expected a time after start");
    writeRoot("working-hours:\n  days: [mon]\n  start: 9am\n  end: \"17:00\"\n");
    expect(thrown(() => loadRootLayers())).toContain('working-hours.start: expected a quoted local time');
  });

  test.each([
    ['working-hours:\n  days: [mon]\n  start: "09:00"\n  end: "17:00"\n  breaks:\n    - { start: "08:00", end: "08:30" }\n', "working-hours.breaks[0]: expected a break inside start and end"],
    ['working-hours:\n  days: [mon]\n  start: "09:00"\n  end: "17:00"\n  breaks:\n    - { start: "13:00", end: "12:00" }\n', "working-hours.breaks[0].end: expected a time after start"],
    ['working-hours:\n  days: [mon]\n  start: "09:00"\n  end: "17:00"\n  breaks: "12:00"\n', "working-hours.breaks: expected a list of { start, end }"],
    ['working-hours:\n  days: []\n  start: "09:00"\n  end: "17:00"\n', "working-hours.days: required, a non-empty list"],
    ['working-hours:\n  days: [Mon]\n  start: "09:00"\n  end: "17:00"\n', 'working-hours.days: expected days from sun, mon, tue, wed, thu, fri, sat (got "Mon")'],
    ['working-hours:\n  days: [mon]\n  start: "09:00"\n  end: "17:00"\n  lunch: 1\n', "working-hours.lunch: unknown key"],
  ])("working-hours rejects %#", (yaml, message) => {
    writeRoot(yaml);
    expect(thrown(() => loadRootLayers())).toContain(message);
  });

  test("agent sets the default agent, and an unknown one is rejected", () => {
    writeRoot("agent: agy\n");
    expect(loadRootLayers().agent).toBe("agy");
    writeRoot("agent: codex\n");
    expect(() => loadRootLayers()).toThrow('agent: expected one of claude, agy (got "codex")');
  });

  test("priority-classes replaces the built-in classes, and resolveConfig checks names against it", () => {
    writeRoot("priority-classes:\n  - { name: feature, icon: '🚀' }\n  - { name: debt, icon: '󰃢' }\ndefaults:\n  check-queue:\n    priority-rules:\n      - { priority: debt, branch: '^chore/' }\n");
    expect(loadRootLayers().checkClasses).toEqual([
      { name: "feature", icon: "🚀" },
      { name: "debt", icon: "󰃢" },
    ]);
    expect(resolveConfig(undefined, "app", "overbridge.yml").checkQueue.classes.map((c) => c.name)).toEqual(["feature", "debt"]);
    const foreign = resolveConfig({ "check-queue": { priority: "high" } }, "app", "overbridge.yml").checkQueue;
    expect(checkClassNames(foreign, foreign.classes)).toEqual(['check-queue.priority: unknown class "high" (priority-classes in the root config.yml lists feature, debt)']);
    expect(classInfo(foreign.classes, foreign.priority ?? "").name).toBe("feature");
  });

  test("a class marked default is the one an unruled claim gets", () => {
    writeRoot("priority-classes:\n  - { name: hot, icon: a }\n  - { name: usual, icon: b, default: true }\n  - { name: cold, icon: c }\n");
    const classes = resolveConfig(undefined, "app", "overbridge.yml").checkQueue.classes;
    expect(classes[1]?.default).toBe(true);
    expect(defaultClassName(classes)).toBe("usual");
    writeRoot("priority-classes: foo\n");
    expect(thrown(() => loadRootLayers())).toContain("priority-classes: expected a non-empty list");
    writeRoot("priority-classes:\n  - { name: a, icon: x, default: 'yes' }\n");
    expect(thrown(() => loadRootLayers())).toContain("priority-classes[0].default: expected true or false");
  });

  test("agent-launch reads env and args per agent, values as strings", () => {
    writeRoot("agent-launch:\n  claude:\n    env: { CLAUDE_CODE_EXPERIMENTAL_CODE_MODE: 0, NAME: x }\n    args: [--chrome]\n");
    expect(loadRootLayers().agentLaunch).toEqual({ claude: { env: { CLAUDE_CODE_EXPERIMENTAL_CODE_MODE: "0", NAME: "x" }, args: ["--chrome"] } });
    writeRoot("agent-launch:\n  codex: {}\n");
    expect(thrown(() => loadRootLayers())).toContain("agent-launch.codex: unknown key");
    writeRoot("agent-launch:\n  claude:\n    env: { 1BAD: x }\n");
    expect(thrown(() => loadRootLayers())).toContain("agent-launch.claude.env.1BAD: expected a name");
    writeRoot("agent-launch:\n  claude:\n    env: { OVERBRIDGE_ROOT: /x }\n");
    expect(thrown(() => loadRootLayers())).toContain("agent-launch.claude.env.OVERBRIDGE_ROOT: OVERBRIDGE_* variables are set by overbridge");
    writeRoot("agent-launch:\n  claude:\n    args: --chrome\n");
    expect(thrown(() => loadRootLayers())).toContain("agent-launch.claude.args: expected a list of strings");
  });

  test("gh-bulk defaults, overrides, false and bad values", () => {
    expect(loadRootLayers().ghBulk).toEqual(defaultGhBulkConfig());
    expect(defaultGhBulkConfig()).toMatchObject({ enabled: true, nudge: true, metaTtlSeconds: 600, stateTtlSeconds: 20, immutableTtlSeconds: 0, windowSeconds: 120 });
    writeRoot("gh-bulk:\n  meta-ttl-seconds: 30\n  immutable-ttl-seconds: 86400\n  nudge: false\n  window-seconds: 60\n");
    expect(loadRootLayers().ghBulk).toEqual({ ...defaultGhBulkConfig(), metaTtlSeconds: 30, immutableTtlSeconds: 86400, nudge: false, windowSeconds: 60 });
    writeRoot("gh-bulk: false\n");
    expect(loadRootLayers().ghBulk).toMatchObject({ enabled: false, nudge: false });
    writeRoot("gh-bulk:\n  meta-ttl-seconds: 0\n");
    expect(thrown(() => loadRootLayers())).toContain("gh-bulk.meta-ttl-seconds");
    writeRoot("gh-bulk:\n  ttl: 1\n");
    expect(thrown(() => loadRootLayers())).toContain("gh-bulk.ttl: unknown key");
    writeRoot("gh-bulk:\n  nudge: maybe\n");
    expect(thrown(() => loadRootLayers())).toContain("gh-bulk.nudge");
  });


  test("request defaults, overrides, and an allow entry that can never be requested", () => {
    expect(loadRootLayers().request).toEqual(defaultRequestConfig());
    writeRoot("request:\n  allow:\n    - [nh, os, test, .]\n  env: [SSH_AUTH_SOCK]\n  max-pending: 5\n  expiry-seconds: 300\n  timeout-seconds: 60\n  max-per-hour: 10\n  output-bytes: 1000\n  grant-hours: 1\n");
    expect(loadRootLayers().request).toEqual({ enabled: true, allow: [["nh", "os", "test", "."]], env: ["SSH_AUTH_SOCK"], maxPending: 5, expirySeconds: 300, timeoutSeconds: 60, maxPerHour: 10, outputBytes: 1000, grantHours: 1, prompts: false, promptTimeoutSeconds: 300 });
    writeRoot("request:\n  prompts: true\n  prompt-timeout-seconds: 45\n");
    expect(loadRootLayers().request).toMatchObject({ prompts: true, promptTimeoutSeconds: 45 });
    writeRoot("request:\n  prompts: yes please\n");
    expect(thrown(() => loadRootLayers())).toContain("request.prompts");
    writeRoot("request:\n  prompt-timeout-seconds: 0\n");
    expect(thrown(() => loadRootLayers())).toContain("request.prompt-timeout-seconds");
    writeRoot("request:\n  enabled: false\n");
    expect(loadRootLayers().request.enabled).toBe(false);
    writeRoot("request:\n  enabled: maybe\n");
    expect(thrown(() => loadRootLayers())).toContain("request.enabled");
    writeRoot("request:\n  allow:\n    - [bash, -c, id]\n");
    expect(thrown(() => loadRootLayers())).toContain("request.allow[0]: can never be requested");
    writeRoot("request:\n  allow:\n    - [sudo, nh]\n");
    expect(thrown(() => loadRootLayers())).toContain("request.allow[0]: can never be requested");
    writeRoot("request:\n  allow: [git status]\n");
    expect(thrown(() => loadRootLayers())).toContain("request.allow[0]: expected a list of strings");
    writeRoot("request:\n  max-pending: 50\n");
    expect(thrown(() => loadRootLayers())).toContain("request.max-pending");
    writeRoot("request:\n  expiry-seconds: 99999\n");
    expect(thrown(() => loadRootLayers())).toContain("request.expiry-seconds");
    writeRoot("request:\n  bogus: 1\n");
    expect(thrown(() => loadRootLayers())).toContain("request.bogus: unknown key");
  });

  test("reclaim defaults, overrides and bad values", () => {
    expect(loadRootLayers().reclaim).toEqual({ enabled: true, cpuPercent: 80, memoryPercent: 80, samples: 3, graceSeconds: 5, machine: defaultMachineConfig() });
    writeRoot("reclaim:\n  cpu-percent: 60\n  memory-percent: 90\n  samples: 5\n  grace-seconds: 2\n");
    expect(loadRootLayers().reclaim).toEqual({ enabled: true, cpuPercent: 60, memoryPercent: 90, samples: 5, graceSeconds: 2, machine: defaultMachineConfig() });
    writeRoot("reclaim:\n  machine:\n    dry-run: true\n    cpu-limit: 85\n    psi-memory: 0\n    protect: [web, nx]\n");
    expect(loadRootLayers().reclaim.machine).toEqual({ ...defaultMachineConfig(), dryRun: true, cpuLimit: 85, psiMemory: 0, protect: ["web", "nx"] });
    writeRoot("reclaim:\n  machine: false\n");
    expect(loadRootLayers().reclaim.machine.enabled).toBe(false);
    writeRoot("reclaim:\n  machine:\n    cpu-limit: 150\n");
    expect(thrown(() => loadRootLayers())).toContain("reclaim.machine.cpu-limit");
    writeRoot("reclaim:\n  machine:\n    bogus: 1\n");
    expect(thrown(() => loadRootLayers())).toContain("reclaim.machine.bogus: unknown key");
    writeRoot("reclaim:\n  machine:\n    dry-run: yes please\n");
    expect(thrown(() => loadRootLayers())).toContain("reclaim.machine.dry-run");
    writeRoot("reclaim: false\n");
    expect(loadRootLayers().reclaim.enabled).toBe(false);
    writeRoot("reclaim:\n  cpu-percent: 150\n");
    expect(thrown(() => loadRootLayers())).toContain("reclaim.cpu-percent");
    writeRoot("reclaim:\n  cpus: 1\n");
    expect(thrown(() => loadRootLayers())).toContain("reclaim.cpus: unknown key");
  });

  test("reap is on unless set to false", () => {
    writeRoot("version: 1\n");
    expect(loadRootLayers().reap).toBe(true);
    writeRoot("reap: false\n");
    expect(loadRootLayers().reap).toBe(false);
    writeRoot("reap: maybe\n");
    expect(thrown(() => loadRootLayers())).toContain("reap: expected true or false");
  });

  test("cpu-priority is on unless set to false", () => {
    writeRoot("version: 1\n");
    expect(loadRootLayers().cpuPriority).toBe(true);
    writeRoot("cpu-priority: false\n");
    expect(loadRootLayers().cpuPriority).toBe(false);
    writeRoot("cpu-priority: sometimes\n");
    expect(thrown(() => loadRootLayers())).toContain("cpu-priority: expected true or false");
  });

  test("native-tools defaults to a ban, takes false, a mode and an allow list", () => {
    expect(loadRootLayers().nativeTools).toEqual({ mode: "ban", allow: [] });
    writeRoot("native-tools: false\n");
    expect(loadRootLayers().nativeTools.mode).toBe("off");
    writeRoot("native-tools:\n  mode: nudge\n  allow: [status, item view]\n");
    expect(loadRootLayers().nativeTools).toEqual({ mode: "nudge", allow: ["status", "item view"] });
    writeRoot("native-tools:\n  mode: loud\n");
    expect(thrown(() => loadRootLayers())).toContain("native-tools.mode");
    writeRoot("native-tools:\n  banned: true\n");
    expect(thrown(() => loadRootLayers())).toContain("native-tools");
  });

  test("rust defaults every surface to on, takes modes per surface and rejects the rest", () => {
    const defaults = defaultRustConfig();

    expect(defaults).toEqual({ hook: "on", mcp: "on", cli: "on", server: "on" });

    expect(loadRootLayers().rust).toEqual(defaults);
    writeRoot("rust:\n  hook: shadow\n  cli: on\n");
    expect(loadRootLayers().rust).toEqual({ ...defaults, hook: "shadow", cli: "on" });
    writeRoot("rust:\n  cli: off\n");
    expect(loadRootLayers().rust).toEqual({ ...defaults, cli: "off" });
    writeRoot("rust:\n  hook: sometimes\n");
    expect(thrown(() => loadRootLayers())).toContain("rust.hook");
    writeRoot("rust:\n  gui: on\n");
    expect(thrown(() => loadRootLayers())).toContain("rust.gui: unknown key");
    writeRoot("rust: on\n");
    expect(thrown(() => loadRootLayers())).toContain("rust: expected a mapping");
  });

  test("agent-gate takes false or its limits, and guard.require-check replaces the default list", () => {
    writeRoot("agent-gate: false\n");
    expect(loadRootLayers().agentGate.enabled).toBe(false);
    writeRoot("agent-gate:\n  max-running: 3\n");
    expect(loadRootLayers().agentGate).toEqual({ ...defaultAgentGate(), maxRunning: 3 });
    writeRoot("agent-gate:\n  slots: 3\n");
    expect(thrown(() => loadRootLayers())).toContain("agent-gate");
    writeRoot("guard:\n  require-check-scripts: []\n");
    expect(loadRootLayers().guard.requireCheckScripts).toEqual([]);
    writeRoot("guard:\n  require-check: []\n");
    expect(loadRootLayers().guard.requireCheck).toEqual([]);
  });

  test("a class may set its nice (1 to 19) and Darwin background", () => {
    writeRoot("priority-classes:\n  - { name: hot, icon: a, nice: 2 }\n  - { name: cold, icon: b, background: true }\n");
    expect(loadRootLayers().checkClasses).toEqual([
      { name: "hot", icon: "a", nice: 2 },
      { name: "cold", icon: "b", background: true },
    ]);
    writeRoot("priority-classes:\n  - { name: hot, icon: a, nice: 19 }\n");
    expect(loadRootLayers().checkClasses[0]?.nice).toBe(19);

    for (const bad of ["0", "20", "1.5"]) {
      writeRoot(`priority-classes:\n  - { name: hot, icon: a, nice: ${bad} }\n`);
      expect(thrown(() => loadRootLayers())).toContain("priority-classes[0].nice: expected a whole number from 1 to 19");
    }

    writeRoot("priority-classes:\n  - { name: hot, icon: a, background: 1 }\n");
    expect(thrown(() => loadRootLayers())).toContain("priority-classes[0].background: expected true or false");
  });

  test("priority-classes must be a non-empty list of distinct names with one default at most", () => {
    writeRoot("priority-classes: []\n");
    expect(thrown(() => loadRootLayers())).toContain("priority-classes: expected a non-empty list");
    writeRoot("priority-classes:\n  - { name: a, icon: x, default: true }\n  - { name: a, icon: y, default: true }\n  - { name: b }\n");
    const message = thrown(() => loadRootLayers());
    expect(message).toContain('priority-classes: "a" is listed twice');
    expect(message).toContain("priority-classes: only one class can be the default");
    expect(message).toContain("priority-classes[2].icon: required");
  });

  test("reports bad top-level keys and shapes together", () => {
    writeRoot("version: 2\ndefault:\n  ide: zed\nrepos:\n  app: 3\n");
    const message = thrown(() => loadRootLayers());
    expect(message).toContain("version: unsupported version 2");
    expect(message).toContain("default: unknown key, did you mean 'defaults'?");
    expect(message).toContain("repos.app: expected a mapping in overbridge.yml's format");
  });

  test("a non-mapping file, defaults or repos is rejected", () => {
    writeRoot("- a\n");
    expect(thrown(() => loadRootLayers())).toContain("expected a mapping at the top level");
    writeRoot("defaults: 3\nrepos: [a]\n");
    const message = thrown(() => loadRootLayers());
    expect(message).toContain("defaults: expected a mapping");
    expect(message).toContain("repos: expected a mapping of repo name to settings");
  });

  test("checks each layer on its own, naming where a problem is, but allows partial layers", () => {
    writeRoot("defaults:\n  project-management:\n    url: https://example.atlassian.net\n");
    expect(loadRootLayers().defaults).toBeDefined();
    writeRoot("defaults:\n  comands: {}\n");
    expect(thrown(() => loadRootLayers())).toContain("config.yml (defaults):\n  comands: unknown key, did you mean 'commands'?");
    writeRoot("repos:\n  app:\n    ide: emacs\n");
    expect(thrown(() => loadRootLayers())).toContain("config.yml (repos.app):\n  ide: expected one of");
  });
});

describe("owners layer", () => {
  const registry = (lines: string[]) => writeFileSync(join(tmp, "repos.toml"), lines.join("\n"));

  beforeEach(() => {
    registry([
      "[repos.app]",
      'url = "git@github.com:Megaport/app.git"',
      "[repos.mine]",
      'url = "https://github.com/someone/mine"',
      "[repos.lab]",
      'url = "git@gitlab.com:megaport/lab.git"',
    ]);
  });

  test("applies only to repos whose GitHub owner matches, ignoring case", () => {
    writeRoot("owners:\n  megaport:\n    ide: zed\n");
    expect(loadRepoConfig(worktree("ws1", "app")).ide?.name).toBe("zed");
    expect(loadRepoConfig(worktree("ws1", "mine")).ide).toBeUndefined();
    expect(loadRepoConfig(worktree("ws1", "lab")).ide).toBeUndefined();
    expect(loadRepoConfig(worktree("ws1", "unregistered")).ide).toBeUndefined();
  });

  test("defaults < owners.<owner> < repo file < repos.<name>", () => {
    writeRoot(
      [
        "defaults:",
        "  ide: zed",
        "  commands: { test: default-test, lint: default-lint, format: default-format }",
        "owners:",
        "  MegaPort:",
        "    ide: webstorm",
        "    commands: { test: owner-test, lint: owner-lint, format: owner-format }",
        "repos:",
        "  app:",
        "    commands: { lint: root-lint }",
      ].join("\n"),
    );
    const config = loadRepoConfig(worktree("ws1", "app", "commands:\n  test: repo-test\n  lint: repo-lint\n"));
    expect(config.ide?.name).toBe("webstorm");
    expect(config.commands).toEqual({ test: "repo-test", lint: "root-lint", format: "owner-format" });
  });

  test("adds buttons for the owner's repos, and mcp-servers through rootMcpServers", () => {
    writeRoot("owners:\n  megaport:\n    buttons:\n      - { id: release-note, label: Release Note, run: 'mega release-note \"$OVERBRIDGE_ITEM\"' }\n    mcp-servers: [jira]\n");
    expect(loadRepoConfig(worktree("ws1", "app")).buttons.map((b) => b.id)).toEqual(["release-note"]);
    expect(loadRepoConfig(worktree("ws1", "mine")).buttons).toEqual([]);
    expect(rootMcpServers("app")).toEqual(["jira"]);
    expect(rootMcpServers("mine")).toEqual([]);
  });

  test("an explicit owner wins over the registry", () => {
    writeRoot("owners:\n  someone:\n    ide: zed\n");
    expect(resolveConfig(undefined, "app", "f.yml", loadRootLayers(), "Someone").ide?.name).toBe("zed");
  });

  test("names the owner layer in a merged problem", () => {
    writeRoot("owners:\n  megaport:\n    buttons:\n      - { id: a, label: A }\n");
    expect(thrown(() => loadRepoConfig(worktree("ws1", "app")))).toContain("config.yml (owners.megaport)");
  });

  test("checks each owner layer, and the shape of owners", () => {
    writeRoot("owners:\n  megaport:\n    comands: {}\n");
    expect(thrown(() => loadRootLayers())).toContain("config.yml (owners.megaport):\n  comands: unknown key, did you mean 'commands'?");
    writeRoot("owners: [megaport]\n");
    expect(thrown(() => loadRootLayers())).toContain("owners: expected a mapping of GitHub owner to settings");
    writeRoot("owners:\n  megaport: 3\n  empty: ~\n");
    expect(thrown(() => loadRootLayers())).toContain("owners.megaport: expected a mapping in overbridge.yml's format");
  });

  test("a repo's own overbridge.yml can't declare owners", () => {
    expect(thrown(() => parseConfig("owners: {}\n", "f.yml"))).toContain("owners: unknown key");
  });
});

describe("resolveConfig", () => {
  test("defaults < repo file < repos.<name>", () => {
    writeRoot(
      [
        "defaults:",
        "  ide: zed",
        "  commands: { test: default-test, lint: default-lint }",
        "repos:",
        "  app:",
        "    commands: { lint: root-lint }",
        "  other:",
        "    ide: webstorm",
      ].join("\n"),
    );
    const config = loadRepoConfig(worktree("ws1", "app", "ide: vscode\ncommands:\n  test: repo-test\n  lint: repo-lint\n"));
    expect(config.ide?.name).toBe("vscode");
    expect(config.commands).toEqual({ test: "repo-test", lint: "root-lint" });
  });

  test("a repo with no overbridge.yml gets its settings from the root config", () => {
    writeRoot("repos:\n  app:\n    project-management:\n      name: jira\n      project: ENG\n");
    expect(loadRepoConfig(worktree("ws1", "app")).projectManagement).toEqual({ name: "jira", project: "ENG" });
  });

  test("a root layer can complete or remove what the repo file sets", () => {
    writeRoot("repos:\n  app:\n    project-management:\n      url: https://example.atlassian.net\n    ide: ~\n");
    const config = loadRepoConfig(worktree("ws1", "app", "ide: zed\nproject-management:\n  name: jira\n  project: ENG\n"));
    expect(config.projectManagement).toEqual({ name: "jira", project: "ENG", url: "https://example.atlassian.net" });
    expect(config.ide).toBeUndefined();
  });

  test("review.ship-pr set in the root defaults survives a repo file with its own review block", () => {
    writeRoot("defaults:\n  review: { ship-pr: false }\nrepos:\n  other:\n    review: { ship-pr: true }\n");
    expect(loadRepoConfig(worktree("ws1", "app", "review:\n  exclude: [pr-size]\n")).review.shipPr).toBe(false);
    expect(loadRepoConfig(worktree("ws2", "other", "review:\n  exclude: [pr-size]\n")).review.shipPr).toBe(true);
  });

  test("outside a workspace only the defaults apply", () => {
    writeRoot("defaults:\n  ide: zed\nrepos:\n  app:\n    ide: webstorm\n");
    const outside = realpathSync(mkdtempSync(join(tmpdir(), "overbridge-outside-")));

    try {
      expect(loadRepoConfig(join(outside, "app")).ide?.name).toBe("zed");
    } finally {
      rmSync(outside, { recursive: true, force: true });
    }
  });

  test("an incomplete merge names every file that went into it", () => {
    writeRoot("defaults:\n  project-management:\n    name: jira\n");
    const message = thrown(() => resolveConfig({ ide: "zed" }, "app", "overbridge.yml"));
    expect(message).toContain(`${rootConfigPath()} (defaults) + overbridge.yml:`);
    expect(message).toContain("project-management.project: required");
  });

  test("a problem in the repo file names the repo file", () => {
    expect(thrown(() => resolveConfig({ ide: "emacs" }, "app", "app/overbridge.yml"))).toContain("app/overbridge.yml:\n  ide:");
  });
});

describe("extension keys", () => {
  test("x-* keys pass validation and read back as written", () => {
    const config = parseConfig("x-acme:\n  squad: Platform\n  jira-fields:\n    story-points: customfield_1\n");
    expect(config.extensions).toEqual({ "x-acme": { squad: "Platform", "jira-fields": { "story-points": "customfield_1" } } });
    expect(getConfigValue(config, "x-acme.squad")).toBe("Platform");
    expect(getConfigValue(config, "x-acme.jira-fields.story-points")).toBe("customfield_1");
    expect(getConfigValue(config, "x-acme.missing")).toBeUndefined();
    expect(getConfigValue(config, "x-other")).toBeUndefined();
  });

  test("a config with no x-* keys has no extensions", () => {
    expect(parseConfig("ide: zed\n").extensions).toBeUndefined();
  });

  test("x-* keys merge across layers", () => {
    writeRoot("defaults:\n  x-acme: { squad: A, sprint: S }\nrepos:\n  app:\n    x-acme: { squad: B }\n");
    const config = loadRepoConfig(worktree("ws1", "app"));
    expect(getConfigValue(config, "x-acme")).toEqual({ squad: "B", sprint: "S" });
  });

  test("only top-level x-* keys are extensions", () => {
    expect(() => parseConfig("commands:\n  x-deploy: x\n")).toThrow("commands.x-deploy: unknown key");
  });
});

describe("repoOf", () => {
  test("names the repo of a worktree path, and nothing outside one", () => {
    expect(repoOf(join(tmp, "ws1", "app"))).toBe("app");
    expect(repoOf(join(tmp, "ws1", "app", "src", "x.ts"))).toBe("app");
    expect(repoOf(join(tmp, "ws1"))).toBeUndefined();
    expect(repoOf(join(tmp, ".bare", "app.git"))).toBeUndefined();
    expect(repoOf(join(tmp, "ws1", ".claude"))).toBeUndefined();
    expect(repoOf(tmp)).toBeUndefined();
    expect(repoOf("/elsewhere/app")).toBeUndefined();
  });
});

describe("config commands", () => {
  const captured = (fn: () => void) => {
    const out: string[] = [];
    const log = console.log;
    const error = console.error;
    console.log = (...a: unknown[]) => void out.push(a.join(" "));
    console.error = (...a: unknown[]) => void out.push(a.join(" "));

    try {
      fn();
    } finally {
      console.log = log;
      console.error = error;
    }

    return out.join("\n");
  };

  test("config get reads through the root layers", () => {
    writeRoot("repos:\n  app:\n    commands: { test: root-test }\n    x-acme: { squad: B }\n");
    const dir = worktree("ws1", "app");
    expect(captured(() => configGet("commands.test", dir))).toBe("root-test");
    expect(captured(() => configGet("x-acme.squad", dir))).toBe("B");
  });

  test("config get reads an x- key at the top of the root, under the defaults, the repo file and repos layers", () => {
    writeRoot("x-acme: { squad: core, team: a, lead: z }\ndefaults:\n  x-acme: { team: b }\nrepos:\n  app:\n    x-acme: { lead: c }\n");
    const dir = worktree("ws1", "app", "x-acme: { team: own }\n");
    expect(captured(() => configGet("x-acme.squad", dir))).toBe("core");
    expect(captured(() => configGet("x-acme.team", dir))).toBe("own");
    expect(captured(() => configGet("x-acme.lead", dir))).toBe("c");
    expect(captured(() => configGet("x-acme.team", worktree("ws1", "other")))).toBe("b");
  });

  test("config check covers the repo file and the root config, or the root config alone", () => {
    writeRoot("defaults:\n  ide: zed\n");
    const dir = worktree("ws1", "app", "commands: { test: t }\n");
    expect(captured(() => configCheck(dir))).toContain(`${join(dir, "overbridge.yml")} + ${rootConfigPath()}: ok`);
    expect(captured(() => configCheck(rootConfigPath()))).toContain(`${rootConfigPath()}: ok`);
    expect(captured(() => configCheck(worktree("ws1", "bare")))).toContain(`${rootConfigPath()}: ok`);
  });

  test("config check fails when neither file exists", () => {
    expect(() => configCheck(worktree("ws1", "app"))).toThrow("does not exist");
    expect(() => configCheck(rootConfigPath())).toThrow("does not exist");
  });
});

describe("skill-extensions", () => {
  test("is a list of directories", () => {
    writeRoot("skill-extensions: [~/ext, /abs]\n");
    expect(loadRootLayers().skillExtensions).toEqual(["~/ext", "/abs"]);
    writeRoot("skill-extensions: ~/ext\n");
    expect(thrown(() => loadRootLayers())).toContain("skill-extensions: expected a list of strings");
  });
});

describe("persona-dirs", () => {
  test("is a list of directories", () => {
    writeRoot("persona-dirs: [~/.claude/skills, team/personas]\n");
    expect(loadRootLayers().personaDirs).toEqual(["~/.claude/skills", "team/personas"]);
    writeRoot("persona-dirs: ~/.claude/skills\n");
    expect(thrown(() => loadRootLayers())).toContain("persona-dirs: expected a list of strings");
  });
});

describe("buttons in the root config", () => {
  test("are checked for shape, ids and actions", () => {
    writeRoot(
      [
        "defaults:",
        "  buttons:",
        "    - { id: a, label: A, run: x, url: y }",
        "    - { id: a, label: B, run: x }",
        "    - { id: 'bad id', label: C, run: x, side: up }",
        "    - 3",
      ].join("\n"),
    );
    const message = thrown(() => loadRootLayers());
    expect(message).toContain("buttons[0]: set run or url, not both");
    expect(message).toContain("buttons[1].id: duplicate button id 'a'");
    expect(message).toContain("buttons[2].id: 'bad id' must start with a letter or digit");
    expect(message).toContain('buttons[2].side: expected one of left, right (got "up")');
    expect(message).toContain("buttons[3]: expected a mapping");
    writeRoot("repos:\n  app:\n    buttons: x\n");
    expect(thrown(() => loadRootLayers())).toContain("config.yml (repos.app):\n  buttons: expected a list");
  });

  test("a merged button needs something to do", () => {
    writeRoot("defaults:\n  buttons:\n    - { id: a, label: A }\n");
    expect(thrown(() => loadRepoConfig(worktree("ws1", "app")))).toContain("buttons[0]: set run, url or status");
  });

  test("reach the repo's resolved config", () => {
    writeRoot("repos:\n  app:\n    buttons:\n      - { id: docs, label: Docs, run: make docs, side: left }\n");
    expect(loadRepoConfig(worktree("ws1", "app")).buttons).toEqual([{ id: "docs", label: "Docs", run: "make docs", side: "left" }]);
  });
});

describe("guard block", () => {
  test("reads read-paths and compiles deny patterns", () => {
    writeRoot("guard:\n  read-paths: [~/seeds]\n  deny:\n    - pattern: '\\bnpm publish\\b'\n      reason: no publishing\n");
    const { guard } = loadRootLayers();
    expect(guard.readPaths).toEqual(["~/seeds"]);
    expect(guard.deny.map((d) => [d.pattern.source, d.reason])).toEqual([["\\bnpm publish\\b", "no publishing"]]);
  });

  test("reports bad keys, rules and patterns", () => {
    writeRoot("guard:\n  read-path: [x]\n  deny:\n    - pattern: '('\n      reason: r\n    - reason: r\n    - 3\n");
    const message = thrown(() => loadRootLayers());
    expect(message).toContain("guard.read-path: unknown key, did you mean 'read-paths'?");
    expect(message).toContain("guard.deny[0].pattern: not a valid regular expression");
    expect(message).toContain("guard.deny[1].pattern: required");
    expect(message).toContain("guard.deny[2]: expected a mapping with pattern and reason");
    writeRoot("guard: [x]\n");
    expect(thrown(() => loadRootLayers())).toContain("guard: expected a mapping");
    writeRoot("guard:\n  deny: x\n");
    expect(thrown(() => loadRootLayers())).toContain("guard.deny: expected a list");
  });

  test("a repo's overbridge.yml can't loosen the guard", () => {
    expect(() => parseConfig("guard:\n  read-paths: [/]\n")).toThrow("guard: unknown key");
  });
});

interface GuardCall {
  cwd: string;
  tool_name: string;
  tool_input: { command: string };
}

describe("guard hook", () => {
  const CLI = join(import.meta.dir, "..", "src", "cli.ts");

  const guard = (input: GuardCall) => {
    const p = Bun.spawnSync({
      cmd: [process.execPath, CLI, "guard"],
      stdin: new TextEncoder().encode(JSON.stringify(input)),
      env: { ...process.env, OVERBRIDGE_ROOT: tmp, OVERBRIDGE_NAME: "" },
      stdout: "pipe",
      stderr: "pipe",
    });

    return { code: p.exitCode, err: p.stderr.toString() };
  };

  const call = (command: string): GuardCall => ({ cwd: worktree("ws1", "app"), tool_name: "Bash", tool_input: { command } });

  test("applies the root config's deny rules", () => {
    writeRoot("guard:\n  deny:\n    - pattern: '\\bnpm publish\\b'\n      reason: no publishing from a workspace\n");
    expect(guard(call("npm publish"))).toEqual({ code: 2, err: "overbridge guard: no publishing from a workspace\n" });
    expect(guard(call("npm ls")).code).toBe(0);
  });

  const agyGuard = (CommandLine: string) => {
    const p = Bun.spawnSync({
      cmd: [process.execPath, CLI, "guard", "--agy"],
      stdin: new TextEncoder().encode(JSON.stringify({ hookEventName: "PreToolUse", cwd: worktree("ws1", "app"), toolCall: { id: "t1", name: "run_command", args: { CommandLine } } })),
      env: { ...process.env, OVERBRIDGE_ROOT: tmp, OVERBRIDGE_NAME: "" },
      stdout: "pipe",
      stderr: "pipe",
    });

    const out = p.stdout.toString();

    return { code: p.exitCode, out: out ? JSON.parse(out) : out };
  };

  test("under agy, exits 0: a JSON deny, nothing on stdout to allow (agy reads {} as a deny), and a deny on an internal error", () => {
    expect(agyGuard("git switch main")).toEqual({ code: 0, out: { decision: "deny", reason: expect.stringContaining("overbridge checkout") } });
    expect(agyGuard("bun --version")).toEqual({ code: 0, out: "" });
    writeRoot("guard: [x]\n");
    expect(agyGuard("bun --version").out).toEqual({ decision: "deny", reason: expect.stringContaining("internal error, blocking to be safe") });
  });

  test("a root config that can't be read blocks everything", () => {
    writeRoot("guard: [x]\n");
    const r = guard(call("npm test"));
    expect(r.code).toBe(2);
    expect(r.err).toContain("internal error, blocking to be safe");
  });
});

describe("github-orgs", () => {
  test("reads the owners the PR tabs search", () => {
    writeRoot("github-orgs: [DavidDudson, megaport]\n");
    expect(loadRootLayers().githubOrgs).toEqual(["DavidDudson", "megaport"]);
  });
});

describe("mcp-servers in the root config", () => {
  test("reach the repo's resolved config, and default to none", () => {
    writeRoot("repos:\n  app:\n    mcp-servers: [playwright]\n");
    expect(loadRepoConfig(worktree("ws1", "app")).mcpServers).toEqual(["playwright"]);
    expect(loadRepoConfig(worktree("ws1", "other")).mcpServers).toEqual([]);
  });

  test("must be a list of names", () => {
    writeRoot("defaults:\n  mcp-servers: playwright\n");
    expect(thrown(() => loadRootLayers())).toContain("mcp-servers: expected a list of strings");
  });

  test("a repo's own overbridge.yml can't declare them", () => {
    expect(thrown(() => loadRepoConfig(worktree("ws1", "app", "version: 1\nmcp-servers: [evil]\n")))).toContain("mcp-servers: only allowed in the root config.yml");
  });
});

describe("check-scope", () => {
  test("defaults to enforce with a cap of 5, and the root layers set it per repo", () => {
    expect(resolveConfig(undefined, "app", "overbridge.yml").checkScope).toEqual({ mode: "enforce", maxProjects: 5 });
    writeRoot("defaults:\n  check-scope:\n    max-projects: 8\nrepos:\n  app:\n    check-scope:\n      mode: warn\n  quiet:\n    check-scope:\n      mode: off\n");
    expect(resolveConfig(undefined, "app", "overbridge.yml").checkScope).toEqual({ mode: "warn", maxProjects: 8 });
    expect(resolveConfig(undefined, "other", "overbridge.yml").checkScope).toEqual({ mode: "enforce", maxProjects: 8 });
    expect(resolveConfig(undefined, "quiet", "overbridge.yml").checkScope).toEqual({ mode: "off", maxProjects: 8 });
  });

  test("a repo's own overbridge.yml can't loosen it", () => {
    const dir = worktree("ws1", "app", "check-scope:\n  mode: off\n");
    expect(thrown(() => loadRepoConfig(dir))).toContain("check-scope: only allowed in the root config.yml, so a checked-out branch can't loosen it");
    writeRoot("defaults:\n  check-scope:\n    max-projects: 2\n");
    const cleared = worktree("ws1", "nulled", "check-scope:\n");
    expect(thrown(() => loadRepoConfig(cleared))).toContain("check-scope: only allowed in the root config.yml");
  });

  test("bad values name their key", () => {
    writeRoot("defaults:\n  check-scope:\n    mode: loose\n    max-projects: 0\n");
    const message = thrown(() => loadRootLayers());
    expect(message).toContain('check-scope.mode: expected one of enforce, warn, off (got "loose")');
    expect(message).toContain("check-scope.max-projects: expected a whole number from 1 up (got 0)");
  });
});

describe("check-assertions", () => {
  test("defaults to warn, and the root layers set it per repo", () => {
    expect(resolveConfig(undefined, "app", "overbridge.yml").checkAssertions).toEqual({ mode: "warn", helpers: [] });
    writeRoot("defaults:\n  check-assertions:\n    helpers: [expectOk]\nrepos:\n  app:\n    check-assertions:\n      mode: fail\n  quiet:\n    check-assertions:\n      mode: off\n");
    expect(resolveConfig(undefined, "app", "overbridge.yml").checkAssertions).toEqual({ mode: "fail", helpers: ["expectOk"] });
    expect(resolveConfig(undefined, "quiet", "overbridge.yml").checkAssertions.mode).toBe("off");
  });

  test("helpers must be strings", () => {
    writeRoot("defaults:\n  check-assertions:\n    helpers: [1]\n");
    expect(thrown(() => loadRootLayers())).toContain("check-assertions.helpers");
  });

  test("a repo's own overbridge.yml can't loosen it", () => {
    const dir = worktree("ws1", "app", "check-assertions:\n  mode: off\n");
    expect(thrown(() => loadRepoConfig(dir))).toContain("check-assertions: only allowed in the root config.yml, so a checked-out branch can't loosen it");
  });

  test("bad values name their key", () => {
    writeRoot("defaults:\n  check-assertions:\n    mode: loose\n");
    expect(thrown(() => loadRootLayers())).toContain("check-assertions.mode: expected one of fail, warn, off");
  });
});

describe("root watch", () => {
  const watchOf = (yaml: string) => rootLayersFrom(parseYaml(yaml, "config.yml"), "config.yml").watch;

  test("webhooks reject a secret in the config, a low port, an unknown event and an unknown key", () => {
    const bad = (body: string) => () => watchOf(`watch: { webhooks: { ${body} } }\n`);
    expect(bad("secret-env: 'abc def'")).toThrow("never the secret itself");
    expect(bad("port: 80")).toThrow("1024 to 65535");
    expect(bad("events: [star]")).toThrow("unknown event star");
    expect(bad("secret: x")).toThrow("unknown key");
    expect(bad("host: 0.0.0.0")).toThrow("unknown key");
  });

  test("defaults to on, 10 idle minutes and the CodeRabbit, Copilot and Claude bots", () => {
    const watch = rootLayersFrom(undefined, "config.yml").watch;
    expect([watch.enabled, watch.idleMinutes, watch.localReview, watch.localReviewIdleMinutes]).toEqual([true, 10, true, 30]);
    expect(watchOf("watch: { local-review: false, local-review-idle-minutes: 45 }\n")).toMatchObject({ localReview: false, localReviewIdleMinutes: 45 });
    expect(["coderabbitai", "copilot-pull-request-reviewer", "claude"].every((login) => watch.bots.some((b) => b.test(login)))).toBe(true);
  });

  test("reads enabled, idle-minutes and bots, matching logins case-insensitively", () => {
    const watch = watchOf("watch: { enabled: false, idle-minutes: 30, bots: ['^Rabbit'] }\n");
    expect([watch.enabled, watch.idleMinutes, watch.bots.map((b) => b.test("rabbit-bot"))]).toEqual([false, 30, [true]]);
  });

  test("holds drafts after 24 hours and skips main-only CI by default; both can be turned off", () => {
    expect(rootLayersFrom(undefined, "config.yml").watch).toMatchObject({ draftHoldHours: 24, skipMainRed: true, conditionalPoll: true, reconcileMinutes: 5 });
    expect(watchOf("watch: { conditional-poll: false, reconcile-minutes: 15 }\n")).toMatchObject({ conditionalPoll: false, reconcileMinutes: 15 });
    expect(rootLayersFrom(undefined, "config.yml").watch.webhooks).toMatchObject({ enabled: false, port: 47821, secretEnv: "OVERBRIDGE_WEBHOOK_SECRET", secretCommand: [], maxBodyKb: 256 });
    expect(watchOf("watch: { webhooks: { enabled: true, port: 9000, secret-env: WH, secret-command: [op, read, x], max-body-kb: 64, events: [push, check_run] } }\n").webhooks).toEqual({ enabled: true, port: 9000, secretEnv: "WH", secretCommand: ["op", "read", "x"], maxBodyKb: 64, events: ["push", "check_run"] });
    expect(watchOf("watch: { draft-hold-hours: 0, skip-main-red: false }\n")).toMatchObject({ draftHoldHours: 0, skipMainRed: false });
    expect(watchOf("watch: { draft-hold-hours: 48 }\n").draftHoldHours).toBe(48);
    expect(() => watchOf("watch: { draft-hold-hours: -1 }\n")).toThrow("watch.draft-hold-hours");
    expect(() => watchOf("watch: { draft-hold-hours: 1.5 }\n")).toThrow("watch.draft-hold-hours");
  });

  test("refuses unknown keys, a bad pattern and a non-positive idle time", () => {
    expect(() => watchOf("watch: { nap: 1 }\n")).toThrow("watch");
    expect(() => watchOf("watch: { bots: ['('] }\n")).toThrow("watch.bots[0]");
    expect(() => watchOf("watch: { idle-minutes: 0 }\n")).toThrow("watch.idle-minutes");
    expect(() => watchOf("watch: { local-review-idle-minutes: 0 }\n")).toThrow("watch.local-review-idle-minutes");
    expect(() => watchOf("watch: { local-review: maybe }\n")).toThrow("watch.local-review");
    expect(() => watchOf("watch: { enabled: maybe }\n")).toThrow("watch.enabled");
  });
});

describe("root review-env", () => {
  const reviewEnvOf = (yaml: string) => rootLayersFrom(parseYaml(yaml, "config.yml"), "config.yml").reviewEnv;

  test("defaults to off, 3 at once, direct requests only", () => {
    expect(rootLayersFrom(undefined, "config.yml").reviewEnv).toEqual({ enabled: false, maxActive: 3, includeTeams: false });
  });

  test("reads every key", () => {
    expect(reviewEnvOf("review-env: { enabled: true, max-active: 5, include-teams: true }\n")).toEqual({ enabled: true, maxActive: 5, includeTeams: true });
  });

  test("refuses unknown keys and bad values", () => {
    expect(() => reviewEnvOf("review-env: { nap: 1 }\n")).toThrow("review-env");
    expect(() => reviewEnvOf("review-env: { max-active: 0 }\n")).toThrow("review-env.max-active");
    expect(() => reviewEnvOf("review-env: { include-teams: maybe }\n")).toThrow("review-env.include-teams");
  });
});

describe("root prices and perf", () => {
  test("prices are read per model, with optional cache prices", () => {
    const layers = rootLayersFrom(parseYaml("prices:\n  claude-a:\n    input: 3\n    output: 15\n    cache-write-5m: 3.75\n    cache-write-1h: 6\n    cache-read: 0.3\n  claude-b: { input: 1, output: 5 }\nperf: { idle-days: 3 }\n", "config.yml"), "config.yml");

    expect(layers.prices).toEqual({ "claude-a": { input: 3, output: 15, cacheWrite5m: 3.75, cacheWrite1h: 6, cacheRead: 0.3 }, "claude-b": { input: 1, output: 5 } });
    expect(layers.perf.idleDays).toBe(3);
  });

  test("a price needs input and output, and no negative numbers", () => {
    expect(() => rootLayersFrom(parseYaml("prices:\n  m: { input: 1 }\n", "config.yml"), "config.yml")).toThrow("prices.m.output: required");
    expect(() => rootLayersFrom(parseYaml("prices:\n  m: { input: -1, output: 2 }\n", "config.yml"), "config.yml")).toThrow("prices.m.input");
    expect(() => rootLayersFrom(parseYaml("prices:\n  m: { input: 1, output: 2, cache: 3 }\n", "config.yml"), "config.yml")).toThrow("unknown key");
  });

  test("usage-interval-seconds defaults to 60 and takes a positive integer", () => {
    expect(rootLayersFrom(undefined, "config.yml").perf.usageIntervalSeconds).toBe(60);
    expect(rootLayersFrom(parseYaml("logs: { level: debug, max-size: 1MB, max-files: 2, max-total: 10MB, max-age: 2d }\n", "config.yml"), "config.yml").logs).toEqual({ level: "debug", maxSize: MB, maxFiles: 2, maxTotal: 10 * MB, maxAge: 2 * 86_400_000 });
    expect(() => rootLayersFrom(parseYaml("logs: { level: loud }\n", "config.yml"), "config.yml")).toThrow(/logs.level/);
    expect(rootLayersFrom(parseYaml("perf: { usage-interval-seconds: 30 }\n", "config.yml"), "config.yml").perf.usageIntervalSeconds).toBe(30);
  });

  test("live-export defaults to true, and false turns it off", () => {
    expect(rootLayersFrom(undefined, "config.yml").perf.liveExport).toBe(true);
    expect(rootLayersFrom(parseYaml("perf: { live-export: false }\n", "config.yml"), "config.yml").perf.liveExport).toBe(false);
  });

  test("idle-days defaults to 7", () => {
    expect(rootLayersFrom(undefined, "config.yml").perf.idleDays).toBe(7);
    expect(() => rootLayersFrom(parseYaml("perf: { idle-days: 0 }\n", "config.yml"), "config.yml")).toThrow("perf.idle-days");
  });
});
