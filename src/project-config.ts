import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { type AgentLaunch, envNameFault } from "./agent-launch";
import { AGENT_KINDS, AgentKind } from "./agent-kind";
import { BINDING_FIELDS, BINDING_PANES, type Binding, type Bindings, isBindingKey } from "./binding-types";
import type { TimeoutRule } from "./check-timeout";
import { DEFAULT_TIMEOUT_SECONDS, type TimeoutKind, type TimeoutSeconds } from "./bounded";
import { GateMode } from "./assertion-gate";
import { type AgentRule, RULE_CRITERIA } from "./agent-rules";
import { type CodeRabbitConfig, DEFAULT_CODERABBIT, flagProblem, MAX_CODERABBIT_PENDING_SECONDS, MAX_CODERABBIT_TIMEOUT_SECONDS } from "./coderabbit";
import { DEFAULT_CLASSES, MAX_NICE, MIN_WORKSPACE_NICE, type PriorityClass, type PriorityRule } from "./check-priority";
import { defaultLogConfig, isLogLevel, LOG_LEVELS, type LogConfig, parseAge, parseBytes, parseCount } from "./log";
import { repoOf, root } from "./paths";
import { defaultPreCommit, type PreCommitConfig } from "./pre-commit";
import { programVerdict } from "./request-policy";
import type { ModelPrice, PriceTable } from "./prices";
import { loadRepos } from "./config";
import { slugFromUrl, WORKLIST_SCOPES, type WorklistScope } from "./pm/board-github";
import type { WorkStatus } from "./pm/worklist";
import { isUniqueMode, UNIQUE_MODES, type UniqueMode } from "./branch-unique";
import { defaultIde, linkTemplateProblems } from "./file-links";
import { IDES, type IdeConfig } from "./ide";
import { type ClockSpan, parseClock, type Weekday, WEEKDAYS, type WorkingHours } from "./working-hours";
import { errorMessage, fail, isBoolean, isNumber, isRecord, isString, type Json, type JsonObject } from "./util";

const NATIVE_MODES = ["off", "nudge", "ban"] as const;

type NativeMode = (typeof NATIVE_MODES)[number];

/** Per-repo rules live in `overbridge.yml` at the repo (worktree) root. */
export const CONFIG_FILE = "overbridge.yml";
const CONFIG_VERSION = 1;

export const PM_NAMES = ["github", "jira"] as const;

export type PmName = (typeof PM_NAMES)[number];


export interface ProjectManagement {
  name: PmName;
  project: string;
  /** Provider base URL, e.g. a Jira site. */
  url?: string;
  /**
   * Where tech-debt items go: the id of a parent item (an epic), or `label:<name>` to tag them instead.
   * Unset means tech-debt items are filed with no parent.
   */
  techDebt?: string;
  /** Branch name template; see `BRANCH_PLACEHOLDERS`. Unset means the provider's default. */
  branch?: string;
  /** Workspace name template; see `WORKSPACE_PLACEHOLDERS`. Unset means the provider's default. */
  workspace?: string;
  /** Item type (a Jira issue type or a GitHub label) to the `{type}` a branch name uses; `default` covers the rest. */
  branchTypes?: Record<string, string>;
  /** Issue type for new items (Jira). Unset means `Task`. */
  issueType?: string;
  /** JQL that narrows the work list's Jira query. Unset means `DEFAULT_WORKLIST_JQL`; empty means no narrowing. */
  worklistJql?: string;
  /** GitHub only: whose issues the work list shows. Unset means `assigned`. Ignored when `worklistProject` is set. */
  worklistScope?: WorklistScope;
  /** GitHub only: a Projects v2 board, `<owner>/<number>` or a bare number (the repo's owner), whose items replace "assigned to me". */
  worklistProject?: string;
  /** With `worklistProject`: the Status values to list. Unset means every status except Done. */
  worklistStatuses?: string[];
}

const BRANCH_PLACEHOLDERS = ["id", "number", "slug", "type"] as const;
const WORKSPACE_PLACEHOLDERS = ["id", "number", "repo"] as const;

/** Problems with a name template: unknown placeholders, and a missing `{id}`/`{number}` when one is required. */
function templateProblems(template: string, allowed: readonly string[], needsId: boolean): string[] {
  const used = [...template.matchAll(/\{([^}]*)\}/g)].map((m) => m[1]!);
  const problems = used.flatMap((p) => (allowed.includes(p) ? [] : [`unknown placeholder {${p}} (allowed: ${allowed.map((a) => `{${a}}`).join(", ")})`]));

  if (needsId && !used.some((p) => p === "id" || p === "number")) problems.push("needs {id} or {number}, so a branch names its item");

  return problems;
}

const APP_WHEN = ["always", "feature-branch"] as const;

type AppWhen = (typeof APP_WHEN)[number];

/** How to tell an app is up. A tcp `port` of undefined means the port allocated at start. */
type Ready = { kind: "http"; url: string } | { kind: "tcp"; port?: number };

/** One launchable app. `{port}` in `start`, `stop`, `prepare` and the ready url is the allocated port. */
export interface AppSpec {
  id: string;
  label: string;
  /** Working directory, relative to the repo root. */
  dir: string;
  start: string;
  /** Teardown command; absent means signal the whole process group. */
  stop?: string;
  /** Runs to completion before `start`. */
  prepare?: string;
  /** Pool of ports; at most this many workspaces can run the app at once. Empty when it needs none. */
  ports: number[];
  ready?: Ready;
  /** Open the browser once ready. */
  open: boolean;
  when: AppWhen;
}

/** Shell commands skills run to check a change. Each is optional; a missing one means the repo has none. */
const COMMAND_NAMES = ["lint", "typecheck", "test", "build", "format"] as const;

type CommandName = (typeof COMMAND_NAMES)[number];

type Commands = Partial<Record<CommandName, string>>;

/**
 * Shell commands overbridge runs at points in a worktree's life. Read only from the root `config.yml`: a hook
 * in a repo's own file would run whatever a checked-out branch says.
 */
const HOOK_NAMES = ["post-add", "post-checkout", "post-pr", "pre-remove"] as const;

export type HookName = (typeof HOOK_NAMES)[number];

type Hooks = Partial<Record<HookName, string[]>>;

/**
 * How to enter a repo's dev shell. `enter` is a command prefix (the command to run is appended). With `env`
 * (a command printing NUL-separated KEY=VALUE pairs, as `env -0` does) overbridge caches the resolved env,
 * keyed on the hash of the `key` files, and runs commands directly with it instead of through `enter`.
 */
export interface ShellSpec {
  enter: string;
  env?: string;
  /** Repo-relative files whose contents key the cached env. */
  key: string[];
}

/** How `overbridge check` queues a command: when it may start, and when it is killed. */
export interface CheckQueue {
  /** Beside a running check, start another only while the 1-minute load average is under this share of the cores. */
  maxLoadPercent: number;
  /** Beside a running check, start another only while the CPU, measured over the last second, is less busy than this; over 100 never holds one back. */
  maxCpuPercent: number;
  /** At most this many runs at once; unset leaves the load as the only limit. */
  maxParallel?: number;
  /** Kill the run after this long, busy or not. Read only from the root config, and `--timeout-seconds` may only lower it, so an agent cannot give itself longer. */
  timeoutSeconds: number;
  /** Limit for a heavy run (compile, whole suite) when longer than `timeoutSeconds`. Root config only. */
  heavyTimeoutSeconds: number;
  /** A command that contains `match` gets `seconds` as its limit (first match wins). Root config only. */
  timeoutRules: readonly TimeoutRule[];
  /** A command that has passed before may run at least this many times its usual run time (0 = off). Root config only. */
  timeoutHeadroom: number;
  /** The most the heavy and headroom limits reach, in seconds. Root config only. */
  maxTimeoutSeconds: number;
  /** Kill the run once its process group has used no CPU for this long. */
  stallSeconds: number;
  /** Give up waiting for a turn after this long. */
  waitSeconds: number;
  /** A check whose past runs took under this long starts at once, past the queue and the load gate; 0 queues every check. */
  skipQueueSeconds: number;
  /** Reuse a pass of a command that names a git ref (`--changed origin/main`) while the tree and what each ref resolves to are unchanged; false reruns such a command every time. */
  reuseRefChecks: boolean;
  /** Repo-relative folders a bare program in a check is looked up in, nearest the cwd first, before PATH. */
  binDirs: readonly string[];
  /** Worker threads each check may use (0 turns the caps off): caps nx (`NX_PARALLEL`), esbuild (`GOMAXPROCS`), Angular, vitest and libuv, so one build cannot spawn hundreds of processes. Root config only. */
  threads: number;
  /** At most this many heavy (Angular and other compile) runs at once, beside `max-parallel`; 0 leaves only `max-parallel`. Root config only. */
  heavyMaxParallel: number;
  /** Worker threads a heavy run may use, in place of `threads`; 0 uses `threads`. Root config only. */
  heavyThreads: number;
  /** `--max-old-space-size` (MB) a heavy run's node processes get through `NODE_OPTIONS`, unless one is already set; 0 sets none. Root config only. */
  heavyMemoryMb: number;
  /** The class a claim's checks queue at; higher classes start first. */
  priority?: string;
  /** Tried in order before `priority`; the first whose patterns match the claim names its class. */
  priorityRules: PriorityRule[];
  /** From the root `priority-classes`, highest first; shared by every repo because they share one queue. */
  classes: readonly PriorityClass[];
}

/** `check-changed` in `overbridge.yml`. */
export interface CheckChangedConfig {
  /** Run each changed project and target as its own check (default true); false is one `nx run-many` over all of them. */
  split: boolean;
  /** Words added to a `test` target so it runs only what the branch changed; `{base}` is the base ref. Default `["--changed", "{base}"]`. */
  testArgs: string[];
}

const defaultCheckChanged = (): CheckChangedConfig => ({ split: true, testArgs: ["--changed", "{base}"] });

/** What `overbridge check` does with a command that runs more than the branch changed. */
export const CheckScopeMode = { Enforce: "enforce", Warn: "warn", Off: "off" } as const;

export type CheckScopeMode = (typeof CheckScopeMode)[keyof typeof CheckScopeMode];

const CHECK_SCOPE_MODES: readonly CheckScopeMode[] = Object.values(CheckScopeMode);

export interface CheckScope {
  /** `enforce` refuses the command, `warn` prints why and runs it, `off` skips the check. */
  mode: CheckScopeMode;
  /** `nx run-many` with a longer `-p` list counts as unscoped. */
  maxProjects: number;
}

/** What `overbridge check --assertions` does with a finding: `fail` fails the run on a fail-level one, `warn` only prints, `off` skips the gate. */
export interface CheckAssertions {
  mode: GateMode;
  /** Extra function names that count as an assertion. */
  helpers: string[];
}

const CHECK_ASSERTIONS_MODES: readonly GateMode[] = Object.values(GateMode);

/** Warn first: the scan is a text heuristic, so a repo opts into `fail` once its false-positive rate is known. */
const defaultCheckAssertions = (): CheckAssertions => ({ mode: GateMode.Warn, helpers: [] });

const defaultCheckScope = (): CheckScope => ({ mode: CheckScopeMode.Enforce, maxProjects: 5 });

export const defaultCheckQueue = (): CheckQueue => ({
  maxLoadPercent: 300,
  maxCpuPercent: 75,
  timeoutSeconds: 120,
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

const DEFAULT_PERSONA_DIR = ".overbridge/personas";

/** Subagents the harness runs at once. */
export const HARNESS_SUBAGENT_CAP = 20;

export interface ReviewConfig {
  /** Reviewer personas to run; unset means auto-select by diff signals. */
  personas?: string[];
  /** Personas to skip, applied after `personas` or auto-selection. */
  exclude: string[];
  /** Repo-relative directory of repo-local personas. */
  localDir: string;
  /** Whether `ship-pr` runs `mob-review` on the branch before pushing and opening the PR. Default true. */
  shipPr: boolean;
  /** Most reviewers a panel starts at once; 0 follows the root `agent-gate`'s `max-running` (or the harness cap of 20 with the gate off). */
  maxParallel: number;
  /** Whether each panel and its findings are recorded in the workspace's history (`review stats`, the Stats tab). Default true. */
  record: boolean;
  /** The CodeRabbit CLI as a reviewer of the panel (`review coderabbit`). */
  coderabbit: CodeRabbitConfig;
}

/** How `overbridge pr status` reads a PR's checks. */
interface CiConfig {
  /** Case-insensitive regexes of check names that wait for a person (a policy or approval bot): `pr status` reports them apart from the rest. */
  gates: string[];
}

/** What `overbridge diff --focused` treats as generated; from the root `config.yml` only, so a branch can't hide its own files from a reviewer. */
export interface DiffConfig {
  /** Globs (matched against repo-relative paths) of files that are generated: their changes collapse to one line. */
  generated: string[];
  /** Unchanged lines the focused diff keeps either side of a change. Default 1: aggressive, so a change reads without its surroundings. */
  context: number;
  /** The same once the diff is relaxed (`c` in the diff views). Default 3. */
  relaxedContext: number;
}

const WORK_STATUSES = ["todo", "in-progress", "blocked", "done"] as const satisfies readonly WorkStatus[];

/** What `overbridge icebox` may delete with `--prune` (repo-relative paths git ignores, such as `node_modules`), and when the sidebar suggests it. */
interface IceboxConfig {
  prune: string[];
  /** Suggest iceboxing a workspace whose PRs are all drafts and idle this many days; unset turns the suggestion off. */
  idleDays?: number;
}

/** `browser` in `overbridge.yml`: when the browser panel opens and how long it may sit hidden. */
interface BrowserConfig {
  mode: (typeof BROWSER_MODES)[number];
  /** Minutes a hidden browser stays alive before it closes; 0 keeps it. */
  idleCloseMinutes: number;
  profile: (typeof BROWSER_PROFILES)[number];
}

/** `agent` in `overbridge.yml` (and the root `defaults`): how the agent behaves in the repo. */
interface AgentSettings {
  /** `agent.zero-comments`: agents add no code comments and make no README or docs edits (`src/zero-comments.ts`). A workspace's own setting wins. */
  zeroComments: boolean;
}

/** `loop-item` settings. */
interface LoopConfig {
  /** Whether `loop-item` opens the PR after self-review (default true); false stops with a committed branch, like `--no-pr`. */
  pr: boolean;
  /** `ask` (default): `loop-item` stops for the user to approve its plan and scope. `auto`: it treats them as approved and carries on; a scope `SPLIT` or `CLARIFY` still stops it. */
  approve: LoopApprove;
}

type LoopApprove = "ask" | "auto";

const LOOP_APPROVE: readonly LoopApprove[] = ["ask", "auto"];

const isLoopApprove = (v: string): v is LoopApprove => LOOP_APPROVE.some((a) => a === v);

/** `branch` settings. */
interface BranchConfig {
  /** When a proposed branch name gets a time stamp: `collision` (default; only when the name is taken by a branch that is not live), `always` or `never`. */
  unique: UniqueMode;
}

export interface ProjectConfig {
  version: typeof CONFIG_VERSION;
  projectManagement?: ProjectManagement;
  /** GitHub Projects v2 `Status` column name (lower-cased) to work status. Names not listed fall back to `statusFromColumn`. */
  boardColumns: Record<string, WorkStatus>;
  apps: AppSpec[];
  commands: Commands;
  review: ReviewConfig;
  ci: CiConfig;
  diff: DiffConfig;
  ide?: IdeConfig;
  /** The repo's dev shell, if it declares one. */
  shell?: ShellSpec;
  checkQueue: CheckQueue;
  /** `check-inputs`: a check command to the globs (repo-relative) of the files it reads; a pass is reused while those files are unchanged. */
  checkInputs: Record<string, string[]>;
  /** `agent`: settings for the agent that works in this repo. */
  agent: AgentSettings;
  /** `check-changed`: how `overbridge check --changed` splits and scopes an Nx repo's checks. */
  checkChanged: CheckChangedConfig;
  /** How `overbridge check` treats an unscoped command, from the root `config.yml` only. */
  checkScope: CheckScope;
  /** The assertion-density gate of `overbridge check --assertions`, from the root `config.yml` only. */
  checkAssertions: CheckAssertions;
  icebox: IceboxConfig;
  browser: BrowserConfig;
  /** `pre-commit`: whether agent commits skip the repo's pre-commit hook, and what runs its tools once before shipping. */
  preCommit: PreCommitConfig;
  loop: LoopConfig;
  branch: BranchConfig;
  /** Lifecycle hooks, from the root `config.yml` only. Present only when there are any. */
  hooks?: Hooks;
  /** Top panel buttons, from the root `config.yml` only. */
  buttons: ButtonSpec[];
  /** Names of the repo's `.mcp.json` servers Claude starts without asking, from the root `config.yml` only. */
  mcpServers: string[];
  /** Top-level `x-<name>` keys, as written. Present only when there are any. */
  extensions?: Record<string, Json>;
}

export const defaultConfig = (): ProjectConfig => ({
  version: CONFIG_VERSION,
  boardColumns: {},
  apps: [],
  commands: {},
  review: { exclude: [], localDir: DEFAULT_PERSONA_DIR, shipPr: true, maxParallel: 0, record: true, coderabbit: { ...DEFAULT_CODERABBIT } },
  ci: { gates: [] },
  diff: { generated: [], context: 1, relaxedContext: 3 },
  checkQueue: defaultCheckQueue(),
  checkInputs: {},
  agent: { zeroComments: false },
  checkChanged: defaultCheckChanged(),
  checkScope: defaultCheckScope(),
  checkAssertions: defaultCheckAssertions(),
  icebox: { prune: [] },
  browser: { mode: "manual", idleCloseMinutes: 10, profile: "workspace" },
  preCommit: defaultPreCommit(),
  loop: { pr: true, approve: "ask" },
  branch: { unique: "collision" },
  buttons: [],
  mcpServers: [],
});

/** The sections whose crates own their keys: the parser lets them through and `overbridge config check` validates them. */
const SECTION_NAMES = ["checkq", "life", "lsp", "gui-views"];

const TOP_KEYS = ["version", "project-management", "board", "apps", "commands", "review", "ci", "ide", "shell", "check-queue", "check-inputs", "check-scope", "check-assertions", "check-changed", "icebox", "browser", "pre-commit", "loop", "branch", "diff", "hooks", "buttons", "mcp-servers", "agent", "checkq"];
const AGENT_SETTING_KEYS = ["zero-comments"];
const CHECK_SCOPE_KEYS = ["mode", "max-projects"];
const CHECK_ASSERTIONS_KEYS = ["mode", "helpers"];
const CHECK_CHANGED_KEYS = ["split", "test-args"];
const SHELL_KEYS = ["enter", "env", "key"];
const CHECK_QUEUE_KEYS = ["max-load-percent", "max-cpu-percent", "max-parallel", "timeout-seconds", "heavy-timeout-seconds", "timeout-rules", "timeout-headroom", "max-timeout-seconds", "stall-seconds", "wait-seconds", "skip-queue-seconds", "reuse-ref-checks", "bin-dirs", "threads", "heavy-max-parallel", "heavy-threads", "heavy-memory-mb", "priority", "priority-rules"];
const PRIORITY_RULE_KEYS = ["priority", "branch", "item", "type", "label"];
const ICEBOX_KEYS = ["prune", "idle-days"];
const BROWSER_MODES = ["auto", "manual", "off"] as const;
const BROWSER_PROFILES = ["workspace", "repo"] as const;
const BROWSER_KEYS = ["mode", "idle-close-minutes", "profile"];
const PRE_COMMIT_KEYS = ["skip", "run"];
const DIFF_KEYS = ["generated", "context", "relaxed-context"];
const CI_KEYS = ["gates"];
const REVIEW_KEYS = ["personas", "exclude", "local-dir", "ship-pr", "max-parallel", "record", "coderabbit"];

const CODERABBIT_KEYS = ["enabled", "flags", "timeout-seconds", "pending-seconds"];
const BOARD_KEYS = ["columns"];
const PM_KEYS = ["name", "project", "url", "tech-debt", "branch", "workspace", "branch-types", "issue-type", "worklist-jql", "worklist-scope", "worklist-project", "worklist-statuses"];
const APP_KEYS = ["id", "label", "dir", "start", "stop", "prepare", "ports", "ready", "open", "when"];

function distance(a: string, b: string): number {
  const row = Array.from({ length: b.length + 1 }, (_, i) => i);

  for (let i = 1; i <= a.length; i++) {
    let prev = row[0]!;
    row[0] = i;

    for (let j = 1; j <= b.length; j++) {
      const tmp = row[j]!;
      row[j] = Math.min(row[j]! + 1, row[j - 1]! + 1, prev + (a[i - 1] === b[j - 1] ? 0 : 1));
      prev = tmp;
    }
  }

  return row[b.length]!;
}

/** The allowed key closest to `key`, if it is plausibly a typo of it. */
export function suggest(key: string, allowed: readonly string[]): string | undefined {
  let best: string | undefined;
  let bestDistance = Infinity;

  for (const candidate of allowed) {
    const d = distance(key.toLowerCase(), candidate);

    if (d < bestDistance) [best, bestDistance] = [candidate, d];
  }

  return bestDistance <= Math.max(2, Math.floor(key.length / 3)) ? best : undefined;
}

/** `x-<name>` keys are left for extensions: overbridge keeps them as written and never reads them. */
const isExtensionKey = (key: string) => /^x-[A-Za-z0-9]/.test(key);

class Problems {
  readonly list: string[] = [];
  /** A partial layer of a merged config: required keys may come from another layer. */
  constructor(readonly partial = false) {}
  add(path: string, message: string) {
    this.list.push(path ? `${path}: ${message}` : message);
  }
  /** Report every key of `obj` not in `allowed`, suggesting the nearest valid key. */
  unknownKeys(obj: JsonObject, allowed: readonly string[], path: string, extensions = false) {
    for (const key of Object.keys(obj)) {
      if (allowed.includes(key) || (extensions && isExtensionKey(key))) continue;
      const hint = suggest(key, allowed);
      this.add(path ? `${path}.${key}` : key, `unknown key${hint ? `, did you mean '${hint}'?` : ` (allowed: ${allowed.join(", ")})`}`);
    }
  }
  string(obj: JsonObject, key: string, path: string, required: boolean): string | undefined {
    const at = path ? `${path}.${key}` : key;
    const v = obj[key];

    if (v === undefined || v === null) {
      if (required && !this.partial) this.add(at, "required");

      return;
    }

    // YAML parses `project: 123` as a number; accept it for ids and project numbers.
    if (isNumber(v)) return String(v);

    if (!isString(v) || v === "") {
      this.add(at, "expected a non-empty string");

      return;
    }

    return v;
  }
  /** A list of non-empty strings, or undefined when the key is absent. */
  stringList(obj: JsonObject, key: string, path: string): string[] | undefined {
    const at = path ? `${path}.${key}` : key;
    const v = obj[key];

    if (v === undefined || v === null) return;

    if (!Array.isArray(v)) {
      this.add(at, "expected a list of strings");

      return;
    }

    const out: string[] = [];
    v.forEach((item, i) => {
      if (!isString(item) || item === "") this.add(`${at}[${i}]`, "expected a non-empty string");
      else out.push(item);
    });

    return out;
  }
  /** A whole number from 1 to `max`, or undefined when the key is absent. */
  positiveInt(obj: JsonObject, key: string, path: string, max = Number.MAX_SAFE_INTEGER): number | undefined {
    return this.wholeNumber(obj, key, path, 1, max);
  }
  /** A boolean, or undefined when the key is absent. */
  bool(obj: JsonObject, key: string, path: string): boolean | undefined {
    const v = obj[key];

    if (v === undefined || v === null) return;

    if (v !== true && v !== false) {
      this.add(`${path}.${key}`, `expected true or false (got ${JSON.stringify(v)})`);

      return;
    }

    return v;
  }
  /** A whole number from 0 up, or undefined when the key is absent. */
  wholeInt(obj: JsonObject, key: string, path: string): number | undefined {
    return this.wholeNumber(obj, key, path, 0, Number.MAX_SAFE_INTEGER);
  }
  private wholeNumber(obj: JsonObject, key: string, path: string, min: number, max: number): number | undefined {
    const at = path ? `${path}.${key}` : key;
    const v = obj[key];

    if (v === undefined || v === null) {
      return;
    }

    if (!isNumber(v) || !Number.isInteger(v) || v < min || v > max) {
      this.add(at, `expected a whole number from ${min}${max === Number.MAX_SAFE_INTEGER ? " up" : ` to ${max}`} (got ${JSON.stringify(v)})`);

      return;
    }

    return v;
  }
  oneOf<T extends string>(value: string | undefined, choices: readonly T[], path: string): T | undefined {
    if (value === undefined) return;

    const choice = choices.find((c) => c === value);

    if (choice !== undefined) return choice;
    this.add(path, `expected one of ${choices.join(", ")} (got "${value}")`);
  }
}

/** `review.coderabbit`: `enabled` (true, false or auto), `flags` for `coderabbit review`, `timeout-seconds`, `pending-seconds`. */
function parseCodeRabbit(p: Problems, raw: Json | undefined): CodeRabbitConfig {
  const config: CodeRabbitConfig = { ...DEFAULT_CODERABBIT, flags: [] };

  if (raw === undefined || raw === null) return config;

  if (!isRecord(raw)) {
    p.add("review.coderabbit", `expected a mapping with ${CODERABBIT_KEYS.join(", ")}`);

    return config;
  }

  p.unknownKeys(raw, CODERABBIT_KEYS, "review.coderabbit");
  const enabled = raw.enabled;

  if (enabled === undefined || enabled === null) config.enabled = DEFAULT_CODERABBIT.enabled;
  else if (isBoolean(enabled) || enabled === "auto") config.enabled = enabled;
  else p.add("review.coderabbit.enabled", `expected true, false or auto (got ${JSON.stringify(enabled)})`);

  config.flags = p.stringList(raw, "flags", "review.coderabbit") ?? [];

  config.flags.forEach((flag, i) => {
    const problem = flagProblem(flag);

    if (problem) p.add(`review.coderabbit.flags[${i}]`, problem);
  });

  config.timeoutSeconds = p.positiveInt(raw, "timeout-seconds", "review.coderabbit", MAX_CODERABBIT_TIMEOUT_SECONDS) ?? DEFAULT_CODERABBIT.timeoutSeconds;
  config.pendingSeconds = p.positiveInt(raw, "pending-seconds", "review.coderabbit", MAX_CODERABBIT_PENDING_SECONDS) ?? DEFAULT_CODERABBIT.pendingSeconds;

  return config;
}

const APP_ID_RE = /^[A-Za-z0-9][A-Za-z0-9._-]*$/;
const portOk = (n: unknown): n is number => isNumber(n) && Number.isInteger(n) && n >= 1 && n <= 65535;

const isAbsent = <T>(value: T | undefined | null): value is undefined | null => value === undefined || value === null;

/** Report `obj[key]` when it is set to something other than a boolean; `path` is the block it sits in. */
function expectBool(p: Problems, obj: JsonObject, key: string, path: string): void {
  if (obj[key] !== undefined && !isBoolean(obj[key])) p.add(path ? `${path}.${key}` : key, "expected true or false");
}

/** A boolean switch that is on unless set to false; anything else but a boolean is reported. */
function enabledFlag(p: Problems, obj: JsonObject, key: string, path = ""): boolean {
  expectBool(p, obj, key, path);

  return obj[key] !== false;
}

/** `obj[key]` as a boolean, or `fallback` when unset; anything else is reported. */
function boolOr(p: Problems, obj: JsonObject, key: string, at: string, fallback: boolean): boolean {
  const value = obj[key];

  if (isAbsent(value)) return fallback;

  if (isBoolean(value)) return value;
  p.add(at, "expected true or false");

  return fallback;
}

/** Report a `version` this overbridge does not read. */
function checkVersion(p: Problems, raw: JsonObject): void {
  if (raw.version !== undefined && raw.version !== CONFIG_VERSION) {
    p.add("version", `unsupported version ${JSON.stringify(raw.version)} (this overbridge reads version ${CONFIG_VERSION})`);
  }
}

/** `value` as a mapping with only the `allowed` keys; undefined when unset or not a mapping (`expected` is reported for the latter). */
function mapping(p: Problems, value: Json | undefined, key: string, expected: string, allowed: readonly string[]): JsonObject | undefined {
  if (isAbsent(value)) return undefined;

  if (!isRecord(value)) {
    p.add(key, expected);

    return undefined;
  }

  p.unknownKeys(value, allowed, key);

  return value;
}

const checkAppId = (p: Problems, id: string | undefined, at: string): void => {
  // the id names the app's record and log files, so it must not be able to leave their directory
  if (id !== undefined && !APP_ID_RE.test(id)) p.add(at, `'${id}' must start with a letter or digit and use only letters, digits, '.', '_' and '-'`);
};

/** `apps[i].ports`: a list of distinct ports, or empty (a problem is recorded for anything else). */
function parseAppPorts(p: Problems, entry: JsonObject, path: string): number[] {
  const ports = entry.ports;

  if (ports === undefined) return [];

  if (!Array.isArray(ports) || !ports.every(portOk)) p.add(`${path}.ports`, "expected a list of ports (1-65535)");
  else if (new Set(ports).size !== ports.length) p.add(`${path}.ports`, "duplicate port");
  else return ports;

  return [];
}

/** `apps[i].ready`: an http url or a tcp port to wait for, or undefined when unset or unusable. */
function parseAppReady(p: Problems, entry: JsonObject, path: string): Ready | undefined {
  const r = entry.ready;
  const at = `${path}.ready`;

  if (isAbsent(r)) return undefined;

  if (!isRecord(r)) {
    p.add(at, "expected a mapping with http or tcp");

    return undefined;
  }

  p.unknownKeys(r, ["http", "tcp"], at);

  if ((r.http === undefined) === (r.tcp === undefined)) {
    p.add(at, "set exactly one of http or tcp");

    return undefined;
  }

  if (r.http !== undefined) {
    const url = p.string(r, "http", at, true);

    return url ? { kind: "http", url } : undefined;
  }

  if (r.tcp === "{port}" || r.tcp === true) return { kind: "tcp" };

  if (portOk(r.tcp)) return { kind: "tcp", port: r.tcp };
  p.add(`${at}.tcp`, 'expected a port number or "{port}"');

  return undefined;
}

/** `apps[i].open`: whether to open the app when it is ready. */
function parseAppOpen(p: Problems, entry: JsonObject, path: string): boolean {
  if (entry.open === undefined) return false;

  if (!isBoolean(entry.open)) {
    p.add(`${path}.open`, "expected true or false");

    return false;
  }

  return entry.open;
}

/** A `{port}` placeholder needs `ports` to fill it. */
function checkPortPlaceholders(p: Problems, path: string, commands: (string | undefined)[], ready: Ready | undefined, ports: number[]): void {
  const usesPort = [...commands, ready?.kind === "http" ? ready.url : undefined].some((s) => s?.includes("{port}"));

  if (usesPort && ports.length === 0) p.add(`${path}.ports`, "required when a command or ready url uses {port}");

  if (ready?.kind === "tcp" && ready.port === undefined && ports.length === 0) p.add(`${path}.ready.tcp`, "{port} needs ports");
}

function validateApp(entry: JsonObject, path: string, p: Problems): AppSpec | undefined {
  p.unknownKeys(entry, APP_KEYS, path);
  const id = p.string(entry, "id", path, true);
  checkAppId(p, id, `${path}.id`);
  const start = p.string(entry, "start", path, true);
  const label = p.string(entry, "label", path, false);
  const dir = p.string(entry, "dir", path, false);
  const prepare = p.string(entry, "prepare", path, false);
  // `stop: ~` (or absent) means kill the process group
  const stop = p.string(entry, "stop", path, false);
  const ports = parseAppPorts(p, entry, path);
  const ready = parseAppReady(p, entry, path);
  const open = parseAppOpen(p, entry, path);
  const when = p.oneOf(p.string(entry, "when", path, false), APP_WHEN, `${path}.when`) ?? "always";
  checkPortPlaceholders(p, path, [start, stop, prepare], ready, ports);

  if (!id || !start) return;

  const app: AppSpec = { id, label: label ?? id, dir: dir ?? ".", start, ports, open, when };

  if (stop) app.stop = stop;

  if (prepare) app.prepare = prepare;

  if (ready) app.ready = ready;

  return app;
}

const ROOT_ONLY = "only allowed in the root config.yml, so a checked-out branch can't run commands";

/** A button the top panel shows, from the root `config.yml` only (its `status` runs on every refresh). */
export interface ButtonSpec {
  id: string;
  label: string;
  /** Shell command run in the worktree on each refresh: its output is the button's text, no output hides it. */
  status?: string;
  /** Shell command run in the worktree, detached, when the button is pressed. */
  run?: string;
  /** URL opened when the button is pressed: `{ws}`, `{repo}`, `{branch}` and `{pr}` are filled in. */
  url?: string;
  side: "left" | "right";
}

const BUTTON_KEYS = ["id", "label", "status", "run", "url", "side"];

/** `path` without a leading `./` or trailing `/`, so a configured prune path compares equal to what git lists. */
const normalizePrunePath = (path: string): string => path.replace(/^(\.\/)+/, "").replace(/\/+$/, "");

/** A path below the repo root: no `..`, no absolute path, no glob or pathspec magic, and never git's or the workspace's own files. */
function isPrunablePath(path: string): boolean {
  const parts = normalizePrunePath(path).split("/");

  return !path.startsWith("/") && !parts.includes("") && !parts.includes("..") && !parts.includes(".") && ![".git", ".claude"].includes(parts[0]!) && !/[*?[\\:]/.test(path);
}

/** What every section of `validateConfig` reads and fills: one layer's YAML, the problems found so far and the config being built. */
interface ConfigCtx {
  raw: JsonObject;
  p: Problems;
  config: ProjectConfig;
  root: boolean;
  partial: boolean;
}

const PM = "project-management";

/** A name template (`branch` or `workspace`) of `project-management`, with its placeholder problems reported. */
function pmTemplate(p: Problems, pm: JsonObject, key: string, placeholders: readonly string[]): string | undefined {
  const value = p.string(pm, key, PM, false);

  if (value) for (const problem of templateProblems(value, placeholders, true)) p.add(`${PM}.${key}`, problem);

  return value;
}

/** `project-management.branch-types`: item type to branch type; undefined when unset or not a mapping. */
function parseBranchTypes(p: Problems, pm: JsonObject): Record<string, string> | undefined {
  const types = pm["branch-types"];

  if (isAbsent(types)) return undefined;

  if (!isRecord(types)) {
    p.add(`${PM}.branch-types`, "expected a mapping of item type to branch type");

    return undefined;
  }

  const branchTypes: Record<string, string> = {};

  for (const type of Object.keys(types)) {
    const value = p.string(types, type, `${PM}.branch-types`, true);

    if (value) branchTypes[type] = value;
  }

  return branchTypes;
}

/** The optional keys of `project-management` that are set (`worklist-jql` may be empty; the rest must be non-empty). */
function parsePmOptional(p: Problems, pm: JsonObject): Partial<ProjectManagement> {
  const url = p.string(pm, "url", PM, false);
  const techDebt = p.string(pm, "tech-debt", PM, false);
  const branch = pmTemplate(p, pm, "branch", BRANCH_PLACEHOLDERS);
  const workspace = pmTemplate(p, pm, "workspace", WORKSPACE_PLACEHOLDERS);
  const issueType = p.string(pm, "issue-type", PM, false);
  const worklistJql = pm["worklist-jql"] === "" ? "" : p.string(pm, "worklist-jql", PM, false);
  const worklistScope = p.oneOf(p.string(pm, "worklist-scope", PM, false), WORKLIST_SCOPES, `${PM}.worklist-scope`);
  const worklistProject = p.string(pm, "worklist-project", PM, false);

  if (worklistProject && !/^(?:[\w.-]+\/)?\d+$/.test(worklistProject)) p.add(`${PM}.worklist-project`, "expected <owner>/<number> or a project number, e.g. DavidDudson/2");
  const worklistStatuses = p.stringList(pm, "worklist-statuses", PM);
  const branchTypes = parseBranchTypes(p, pm);
  const set = { url, techDebt, branch, workspace, branchTypes, issueType, worklistJql, worklistScope, worklistProject, worklistStatuses };
  const out: Partial<ProjectManagement> = {};

  for (const [key, value] of Object.entries(set)) {
    if (key === "worklistJql" ? value !== undefined : Boolean(value)) Object.assign(out, { [key]: value });
  }

  return out;
}

function readProjectManagement({ raw, p, config }: ConfigCtx): void {
  const pm = mapping(p, raw[PM], PM, "expected a mapping with name and project", PM_KEYS);

  if (!pm) return;
  const name = p.oneOf(p.string(pm, "name", PM, true), PM_NAMES, `${PM}.name`);
  const project = p.string(pm, "project", PM, true);
  const optional = parsePmOptional(p, pm);

  if (name && project) config.projectManagement = { name, project, ...optional };
}

function readBoard({ raw, p, config }: ConfigCtx): void {
  const board = mapping(p, raw.board, "board", "expected a mapping with columns", BOARD_KEYS);
  const columns = board?.columns;

  if (isAbsent(columns)) return;

  if (!isRecord(columns)) {
    p.add("board.columns", `expected a mapping of column name to ${WORK_STATUSES.join(", ")}`);

    return;
  }

  for (const name of Object.keys(columns)) {
    const status = p.oneOf(p.string(columns, name, "board.columns", true), WORK_STATUSES, `board.columns.${name}`);

    if (status) config.boardColumns[name.trim().toLowerCase()] = status;
  }
}

function readApps({ raw, p, config }: ConfigCtx): void {
  const apps = raw.apps;

  if (isAbsent(apps)) return;

  if (!Array.isArray(apps)) {
    p.add("apps", "expected a list");

    return;
  }

  const seen = new Set<string>();
  apps.forEach((entry, i) => {
    const path = `apps[${i}]`;

    if (!isRecord(entry)) return p.add(path, "expected a mapping");
    const before = p.list.length;
    const app = validateApp(entry, path, p);

    if (app && seen.has(app.id)) p.add(`${path}.id`, `duplicate app id '${app.id}'`);

    if (app) seen.add(app.id);

    if (app && p.list.length === before) config.apps.push(app);
  });
}

/** `hooks.<name>`: a command or a list of commands; undefined when unset or unusable. */
function hookCommands(p: Problems, hooks: JsonObject, name: string): string[] | undefined {
  const value = hooks[name];

  if (isAbsent(value)) return undefined;
  const list = isString(value) ? (value ? [value] : undefined) : p.stringList(hooks, name, "hooks");

  if (list === undefined && isString(value)) p.add(`hooks.${name}`, "expected a non-empty string");

  return list;
}

function readHooks({ raw, p, config, root }: ConfigCtx): void {
  const hooks = raw.hooks;

  if (isAbsent(hooks)) return;

  if (!root) {
    p.add("hooks", ROOT_ONLY);

    return;
  }

  if (!isRecord(hooks)) {
    p.add("hooks", "expected a mapping of hook name to a command or a list of commands");

    return;
  }

  p.unknownKeys(hooks, HOOK_NAMES, "hooks");
  const out: Hooks = {};

  for (const name of HOOK_NAMES) {
    const list = hookCommands(p, hooks, name);

    if (list?.length) out[name] = list;
  }

  if (Object.keys(out).length) config.hooks = out;
}

/**
 * A root-only block of a layer: its value, or undefined when it is unset. In a repo file any value (even `null`, which would
 * drop a root layer's block in the overlay) is refused with `why`.
 */
function rootOnly({ raw, p, root }: ConfigCtx, key: string, why: string): Json | undefined {
  const value = raw[key];

  if (!root && value !== undefined) {
    p.add(key, why);

    return undefined;
  }

  return isAbsent(value) ? undefined : value;
}

function readCheckScope(c: ConfigCtx): void {
  const { p, config } = c;
  const block = mapping(p, rootOnly(c, "check-scope", "only allowed in the root config.yml, so a checked-out branch can't loosen it"), "check-scope", `expected a mapping with ${CHECK_SCOPE_KEYS.join(", ")}`, CHECK_SCOPE_KEYS);

  if (!block) return;
  // YAML reads a bare `off` as false
  const mode = block.mode === false ? CheckScopeMode.Off : p.oneOf(p.string(block, "mode", "check-scope", false), CHECK_SCOPE_MODES, "check-scope.mode");
  const maxProjects = p.positiveInt(block, "max-projects", "check-scope");

  config.checkScope = { mode: mode ?? config.checkScope.mode, maxProjects: maxProjects ?? config.checkScope.maxProjects };
}

function readCheckChanged({ raw, p, config }: ConfigCtx): void {
  const block = mapping(p, raw["check-changed"], "check-changed", `expected a mapping with ${CHECK_CHANGED_KEYS.join(", ")}`, CHECK_CHANGED_KEYS);

  if (!block) return;
  const split = p.bool(block, "split", "check-changed");
  const testArgs = p.stringList(block, "test-args", "check-changed");

  config.checkChanged = { split: split ?? config.checkChanged.split, testArgs: testArgs ?? config.checkChanged.testArgs };
}

// root-only like check-scope: a branch must not switch off the gate that judges its own tests
function readCheckAssertions(c: ConfigCtx): void {
  const { p, config } = c;
  const block = mapping(p, rootOnly(c, "check-assertions", "only allowed in the root config.yml, so a checked-out branch can't loosen it"), "check-assertions", `expected a mapping with ${CHECK_ASSERTIONS_KEYS.join(", ")}`, CHECK_ASSERTIONS_KEYS);

  if (!block) return;
  // YAML reads a bare `off` as false
  const mode = block.mode === false ? GateMode.Off : p.oneOf(p.string(block, "mode", "check-assertions", false), CHECK_ASSERTIONS_MODES, "check-assertions.mode");
  const helpers = p.stringList(block, "helpers", "check-assertions");

  config.checkAssertions = { mode: mode ?? config.checkAssertions.mode, helpers: helpers ?? config.checkAssertions.helpers };
}

function readDiff(c: ConfigCtx): void {
  const { p, config } = c;
  const block = mapping(p, rootOnly(c, "diff", "only allowed in the root config.yml, so a checked-out branch can't hide its own files from a reviewer"), "diff", `expected a mapping with ${DIFF_KEYS.join(", ")}`, DIFF_KEYS);

  if (!block) return;
  config.diff.generated = p.stringList(block, "generated", "diff") ?? [];
  config.diff.context = p.positiveInt(block, "context", "diff") ?? config.diff.context;
  config.diff.relaxedContext = p.positiveInt(block, "relaxed-context", "diff") ?? config.diff.relaxedContext;
}

function readAgent({ raw, p, config }: ConfigCtx): void {
  const block = mapping(p, raw.agent, "agent", `expected a mapping with ${AGENT_SETTING_KEYS.join(", ")}`, AGENT_SETTING_KEYS);
  const zeroComments = block?.["zero-comments"];

  if (isAbsent(zeroComments)) return;

  if (isBoolean(zeroComments)) config.agent.zeroComments = zeroComments;
  else p.add("agent.zero-comments", "expected true or false");
}

function readCheckInputs({ raw, p, config }: ConfigCtx): void {
  const checkInputs = raw["check-inputs"];

  if (isAbsent(checkInputs)) return;

  if (!isRecord(checkInputs)) {
    p.add("check-inputs", "expected a mapping of check command to a list of globs");

    return;
  }

  for (const command of Object.keys(checkInputs)) {
    const globs = p.stringList(checkInputs, command, "check-inputs");

    if (globs && globs.length === 0) p.add(`check-inputs.${command}`, "expected at least one glob");
    else if (globs) config.checkInputs[command] = globs;
  }
}

function readMcpServers({ raw, p, config, root }: ConfigCtx): void {
  if (isAbsent(raw["mcp-servers"])) return;

  if (root) config.mcpServers = p.stringList(raw, "mcp-servers", "") ?? [];
  else p.add("mcp-servers", ROOT_ONLY);
}

/** A button id must be a safe name and unique among the buttons so far. */
function claimButtonId(p: Problems, seen: Set<string>, id: string | undefined, at: string): void {
  if (id === undefined) return;
  checkAppId(p, id, `${at}.id`);

  if (seen.has(id)) p.add(`${at}.id`, `duplicate button id '${id}'`);
  seen.add(id);
}

/** One `buttons` entry, or undefined when it is not usable (a problem is recorded for it). */
function parseButton(p: Problems, entry: Json, at: string, seen: Set<string>, partial: boolean): ButtonSpec | undefined {
  if (!isRecord(entry)) {
    p.add(at, "expected a mapping");

    return undefined;
  }

  p.unknownKeys(entry, BUTTON_KEYS, at);
  const id = p.string(entry, "id", at, true);
  claimButtonId(p, seen, id, at);
  const label = p.string(entry, "label", at, true);
  const status = p.string(entry, "status", at, false);
  const runCmd = p.string(entry, "run", at, false);
  const url = p.string(entry, "url", at, false);

  if (runCmd && url) p.add(at, "set run or url, not both");

  if (!runCmd && !url && !status && !partial) p.add(at, "set run, url or status");
  const side = p.oneOf(p.string(entry, "side", at, false), ["left", "right"] as const, `${at}.side`) ?? "right";

  if (!id || !label) return undefined;

  const button: ButtonSpec = { id, label, side };

  if (status) button.status = status;

  if (runCmd) button.run = runCmd;

  if (url) button.url = url;

  return button;
}

function readButtons({ raw, p, config, root, partial }: ConfigCtx): void {
  const buttons = raw.buttons;

  if (isAbsent(buttons)) return;

  if (!root) {
    p.add("buttons", ROOT_ONLY);

    return;
  }

  if (!Array.isArray(buttons)) {
    p.add("buttons", "expected a list");

    return;
  }

  const seen = new Set<string>();

  buttons.forEach((entry, i) => {
    const button = parseButton(p, entry, `buttons[${i}]`, seen, partial);

    if (button) config.buttons.push(button);
  });
}

function readCommands({ raw, p, config }: ConfigCtx): void {
  const block = mapping(p, raw.commands, "commands", "expected a mapping of command name to shell command", COMMAND_NAMES);

  if (!block) return;

  for (const name of COMMAND_NAMES) {
    const command = p.string(block, name, "commands", false);

    if (command) config.commands[name] = command;
  }
}

function readReview({ raw, p, config }: ConfigCtx): void {
  const review = mapping(p, raw.review, "review", "expected a mapping", REVIEW_KEYS);

  if (!review) return;
  const personas = p.stringList(review, "personas", "review");

  if (personas) config.review.personas = personas;
  config.review.exclude = p.stringList(review, "exclude", "review") ?? [];
  config.review.localDir = p.string(review, "local-dir", "review", false) ?? DEFAULT_PERSONA_DIR;
  config.review.shipPr = boolOr(p, review, "ship-pr", "review.ship-pr", true);
  config.review.maxParallel = p.positiveInt(review, "max-parallel", "review", HARNESS_SUBAGENT_CAP) ?? 0;
  config.review.record = boolOr(p, review, "record", "review.record", true);
  config.review.coderabbit = parseCodeRabbit(p, review.coderabbit);
}

function readCi(c: ConfigCtx): void {
  const { p, config } = c;
  const block = mapping(p, rootOnly(c, "ci", "only allowed in the root config.yml, so a checked-out branch can't exempt its own failing checks"), "ci", "expected a mapping with gates", CI_KEYS);

  if (!block) return;
  config.ci.gates = p.stringList(block, "gates", "ci") ?? [];

  for (const gate of config.ci.gates) {
    try {
      new RegExp(gate, "i");
    } catch {
      p.add("ci.gates", `'${gate}' is not a valid regular expression`);
    }
  }
}

function readLoop({ raw, p, config }: ConfigCtx): void {
  const loop = mapping(p, raw.loop, "loop", "expected a mapping with pr, approve", ["pr", "approve"]);

  if (!loop) return;
  const approve = loop.approve;

  if (isAbsent(approve)) config.loop.approve = "ask";
  else if (!isString(approve) || !isLoopApprove(approve)) p.add("loop.approve", `expected ${LOOP_APPROVE.join(" or ")}`);
  else config.loop.approve = approve;
  config.loop.pr = boolOr(p, loop, "pr", "loop.pr", true);
}

function readBranch({ raw, p, config }: ConfigCtx): void {
  const block = mapping(p, raw.branch, "branch", "expected a mapping with unique", ["unique"]);

  if (!block) return;
  const unique = block.unique;

  if (isAbsent(unique)) config.branch.unique = "collision";
  else if (!isString(unique) || !isUniqueMode(unique)) p.add("branch.unique", `expected ${UNIQUE_MODES.join(", ")}`);
  else config.branch.unique = unique;
}

function readIcebox({ raw, p, config }: ConfigCtx): void {
  const block = mapping(p, raw.icebox, "icebox", "expected a mapping with prune, idle-days", ICEBOX_KEYS);

  if (!block) return;
  const prune = p.stringList(block, "prune", "icebox") ?? [];

  for (const path of prune) {
    if (!isPrunablePath(path)) p.add("icebox.prune", `'${path}' must be a path inside the repo, such as node_modules or target`);
  }

  config.icebox.prune = prune;
  const idleDays = p.positiveInt(block, "idle-days", "icebox");

  if (idleDays !== undefined) config.icebox.idleDays = idleDays;
}

function readBrowser({ raw, p, config }: ConfigCtx): void {
  const block = mapping(p, raw.browser, "browser", "expected a mapping with mode, idle-close-minutes, profile", BROWSER_KEYS);

  if (!block) return;
  const mode = block.mode === false ? "off" : p.oneOf(p.string(block, "mode", "browser", false), BROWSER_MODES, "browser.mode");
  const profile = p.oneOf(p.string(block, "profile", "browser", false), BROWSER_PROFILES, "browser.profile");
  const idle = p.wholeInt(block, "idle-close-minutes", "browser");

  if (mode) config.browser.mode = mode;

  if (profile) config.browser.profile = profile;

  if (idle !== undefined) config.browser.idleCloseMinutes = idle;
}

function readPreCommit({ raw, p, config }: ConfigCtx): void {
  const block = mapping(p, raw["pre-commit"], "pre-commit", "expected a mapping with skip, run", PRE_COMMIT_KEYS);

  if (!block) return;
  const skip = block.skip;

  if (!isAbsent(skip) && !isBoolean(skip)) {
    p.add("pre-commit.skip", `expected true or false (got ${JSON.stringify(skip)})`);
  }

  const run = p.string(block, "run", "pre-commit", false);
  const skips = isBoolean(skip) ? skip : true;
  config.preCommit = run === undefined ? { skip: skips } : { skip: skips, run };
}

function readIde({ raw, p, config }: ConfigCtx): void {
  const ide = parseIde(p, raw.ide);

  if (ide) config.ide = ide;
}

function readShell({ raw, p, config }: ConfigCtx): void {
  const shell = raw.shell;

  if (isAbsent(shell)) return;

  if (isString(shell)) {
    if (shell === "") p.add("shell", "expected a non-empty string or a mapping");
    else config.shell = { enter: shell, key: [] };

    return;
  }

  if (!isRecord(shell)) {
    p.add("shell", "expected a command prefix or a mapping with enter, env, key");

    return;
  }

  p.unknownKeys(shell, SHELL_KEYS, "shell");
  const enter = p.string(shell, "enter", "shell", true);
  const env = p.string(shell, "env", "shell", false);
  const key = p.stringList(shell, "key", "shell") ?? [];

  if (key.length && !env) p.add("shell.key", "needs shell.env: the key only invalidates a cached env");

  if (!enter) return;
  const spec: ShellSpec = { enter, key };

  if (env) spec.env = env;
  config.shell = spec;
}

/** Where a `check-queue` number applies: every layer, or the root only (`read` still checks it in other layers; `skip` ignores it there). */
type QueueScope = "any" | "read" | "skip";

type QueueNumberSpec = readonly [key: string, field: keyof CheckQueue, whole: boolean, max: number | undefined, scope: QueueScope];

/** The numeric `check-queue` keys in the order they are read. Root-only ones are read (and checked) in every layer but only kept from the root. */
const QUEUE_NUMBERS: readonly QueueNumberSpec[] = [
  ["max-load-percent", "maxLoadPercent", false, undefined, "any"],
  ["max-cpu-percent", "maxCpuPercent", false, undefined, "any"],
  ["max-parallel", "maxParallel", false, undefined, "any"],
  ["timeout-seconds", "timeoutSeconds", false, undefined, "read"],
  ["threads", "threads", true, undefined, "read"],
  ["heavy-max-parallel", "heavyMaxParallel", true, undefined, "skip"],
  ["heavy-threads", "heavyThreads", true, undefined, "skip"],
  ["heavy-memory-mb", "heavyMemoryMb", true, undefined, "skip"],
  ["heavy-timeout-seconds", "heavyTimeoutSeconds", false, 3600, "skip"],
  ["timeout-headroom", "timeoutHeadroom", true, undefined, "skip"],
  ["max-timeout-seconds", "maxTimeoutSeconds", false, 3600, "skip"],
  ["stall-seconds", "stallSeconds", false, undefined, "any"],
  ["wait-seconds", "waitSeconds", false, undefined, "any"],
  ["skip-queue-seconds", "skipQueueSeconds", true, undefined, "any"],
];

/** Merge `patch` into the config's check queue. */
function mergeQueue(config: ProjectConfig, patch: Partial<CheckQueue>): void {
  config.checkQueue = { ...config.checkQueue, ...patch };
}

/** The numeric `check-queue` keys, set where one is given. */
function readQueueNumbers(p: Problems, queue: JsonObject, config: ProjectConfig, root: boolean): void {
  for (const [key, field, whole, max, scope] of QUEUE_NUMBERS) {
    if (scope === "skip" && !root) continue;
    const value = whole ? p.wholeInt(queue, key, "check-queue") : p.positiveInt(queue, key, "check-queue", max);

    if (value !== undefined && (root || scope === "any")) mergeQueue(config, { [field]: value });
  }
}

/** The non-numeric `check-queue` keys. `timeout-rules` is root-only. */
function readQueueRules(p: Problems, queue: JsonObject, config: ProjectConfig, root: boolean): void {
  const timeoutRules = root ? parseTimeoutRules(p, queue) : undefined;
  const reuseRef = p.bool(queue, "reuse-ref-checks", "check-queue");
  const binDirs = p.stringList(queue, "bin-dirs", "check-queue");
  const priority = p.string(queue, "priority", "check-queue", false);
  const priorityRules = parsePriorityRules(p, queue);

  if (timeoutRules) mergeQueue(config, { timeoutRules });

  if (reuseRef !== undefined) mergeQueue(config, { reuseRefChecks: reuseRef });

  if (binDirs) mergeQueue(config, { binDirs });

  if (priority) mergeQueue(config, { priority });

  if (priorityRules) mergeQueue(config, { priorityRules });
}

function readCheckQueue({ raw, p, config, root }: ConfigCtx): void {
  const queue = mapping(p, raw["check-queue"], "check-queue", `expected a mapping with ${CHECK_QUEUE_KEYS.join(", ")}`, CHECK_QUEUE_KEYS);

  if (!queue) return;
  readQueueNumbers(p, queue, config, root);
  readQueueRules(p, queue, config, root);
}

/** The top-level keys of a layer, in the order they are validated. */
const CONFIG_SECTIONS: readonly ((c: ConfigCtx) => void)[] = [
  readProjectManagement,
  readBoard,
  readApps,
  readHooks,
  readCheckScope,
  readCheckChanged,
  readCheckAssertions,
  readDiff,
  readAgent,
  readCheckInputs,
  readMcpServers,
  readButtons,
  readCommands,
  readReview,
  readCi,
  readLoop,
  readBranch,
  readIcebox,
  readBrowser,
  readPreCommit,
  readIde,
  readShell,
  readCheckQueue,
];

/** Unknown keys (extension keys are kept) and the config version. */
function readTopLevel({ raw, p, config }: ConfigCtx): void {
  p.unknownKeys(raw, TOP_KEYS, "", true);
  const extensions = Object.entries(raw).filter(([key]) => isExtensionKey(key));

  if (extensions.length) config.extensions = Object.fromEntries(extensions);
  checkVersion(p, raw);
}

/**
 * Validate parsed YAML. Throws one error naming `file` and every offending key. With `partial`, `raw` is
 * one layer of a merged config, so a missing required key is not an error. With `root`, the root-only keys
 * (`hooks`, `buttons`, `mcp-servers`) are allowed, and `check-queue.timeout-seconds` is read rather than ignored.
 */
export function validateConfig(raw: Json | undefined, file = CONFIG_FILE, { partial = false, root = false } = {}): ProjectConfig {
  if (raw === null || raw === undefined) return defaultConfig();
  const p = new Problems(partial);
  const config = defaultConfig();

  if (!isRecord(raw)) fail(`${file}: expected a mapping at the top level`);

  const ctx: ConfigCtx = { raw, p, config, root, partial };
  readTopLevel(ctx);

  for (const section of CONFIG_SECTIONS) section(ctx);

  if (p.list.length) fail(`${file}:\n${p.list.map((line) => `  ${line}`).join("\n")}`);

  return config;
}

const IDE_KEYS = ["name", "link", "github"];

/** `ide`: an ide name, or `{ name, link?, github? }`; undefined when unset or invalid. */
function parseIde(p: Problems, raw: Json | undefined): IdeConfig | undefined {
  if (raw === undefined || raw === null) {
    return undefined;
  }

  if (isString(raw)) {
    const name = p.oneOf(raw, IDES, "ide");

    return name && defaultIde(name);
  }

  if (!isRecord(raw)) {
    p.add("ide", `expected one of ${IDES.join(", ")}, or a mapping with ${IDE_KEYS.join(", ")}`);

    return undefined;
  }

  p.unknownKeys(raw, IDE_KEYS, "ide");
  const name = p.oneOf(p.string(raw, "name", "ide", true), IDES, "ide.name");
  const link = p.string(raw, "link", "ide", false);

  if (link !== undefined) {
    linkTemplateProblems(link).forEach((problem) => p.add("ide.link", problem));
  }

  if (raw.github !== undefined && !isBoolean(raw.github)) {
    p.add("ide.github", "expected true or false");
  }

  if (!name) {
    return undefined;
  }

  const github = raw.github !== false;

  return link === undefined ? { ...defaultIde(name), github } : { name, link, github };
}

/** A regex pattern, reported when it does not compile. */
const pattern = (p: Problems, obj: JsonObject, key: string, at: string): string | undefined => {
  const source = p.string(obj, key, at, false);

  if (source === undefined) return undefined;

  try {
    new RegExp(source);

    return source;
  } catch (e) {
    p.add(`${at}.${key}`, `not a valid regex: ${errorMessage(e)}`);

    return undefined;
  }
};

const TIMEOUT_RULE_KEYS = ["match", "seconds"];

/** `check-queue.timeout-rules`, or undefined when unset. */
function parseTimeoutRules(p: Problems, checkQueue: JsonObject): TimeoutRule[] | undefined {
  const rules = checkQueue["timeout-rules"];

  if (rules === undefined || rules === null) return undefined;

  if (!Array.isArray(rules)) {
    p.add("check-queue.timeout-rules", "expected a list of { match, seconds }");

    return undefined;
  }

  return rules.flatMap((rule, i): TimeoutRule[] => {
    const at = `check-queue.timeout-rules[${i}]`;

    if (!isRecord(rule)) {
      p.add(at, "expected a mapping with match and seconds");

      return [];
    }

    p.unknownKeys(rule, TIMEOUT_RULE_KEYS, at);
    const match = p.string(rule, "match", at, true);
    const seconds = p.positiveInt(rule, "seconds", at, 3600);

    if (seconds === undefined) p.add(at, "needs seconds");

    return match && seconds !== undefined ? [{ match, seconds }] : [];
  });
}

/** `check-queue.priority-rules`, or undefined when unset. Class names are checked against the classes in `checkClassNames`. */
function parsePriorityRules(p: Problems, checkQueue: JsonObject): PriorityRule[] | undefined {
  const rules = checkQueue["priority-rules"];

  if (rules === undefined || rules === null) return undefined;

  if (!Array.isArray(rules)) {
    p.add("check-queue.priority-rules", "expected a list of { priority, branch?, item?, type?, label? }");

    return undefined;
  }

  return rules.flatMap((rule, i): PriorityRule[] => {
    const at = `check-queue.priority-rules[${i}]`;

    if (!isRecord(rule)) {
      p.add(at, "expected a mapping with priority and one of branch, item, type, label");

      return [];
    }

    p.unknownKeys(rule, PRIORITY_RULE_KEYS, at);
    const priority = p.string(rule, "priority", at, true);
    const branch = pattern(p, rule, "branch", at);
    const item = pattern(p, rule, "item", at);
    const type = pattern(p, rule, "type", at);
    const label = pattern(p, rule, "label", at);

    if ([branch, item, type, label].every((v) => v === undefined)) {
      p.add(at, "needs branch, item, type or label: a rule with none matches every claim (use check-queue.priority for that)");
    }

    if (!priority) return [];
    const parsed: PriorityRule = { priority };

    if (branch !== undefined) parsed.branch = branch;

    if (item !== undefined) parsed.item = item;

    if (type !== undefined) {
      parsed.type = type;
    }

    if (label !== undefined) {
      parsed.label = label;
    }

    return [parsed];
  });
}

/** The class names `queue` uses that `classes` does not list; each falls back to the default class. */
export function checkClassNames(queue: Pick<CheckQueue, "priority" | "priorityRules">, classes: readonly PriorityClass[]): string[] {
  const names = new Set(classes.map((c) => c.name));
  const known = `priority-classes in the root config.yml lists ${classes.map((c) => c.name).join(", ")}`;
  const fallback = queue.priority !== undefined && !names.has(queue.priority) ? [`check-queue.priority: unknown class "${queue.priority}" (${known})`] : [];
  const rules = queue.priorityRules.flatMap((r, i) => (names.has(r.priority) ? [] : [`check-queue.priority-rules[${i}].priority: unknown class "${r.priority}" (${known})`]));

  return [...fallback, ...rules];
}

/** `priority-classes[i].nice`: a whole number in the workspace range, or undefined (a problem is recorded for any other value). */
function classNice(p: Problems, entry: JsonObject, at: string): number | undefined {
  const nice = entry.nice;
  const niceOk = isNumber(nice) && Number.isInteger(nice) && nice >= MIN_WORKSPACE_NICE && nice <= MAX_NICE;

  if (nice !== undefined && !niceOk) {
    p.add(`${at}.nice`, `expected a whole number from ${MIN_WORKSPACE_NICE} to ${MAX_NICE} (0 belongs to the multiplexer and the sidebars), got ${JSON.stringify(nice)}`);
  }

  return niceOk ? nice : undefined;
}

/** One `priority-classes` entry, or undefined when it is not usable (a problem is recorded for it). */
function parsePriorityClass(p: Problems, entry: Json, at: string): PriorityClass | undefined {
  if (!isRecord(entry)) {
    p.add(at, "expected a mapping with name and icon");

    return undefined;
  }

  p.unknownKeys(entry, ["name", "icon", "default", "nice", "background"], at);
  const name = p.string(entry, "name", at, true);
  const icon = p.string(entry, "icon", at, true);
  expectBool(p, entry, "default", at);
  expectBool(p, entry, "background", at);
  const nice = classNice(p, entry, at);

  if (!name || !icon) return undefined;

  const cls: PriorityClass = { name, icon };

  if (entry.default === true) cls.default = true;

  if (nice !== undefined) cls.nice = nice;

  if (entry.background === true) cls.background = true;

  return cls;
}

/** The root `priority-classes`: a list of `{ name, icon, default?, nice?, background? }`, highest first. */
function parseClasses(p: Problems, raw: JsonObject): PriorityClass[] | undefined {
  const list = raw["priority-classes"];

  if (list === undefined || list === null) return undefined;

  if (!Array.isArray(list) || list.length === 0) {
    p.add("priority-classes", "expected a non-empty list of { name, icon, default? }, highest first");

    return undefined;
  }

  const classes = list.flatMap((entry, i): PriorityClass[] => {
    const cls = parsePriorityClass(p, entry, `priority-classes[${i}]`);

    return cls ? [cls] : [];
  });

  const names = classes.map((c) => c.name);
  names.filter((n, i) => names.indexOf(n) !== i).forEach((n) => p.add("priority-classes", `"${n}" is listed twice`));

  if (classes.filter((c) => c.default).length > 1) p.add("priority-classes", "only one class can be the default");

  return classes;
}

/** Parse YAML text, naming `file` when it is not valid YAML. */
export function parseYaml(text: string, file: string): Json {
  try {
    // SAFETY: a YAML document parses to plain scalars, arrays and mappings, which is what `Json` describes.
    return Bun.YAML.parse(text) as Json;
  } catch (e) {
    fail(`${file}: invalid YAML: ${errorMessage(e)}`);
  }
}

/** Parse YAML text and validate it as a whole config, with no root layers. */
export function parseConfig(text: string, file = CONFIG_FILE): ProjectConfig {
  return validateConfig(parseYaml(text, file), file);
}

const configPath = (repoDir: string) => join(repoDir, CONFIG_FILE);

/** The root config, `<root>/config.yml`: settings that live outside the repos. */
const ROOT_CONFIG_FILE = "config.yml";
export const rootConfigPath = () => join(root(), ROOT_CONFIG_FILE);
const ROOT_KEYS = ["version", "defaults", "owners", "repos", "skill-extensions", "persona-dirs", "guard", "github-orgs", "priority-classes", "agent", "agent-rules", "agent-launch", "cpu-priority", "reap", "agent-gate", "mods-dir", "bundled-mods", "tmux-conf", "prices", "perf", "timeouts", "watch", "review-env", "reclaim", "gh-bulk", "native-tools", "request", "logs", "working-hours", "check-wake", "decorators", "bindings", "pty", "checkq", "life", "lsp", "gui-views"];

const AGENT_GATE_KEYS = ["max-running", "max-cpu-percent", "wait-seconds"];

/** How many subagents may run at once on this machine, and how busy the CPU may be, before a new one waits. */
export interface AgentGate {
  /** false: every subagent starts at once. */
  enabled: boolean;
  /** Subagents running across every workspace. */
  maxRunning: number;
  maxCpuPercent: number;
  /** How long a subagent waits for room before it is refused. */
  waitSeconds: number;
}

export const defaultAgentGate = (): AgentGate => ({ enabled: true, maxRunning: 6, maxCpuPercent: 85, waitSeconds: 600 });

const CHECK_WAKE_KEYS = ["agent-wait-seconds", "icebox-after-minutes"];

export interface CheckWakeConfig {
  enabled: boolean;
  agentWaitSeconds: number;
  iceboxAfterMinutes: number;
}

export const defaultCheckWake = (): CheckWakeConfig => ({ enabled: true, agentWaitSeconds: 30, iceboxAfterMinutes: 10 });

const PRICE_KEYS = ["input", "output", "cache-write-5m", "cache-write-1h", "cache-read"];
const TIMEOUT_KEYS = ["pass-seconds", "job-seconds", "refresh-seconds", "gh-seconds", "git-seconds", "query-seconds"];

/** `timeouts` (root-only): the longest a periodic child, a `gh` call, a `git` call or a quick local query may run before its process group is killed. */
function parseTimeouts(p: Problems, raw: Json | undefined): TimeoutSeconds {
  const d = DEFAULT_TIMEOUT_SECONDS;

  if (raw === undefined || raw === null) return d;

  if (!isRecord(raw)) {
    p.add("timeouts", `expected a mapping with ${TIMEOUT_KEYS.join(", ")}`);

    return d;
  }

  p.unknownKeys(raw, TIMEOUT_KEYS, "timeouts");
  const at = (kind: TimeoutKind) => p.positiveInt(raw, `${kind}-seconds`, "timeouts", 3600) ?? d[kind];

  return { pass: at("pass"), job: at("job"), refresh: at("refresh"), gh: at("gh"), git: at("git"), query: at("query") };
}

const LOGS_KEYS = ["level", "max-size", "max-files", "max-total", "max-age"];

function parseLogs(p: Problems, raw: Json | undefined): LogConfig {
  const out = defaultLogConfig();

  if (raw === undefined || raw === null) return out;

  if (!isRecord(raw)) {
    p.add("logs", `expected a mapping with ${LOGS_KEYS.join(", ")}`);

    return out;
  }

  p.unknownKeys(raw, LOGS_KEYS, "logs");

  if (raw.level !== undefined) {
    if (isLogLevel(raw.level)) out.level = raw.level;
    else p.add("logs.level", `expected one of ${LOG_LEVELS.join(", ")}`);
  }

  const size = (key: string, set: (n: number) => void, parse: (v: Json | undefined) => number | undefined, hint: string) => {
    if (raw[key] === undefined) return;
    const n = parse(raw[key]);

    if (n === undefined) p.add(`logs.${key}`, `expected ${hint}`);
    else set(n);
  };

  size("max-size", (n) => (out.maxSize = n), parseBytes, "a size such as 5MB");
  size("max-total", (n) => (out.maxTotal = n), parseBytes, "a size such as 200MB");
  size("max-age", (n) => (out.maxAge = n), parseAge, "an age such as 14d");
  size("max-files", (n) => (out.maxFiles = n), parseCount, "a whole number of files, at least 1");

  return out;
}

const PERF_KEYS = ["idle-days", "live-export", "usage-interval-seconds"];
const PTY_KEYS = ["scrollback-kib"];

/** The PTY host daemon's settings from the root `config.yml`; `ptyd` reads them. */
interface PtyConfig {
  /** Scrollback each hosted session keeps, in KiB. */
  scrollbackKib?: number;
}

/** The `@perf` tab's settings from the root `config.yml`. */
interface PerfConfig {
  /** A claim with no turn in this many days is listed as an icebox candidate. */
  idleDays: number;
  /** Whether `overbridge serve` keeps the stats export current. */
  liveExport: boolean;
  /** Seconds between the usage samples kept for the Stats usage and machine views (the server samples every 10 s, so less is the same). */
  usageIntervalSeconds: number;
}

const DEFAULT_IDLE_DAYS = 7;

/** Seconds between usage samples. */
export const DEFAULT_USAGE_INTERVAL_SECONDS = 60;

const WATCH_KEYS = ["enabled", "idle-minutes", "local-review", "local-review-idle-minutes", "bots", "nudge", "nudge-cooldown-minutes", "nudge-max", "nudge-thaw", "draft-hold-hours", "skip-main-red", "conditional-poll", "reconcile-minutes", "webhooks"];

/** The GitHub webhook events the receiver acts on. */
const WEBHOOK_EVENTS = ["pull_request", "pull_request_review", "pull_request_review_comment", "issue_comment", "check_suite", "check_run", "push"] as const;

const WEBHOOK_EVENT_SET = new Set<string>(WEBHOOK_EVENTS);

const DEFAULT_WEBHOOK_PORT = 47821;
const DEFAULT_WEBHOOK_SECRET_ENV = "OVERBRIDGE_WEBHOOK_SECRET";
const DEFAULT_WEBHOOK_MAX_BODY_KB = 256;

/** The opt-in webhook receiver (`watch.webhooks`, root-only). The secret is never in the config: an environment variable or a command that prints it. */
export interface WebhookConfig {
  /** Whether the server listens (on 127.0.0.1 only) for GitHub deliveries. Default false. */
  enabled: boolean;
  /** The loopback port. */
  port: number;
  /** The environment variable holding the shared secret. */
  secretEnv: string;
  /** An argv (no shell) that prints the secret, such as `op read ...`; used when the variable is unset. */
  secretCommand: string[];
  /** A body past this many KiB is refused (413); the reconcile poll covers what it carried. */
  maxBodyKb: number;
  /** Event names acted on; others are acknowledged and ignored. */
  events: string[];
}

const defaultWebhookConfig = (): WebhookConfig => ({ enabled: false, port: DEFAULT_WEBHOOK_PORT, secretEnv: DEFAULT_WEBHOOK_SECRET_ENV, secretCommand: [], maxBodyKb: DEFAULT_WEBHOOK_MAX_BODY_KB, events: [...WEBHOOK_EVENTS] });

/** How overbridge watches a finished workspace's open PR (`watch`, root-only). */
export interface WatchConfig {
  /** Whether finished workspaces with an open PR are watched, removed when idle and brought back on a trigger. */
  enabled: boolean;
  /** A watched workspace whose agent has been at rest this long is removed; its PR stays watched. */
  idleMinutes: number;
  localReview: boolean;
  localReviewIdleMinutes: number;
  /** Bot logins (case-insensitive patterns) whose new review or comment brings the workspace back; a person's account never does. */
  bots: RegExp[];
  /** Whether an idle workspace whose PR has needs (conflict, failing checks, bot threads, behind) is sent a message listing them. */
  nudge: boolean;
  /** Minutes before the same need-set is sent to a workspace again. */
  nudgeCooldownMinutes: number;
  /** Times one need-set is sent before the PR is flagged in @prs instead of nudged again. */
  nudgeMax: number;
  /** Thaw an iceboxed workspace whose PR has needs, so the next tick can nudge it; off, an iceboxed workspace is never touched. */
  nudgeThaw: boolean;
  /** Hours since a draft's last push after which the watch and nudges leave its conflicts, red CI and behind-base alone; 0 never holds. */
  draftHoldHours: number;
  /** Whether a CI failure whose failing checks are all red on the default branch fires no watch trigger. */
  skipMainRed: boolean;
  /** Whether the @prs refresh asks `GET /notifications` (free on a 304) before the one-point GraphQL probe, and skips the probe while it is quiet. */
  conditionalPoll: boolean;
  /** Minutes a quiet notification feed may stand in for the GraphQL probe before one real probe runs anyway (CI state does not always notify). */
  reconcileMinutes: number;
  /** Opt-in webhook receiver: deliveries become targeted invalidations and an immediate watch tick. */
  webhooks: WebhookConfig;
}

const DEFAULT_WATCH_IDLE_MINUTES = 10;
const DEFAULT_LOCAL_REVIEW_IDLE_MINUTES = 30;
const DEFAULT_DRAFT_HOLD_HOURS = 24;
const DEFAULT_NUDGE_COOLDOWN_MINUTES = 30;
const DEFAULT_NUDGE_MAX = 3;
const DEFAULT_RECONCILE_MINUTES = 5;
const DEFAULT_WATCH_BOTS: readonly string[] = ["^coderabbitai$", "^copilot-pull-request-reviewer$", "^claude$"];

export const defaultWatchConfig = (): WatchConfig => ({
  enabled: true,
  idleMinutes: DEFAULT_WATCH_IDLE_MINUTES,
  localReview: true,
  localReviewIdleMinutes: DEFAULT_LOCAL_REVIEW_IDLE_MINUTES,
  bots: DEFAULT_WATCH_BOTS.map((b) => new RegExp(b, "i")),
  nudge: true,
  nudgeCooldownMinutes: DEFAULT_NUDGE_COOLDOWN_MINUTES,
  nudgeMax: DEFAULT_NUDGE_MAX,
  nudgeThaw: false,
  draftHoldHours: DEFAULT_DRAFT_HOLD_HOURS,
  skipMainRed: true,
  conditionalPoll: true,
  reconcileMinutes: DEFAULT_RECONCILE_MINUTES,
  webhooks: defaultWebhookConfig(),
});

/** The root `gh-bulk` block: the server's cache policy for `overbridge gh` and the guard's nudge off per-item `gh` loops. Durations are seconds. */
export interface GhBulkConfig {
  /** false: `overbridge gh` always reads live (one query per call, no cache) and the guard does not nudge. */
  enabled: boolean;
  metaTtlSeconds: number;
  metaStaleSeconds: number;
  stateTtlSeconds: number;
  stateSettledTtlSeconds: number;
  searchTtlSeconds: number;
  missingTtlSeconds: number;
  /** 0: a merged PR, a closed issue or PR stays cached until evicted. */
  immutableTtlSeconds: number;
  lowRemaining: number;
  maxEntries: number;
  /** The guard answers a second per-item `gh issue view`/`pr view`/`pr list` within `windowSeconds` with the bulk command (once per window), and refuses a loop of them. */
  nudge: boolean;
  windowSeconds: number;
}

export const defaultGhBulkConfig = (): GhBulkConfig => ({
  enabled: true,
  metaTtlSeconds: 600,
  metaStaleSeconds: 3600,
  stateTtlSeconds: 20,
  stateSettledTtlSeconds: 120,
  searchTtlSeconds: 120,
  missingTtlSeconds: 60,
  immutableTtlSeconds: 0,
  lowRemaining: 300,
  maxEntries: 5000,
  nudge: true,
  windowSeconds: 120,
});

const GH_BULK_KEYS = ["enabled", "meta-ttl-seconds", "meta-stale-seconds", "state-ttl-seconds", "state-settled-ttl-seconds", "search-ttl-seconds", "missing-ttl-seconds", "immutable-ttl-seconds", "low-remaining", "max-entries", "nudge", "window-seconds"];

type GhBulkNumber = Exclude<keyof GhBulkConfig, "enabled" | "nudge">;

/** The numeric `gh-bulk` keys in the order they are read: a config field, its YAML key and whether it must be above zero. */
const GH_BULK_NUMBERS: readonly (readonly [field: GhBulkNumber, key: string, positive: boolean])[] = [
  ["metaTtlSeconds", "meta-ttl-seconds", true],
  ["metaStaleSeconds", "meta-stale-seconds", false],
  ["stateTtlSeconds", "state-ttl-seconds", false],
  ["stateSettledTtlSeconds", "state-settled-ttl-seconds", false],
  ["searchTtlSeconds", "search-ttl-seconds", false],
  ["missingTtlSeconds", "missing-ttl-seconds", false],
  ["immutableTtlSeconds", "immutable-ttl-seconds", false],
  ["lowRemaining", "low-remaining", false],
  ["maxEntries", "max-entries", true],
  ["windowSeconds", "window-seconds", true],
];

/** `gh-bulk`: false, or a mapping of `GH_BULK_KEYS`; unset keys take the defaults. */
function parseGhBulk(p: Problems, raw: Json | undefined): GhBulkConfig {
  const d = defaultGhBulkConfig();

  if (raw === false) return { ...d, enabled: false, nudge: false };

  if (isAbsent(raw)) return d;

  if (!isRecord(raw)) {
    p.add("gh-bulk", `expected false or a mapping with ${GH_BULK_KEYS.join(", ")}`);

    return d;
  }

  p.unknownKeys(raw, GH_BULK_KEYS, "gh-bulk");

  for (const key of ["enabled", "nudge"]) expectBool(p, raw, key, "gh-bulk");

  const out: GhBulkConfig = { ...d, enabled: raw.enabled !== false, nudge: raw.nudge !== false };

  for (const [field, key, positive] of GH_BULK_NUMBERS) {
    out[field] = (positive ? p.positiveInt(raw, key, "gh-bulk") : p.wholeInt(raw, key, "gh-bulk")) ?? d[field];
  }

  return out;
}

const WATCH_FLAG_KEYS = ["enabled", "nudge", "nudge-thaw", "conditional-poll", "local-review"];

/** `watch.bots`: the sources that compile, case-insensitively; each that does not is a problem. */
function compileBots(p: Problems, bots: string[] | undefined): RegExp[] {
  return (bots ?? []).flatMap((source, i) => {
    try {
      return [new RegExp(source, "i")];
    } catch (e) {
      p.add(`watch.bots[${i}]`, `not a valid regular expression: ${errorMessage(e)}`);

      return [];
    }
  });
}

function parseWatch(p: Problems, raw: Json | undefined): WatchConfig {
  const config = defaultWatchConfig();

  if (isAbsent(raw)) return config;

  if (!isRecord(raw)) {
    p.add("watch", `expected a mapping with ${WATCH_KEYS.join(", ")}`);

    return config;
  }

  p.unknownKeys(raw, WATCH_KEYS, "watch");

  for (const key of WATCH_FLAG_KEYS) expectBool(p, raw, key, "watch");

  const bots = p.stringList(raw, "bots", "watch");
  const compiled = compileBots(p, bots);

  return {
    enabled: raw.enabled !== false,
    idleMinutes: p.positiveInt(raw, "idle-minutes", "watch") ?? DEFAULT_WATCH_IDLE_MINUTES,
    localReview: raw["local-review"] !== false,
    localReviewIdleMinutes: p.positiveInt(raw, "local-review-idle-minutes", "watch") ?? DEFAULT_LOCAL_REVIEW_IDLE_MINUTES,
    bots: bots === undefined ? config.bots : compiled,
    nudge: raw.nudge !== false,
    nudgeCooldownMinutes: p.positiveInt(raw, "nudge-cooldown-minutes", "watch") ?? DEFAULT_NUDGE_COOLDOWN_MINUTES,
    nudgeMax: p.positiveInt(raw, "nudge-max", "watch") ?? DEFAULT_NUDGE_MAX,
    nudgeThaw: raw["nudge-thaw"] === true,
    draftHoldHours: p.wholeInt(raw, "draft-hold-hours", "watch") ?? DEFAULT_DRAFT_HOLD_HOURS,
    skipMainRed: raw["skip-main-red"] !== false,
    conditionalPoll: raw["conditional-poll"] !== false,
    reconcileMinutes: p.positiveInt(raw, "reconcile-minutes", "watch", 1440) ?? DEFAULT_RECONCILE_MINUTES,
    webhooks: parseWebhooks(p, raw.webhooks),
  };
}

const WEBHOOK_KEYS = ["enabled", "port", "secret-env", "secret-command", "max-body-kb", "events"];

const ENV_NAME_RE = /^[A-Za-z_][A-Za-z0-9_]*$/;

/** `watch.webhooks.port`: a whole number from 1024 to 65535, or undefined. */
function webhookPort(p: Problems, raw: JsonObject): number | undefined {
  const port = p.positiveInt(raw, "port", "watch.webhooks", 65535);

  if (port !== undefined && port < 1024) p.add("watch.webhooks.port", "expected a port from 1024 to 65535");

  return port;
}

/** `watch.webhooks.secret-env`: the NAME of an environment variable, or undefined. */
function webhookSecretEnv(p: Problems, raw: JsonObject): string | undefined {
  const env = raw["secret-env"];

  if (env !== undefined && !(isString(env) && ENV_NAME_RE.test(env))) p.add("watch.webhooks.secret-env", "expected the NAME of an environment variable, never the secret itself");

  return isString(env) ? env : undefined;
}

/** `watch.webhooks.events`: the listed events, each of which must be known. */
function webhookEvents(p: Problems, raw: JsonObject): string[] | undefined {
  const events = p.stringList(raw, "events", "watch.webhooks");

  for (const e of events ?? []) {
    if (!WEBHOOK_EVENT_SET.has(e)) p.add("watch.webhooks.events", `unknown event ${e}; expected ${WEBHOOK_EVENTS.join(", ")}`);
  }

  return events;
}

function parseWebhooks(p: Problems, raw: Json | undefined): WebhookConfig {
  const config = defaultWebhookConfig();

  if (isAbsent(raw)) return config;

  if (!isRecord(raw)) {
    p.add("watch.webhooks", `expected a mapping with ${WEBHOOK_KEYS.join(", ")}`);

    return config;
  }

  p.unknownKeys(raw, WEBHOOK_KEYS, "watch.webhooks");
  expectBool(p, raw, "enabled", "watch.webhooks");
  const port = webhookPort(p, raw);
  const env = webhookSecretEnv(p, raw);
  const command = p.stringList(raw, "secret-command", "watch.webhooks");
  const events = webhookEvents(p, raw);

  return {
    enabled: raw.enabled === true,
    port: port !== undefined && port >= 1024 ? port : config.port,
    secretEnv: env ?? config.secretEnv,
    secretCommand: command ?? [],
    maxBodyKb: p.positiveInt(raw, "max-body-kb", "watch.webhooks", 1024) ?? config.maxBodyKb,
    events: events ?? config.events,
  };
}

const REQUEST_KEYS = ["enabled", "allow", "env", "max-pending", "expiry-seconds", "timeout-seconds", "max-per-hour", "output-bytes", "grant-hours", "prompts", "prompt-timeout-seconds"];

/** The request channel (`request`, root-only): what an agent may ask the user to run, and the limits on asking. */
export interface RequestConfig {
  /** False turns the channel off: `overbridge request` refuses every command, an agent's or the user's. */
  enabled: boolean;
  /** Exact argv lists that run with no click (never when the turn is tainted, and never past the hard deny list). */
  allow: string[][];
  /** Variable names let through the scrubbed environment of a request. */
  env: string[];
  /** Pending requests per workspace. */
  maxPending: number;
  /** Seconds before an undecided request expires. */
  expirySeconds: number;
  /** Seconds a request's command may run. */
  timeoutSeconds: number;
  /** Requests per workspace per hour. */
  maxPerHour: number;
  /** Bytes of output kept. */
  outputBytes: number;
  /** Hours a workspace grant lasts. */
  grantHours: number;
  /** Route a workspace agent's permission prompts to the @requests inbox (default off); a prompt nobody answers is declined. */
  prompts: boolean;
  /** Seconds a routed permission prompt waits for an answer before it is declined and the agent carries on with other work. */
  promptTimeoutSeconds: number;
}

export const defaultRequestConfig = (): RequestConfig => ({ enabled: true, allow: [], env: [], maxPending: 3, expirySeconds: 600, timeoutSeconds: 120, maxPerHour: 20, outputBytes: 65_536, grantHours: 12, prompts: false, promptTimeoutSeconds: 300 });

/** `request.allow`: the argv lists that may run with no click; each must be a list of strings that could ever be requested. */
function parseRequestAllow(p: Problems, allowRaw: Json | undefined): string[][] {
  const allow: string[][] = [];

  if (isAbsent(allowRaw)) return allow;

  if (!Array.isArray(allowRaw)) {
    p.add("request.allow", "expected a list of argv lists");

    return allow;
  }

  allowRaw.forEach((entry, i) => {
    if (!Array.isArray(entry) || !entry.every(isString)) return p.add(`request.allow[${i}]`, "expected a list of strings: the exact argv");
    const verdict = programVerdict(entry);

    if (verdict.kind !== "ok") return p.add(`request.allow[${i}]`, `can never be requested: ${verdict.reason}`);
    allow.push(entry);
  });

  return allow;
}

function parseRequest(p: Problems, raw: Json | undefined): RequestConfig {
  const config = defaultRequestConfig();

  if (isAbsent(raw)) return config;

  if (!isRecord(raw)) {
    p.add("request", `expected a mapping with ${REQUEST_KEYS.join(", ")}`);

    return config;
  }

  p.unknownKeys(raw, REQUEST_KEYS, "request");
  const enabled = boolOr(p, raw, "enabled", "request.enabled", config.enabled);
  const prompts = boolOr(p, raw, "prompts", "request.prompts", config.prompts);
  const allow = parseRequestAllow(p, raw.allow);

  return {
    enabled,
    allow,
    env: p.stringList(raw, "env", "request") ?? [],
    maxPending: p.positiveInt(raw, "max-pending", "request", 10) ?? config.maxPending,
    expirySeconds: p.positiveInt(raw, "expiry-seconds", "request", 3600) ?? config.expirySeconds,
    timeoutSeconds: p.positiveInt(raw, "timeout-seconds", "request", 900) ?? config.timeoutSeconds,
    maxPerHour: p.positiveInt(raw, "max-per-hour", "request", 200) ?? config.maxPerHour,
    outputBytes: p.positiveInt(raw, "output-bytes", "request", 1_048_576) ?? config.outputBytes,
    grantHours: p.positiveInt(raw, "grant-hours", "request", 168) ?? config.grantHours,
    prompts,
    promptTimeoutSeconds: p.positiveInt(raw, "prompt-timeout-seconds", "request", 3600) ?? config.promptTimeoutSeconds,
  };
}

const RECLAIM_KEYS = ["enabled", "cpu-percent", "memory-percent", "samples", "grace-seconds", "machine"];
const MACHINE_KEYS = ["enabled", "dry-run", "cpu-limit", "memory-percent", "memory-critical", "swap-rate", "psi-memory", "psi-cpu", "samples", "clear-samples", "cooldown-seconds", "sleep-max-seconds", "pause", "pause-die-seconds", "min-share", "protect"];

/**
 * `reclaim.machine`: the machine-level control loop. When the whole machine (not one workspace) is over a limit for `samples`
 * passes, it climbs a ladder, one step per `cooldown-seconds`: deprioritise the heaviest low-priority workspaces, SIGSTOP their
 * heavy process trees, then kill the worst ones. Everything it stops resumes when the machine has been calm for `clear-samples`
 * passes, and never later than `sleep-max-seconds`.
 */
export interface MachineConfig {
  enabled: boolean;
  /** Decide and log only: nothing is niced, stopped or killed, no agent is told. */
  dryRun: boolean;
  /** Busy share of every core, percent. */
  cpuLimit: number;
  /** Memory in use (total minus available), percent. */
  memoryPercent: number;
  /** Memory in use at which stopping is not enough and the worst tree is killed at once. */
  memoryCritical: number;
  /** Pages swapped in plus out per second that count as thrashing. */
  swapRate: number;
  /** Linux PSI `/proc/pressure/memory` "some" avg10, percent; 0 ignores it. */
  psiMemory: number;
  /** PSI cpu "some" avg10, percent; 0 ignores it. */
  psiCpu: number;
  /** Passes in a row over a limit before the first step. */
  samples: number;
  /** Calm passes in a row before one sleeping workspace is resumed. */
  clearSamples: number;
  /** Seconds between two steps of the ladder. */
  cooldownSeconds: number;
  /** The longest a workspace stays stopped or paused. */
  sleepMaxSeconds: number;
  /** Before stopping a tree, pause the whole workspace (stop its checks and apps, write a handoff, close its tab: iceboxed as `paused`) when it holds nothing unsaved; calm thaws it. */
  pause: boolean;
  /** An idle workspace the loop paused is removed (clean, branch pushed) once it has stayed paused this long; 0 never removes. */
  pauseDieSeconds: number;
  /** A tree under this share of the machine's CPU or memory (percent) is never a victim. */
  minShare: number;
  /** Workspace names and program names that are never touched, besides the highest priority class. */
  protect: string[];
}

export const defaultMachineConfig = (): MachineConfig => ({ enabled: true, dryRun: false, cpuLimit: 90, memoryPercent: 92, memoryCritical: 97, swapRate: 500, psiMemory: 25, psiCpu: 0, samples: 3, clearSamples: 4, cooldownSeconds: 60, sleepMaxSeconds: 600, pause: true, pauseDieSeconds: 3600, minShare: 3, protect: [] });

function parseMachine(p: Problems, raw: Json | undefined): MachineConfig {
  const d = defaultMachineConfig();

  if (raw === false) return { ...d, enabled: false };

  if (raw === undefined || raw === null) return d;

  if (!isRecord(raw)) {
    p.add("reclaim.machine", `expected false or a mapping with ${MACHINE_KEYS.join(", ")}`);

    return d;
  }

  p.unknownKeys(raw, MACHINE_KEYS, "reclaim.machine");

  for (const key of ["enabled", "dry-run", "pause"]) if (raw[key] !== undefined && !isBoolean(raw[key])) p.add(`reclaim.machine.${key}`, "expected true or false");

  const int = (key: string, fallback: number, max?: number) => p.positiveInt(raw, key, "reclaim.machine", max) ?? fallback;
  const zeroOr = (key: string, fallback: number) => p.wholeInt(raw, key, "reclaim.machine") ?? fallback;

  return {
    enabled: raw.enabled !== false,
    dryRun: raw["dry-run"] === true,
    cpuLimit: int("cpu-limit", d.cpuLimit, 100),
    memoryPercent: int("memory-percent", d.memoryPercent, 100),
    memoryCritical: int("memory-critical", d.memoryCritical, 100),
    swapRate: int("swap-rate", d.swapRate),
    psiMemory: zeroOr("psi-memory", d.psiMemory),
    psiCpu: zeroOr("psi-cpu", d.psiCpu),
    samples: int("samples", d.samples),
    clearSamples: int("clear-samples", d.clearSamples),
    cooldownSeconds: int("cooldown-seconds", d.cooldownSeconds),
    sleepMaxSeconds: int("sleep-max-seconds", d.sleepMaxSeconds),
    pause: raw.pause !== false,
    pauseDieSeconds: zeroOr("pause-die-seconds", d.pauseDieSeconds),
    minShare: int("min-share", d.minShare, 100),
    protect: p.stringList(raw, "protect", "reclaim.machine") ?? d.protect,
  };
}

/** `reclaim` (root-only): the server ends a workspace's build and test process tree when that workspace alone holds most of the machine. */
export interface ReclaimConfig {
  enabled: boolean;
  /** A workspace over this share of the machine's CPU (all cores = 100) counts as hogging it. */
  cpuPercent: number;
  /** A workspace over this share of the machine's memory counts as hogging it. */
  memoryPercent: number;
  /** Consecutive passes (20 s apart) over a limit before anything is ended, so a blip is left alone. */
  samples: number;
  /** Seconds between the TERM and the KILL. */
  graceSeconds: number;
  /** The machine-wide loop (`MachineConfig`). */
  machine: MachineConfig;
}

export const defaultReclaimConfig = (): ReclaimConfig => ({ enabled: true, cpuPercent: 80, memoryPercent: 80, samples: 3, graceSeconds: 5, machine: defaultMachineConfig() });

function parseReclaim(p: Problems, raw: Json | undefined): ReclaimConfig {
  const d = defaultReclaimConfig();

  if (raw === false) return { ...d, enabled: false };

  if (raw === undefined || raw === null) return d;

  if (!isRecord(raw)) {
    p.add("reclaim", `expected false or a mapping with ${RECLAIM_KEYS.join(", ")}`);

    return d;
  }

  p.unknownKeys(raw, RECLAIM_KEYS, "reclaim");

  if (raw.enabled !== undefined && !isBoolean(raw.enabled)) p.add("reclaim.enabled", "expected true or false");

  return {
    enabled: raw.enabled !== false,
    cpuPercent: p.positiveInt(raw, "cpu-percent", "reclaim", 100) ?? d.cpuPercent,
    memoryPercent: p.positiveInt(raw, "memory-percent", "reclaim", 100) ?? d.memoryPercent,
    samples: p.positiveInt(raw, "samples", "reclaim") ?? d.samples,
    graceSeconds: p.positiveInt(raw, "grace-seconds", "reclaim") ?? d.graceSeconds,
    machine: parseMachine(p, raw.machine),
  };
}

const REVIEW_ENV_KEYS = ["enabled", "max-active", "include-teams"];

/** Review environments (`review-env`, root-only): a workspace per PR whose review you were asked for, with feedback prepared and held. */
export interface ReviewEnvConfig {
  /** Whether a workspace is opened for each review request. */
  enabled: boolean;
  /** Most review environments open at once; later requests wait. */
  maxActive: number;
  /** Also open one for a request made of one of your teams, not only of you. */
  includeTeams: boolean;
}

const DEFAULT_REVIEW_ENV_MAX_ACTIVE = 3;

export const defaultReviewEnvConfig = (): ReviewEnvConfig => ({ enabled: false, maxActive: DEFAULT_REVIEW_ENV_MAX_ACTIVE, includeTeams: false });

function parseReviewEnv(p: Problems, raw: Json | undefined): ReviewEnvConfig {
  const config = defaultReviewEnvConfig();

  if (raw === undefined || raw === null) return config;

  if (!isRecord(raw)) {
    p.add("review-env", `expected a mapping with ${REVIEW_ENV_KEYS.join(", ")}`);

    return config;
  }

  p.unknownKeys(raw, REVIEW_ENV_KEYS, "review-env");

  if (raw.enabled !== undefined && !isBoolean(raw.enabled)) p.add("review-env.enabled", "expected true or false");

  if (raw["include-teams"] !== undefined && !isBoolean(raw["include-teams"])) p.add("review-env.include-teams", "expected true or false");

  return {
    enabled: raw.enabled === true,
    maxActive: p.positiveInt(raw, "max-active", "review-env") ?? config.maxActive,
    includeTeams: raw["include-teams"] === true,
  };
}

const GUARD_KEYS = ["read-paths", "read-root-config", "deny", "require-check", "require-check-scripts"];

/** Programs an agent must run through `overbridge check`, so they queue with every other workspace's: build, lint, type and test tools. */
export const DEFAULT_REQUIRE_CHECK: readonly string[] = ["tsc", "vue-tsc", "eslint", "oxlint", "vitest", "jest", "nx", "playwright", "ng", "ngc", "ng-packagr", "karma", "cypress", "webpack", "vite", "esbuild", "rollup", "rspack", "turbo", "storybook", "bun test"];

/** Package script names (the part before any `:`) an agent must run through `overbridge check`: `pnpm build`, `npm run test:unit` run these tools behind the guard's back. */
export const DEFAULT_REQUIRE_CHECK_SCRIPTS: readonly string[] = ["build", "test", "lint", "typecheck", "e2e", "compile", "check", "verify", "ci", "tsc"];

/**
 * Additions to the workspace guard, from the root `config.yml` only. They can only tighten it, apart
 * from `readPaths`, which lets a workspace read (never write) the given paths under the root.
 */
interface GuardConfig {
  /** Paths, absolute or `~/`-relative, that a workspace may read even though they are under the root. */
  readPaths: string[];
  /** Whether a workspace agent may Read the root config.yml (never in a review environment), to write a proposal's diff against it. */
  readRootConfig?: boolean;
  /** Extra Bash commands to block, with the reason shown to Claude. */
  deny: { pattern: RegExp; reason: string }[];
  /** Programs a Bash call may run only inside `overbridge check`; empty or unset turns the rule off. */
  requireCheck?: readonly string[];
  /** Package script names a Bash call may run only inside `overbridge check`; empty or unset turns the rule off. */
  requireCheckScripts?: readonly string[];
}

/**
 * The root config's layers. `defaults` and then `owners.<owner>` go under every repo's `overbridge.yml`;
 * `repos.<name>` goes over that repo's file. All are partial configs in `overbridge.yml`'s format.
 */
export interface RootLayers {
  file: string;
  defaults?: JsonObject;
  /** By GitHub owner, lowercased: applies to every repo whose registered remote that owner holds. */
  owners: Record<string, JsonObject>;
  repos: Record<string, JsonObject>;
  /** Directories of skill extension files (`<dir>/<skill>/<phase>.md`), as written: absolute, `~/` or root-relative. */
  skillExtensions: string[];
  /** Directories of reviewer personas (`persona-*` folders), as written: absolute, `~/` or root-relative. Read before the repo's `review.local-dir`. */
  personaDirs: string[];
  guard: GuardConfig;
  /** GitHub owners the `@prs` tab's two lists search. Empty means every owner. */
  githubOrgs: string[];
  /** The check queue classes, highest first. */
  checkClasses: readonly PriorityClass[];
  /** The agent a new workspace runs unless `overbridge start --agent` names one. */
  agent: AgentKind;
  /** Rules that pick a new workspace's agent from its work item when `--agent` is not given; the first match wins over `agent`. */
  agentRules: AgentRule[];
  /** Whether each workspace's processes get its class's CPU priority (`cpu-priority: false` turns it off). */
  cpuPriority: boolean;
  /** Whether `overbridge reap` ends stray sessions and kills the processes of gone workspaces (`reap: false` turns it off). */
  reap: boolean;
  /** The root `agent-gate`: how many subagents may run at once, and the CPU they may start into. */
  agentGate: AgentGate;
  checkWake: CheckWakeConfig;
  /** Env and args each kind of agent starts with (`agent-launch.<kind>`); root-only, so a branch cannot change how agents start. */
  agentLaunch: Partial<Record<AgentKind, AgentLaunch>>;
  /** The Claude Code mods folder (`mods-dir`), as written: absolute, `~/` or root-relative; unset means the default. */
  modsDir?: string;
  /** A tmux file of the user's own (`tmux-conf`), as written: absolute, `~/` or root-relative; the server config sources it last. */
  tmuxConf?: string;
  /** Whether workspace Claudes load the mods that ship with overbridge (`bundled-mods: false` turns them off). */
  bundledMods: boolean;
  /** USD per million tokens by model (`prices`); empty means no cost is shown. Never built in: prices go stale. */
  prices: PriceTable;
  perf: PerfConfig;
  /** The root `timeouts`: limits on periodic children and `gh`/`git` calls (seconds). */
  timeouts: TimeoutSeconds;
  /** The root `logs` block: level, file size, file count, total size and age of the engine logs. */
  logs: LogConfig;
  watch: WatchConfig;
  reviewEnv: ReviewEnvConfig;
  reclaim: ReclaimConfig;
  ghBulk: GhBulkConfig;
  /** The root `native-tools`: whether `overbridge` through Bash is refused in favour of the tool server's tools. */
  nativeTools: NativeToolsConfig;
  request: RequestConfig;
  workingHours?: WorkingHours;
  /** The root `pty` block (the PTY host daemon); unset when absent. */
  pty?: PtyConfig;
  /** The root `decorators`: commands that add badges, a sort and groups to the sidebar's workspace cards. Unset when none are configured. */
  decorators?: DecoratorSpec[];
  /** `bindings`: per pane, a free key mapped to a command or a text for an agent; unset when the block is absent or empty. */
  bindings?: Bindings;
}

/** One root `decorators` entry (`src/decorators.ts`): a command the sidebar runs with its workspaces on stdin. */
export interface DecoratorSpec {
  /** Names its sort mode and group view, and its record file (`<meta>/decorators/<id>.json`). */
  id: string;
  /** Run with `sh -c` in the root, the workspaces as JSON on stdin. */
  run: string;
  timeoutSeconds: number;
  /** Rerun at most this often while the workspaces it was given are unchanged. */
  refreshSeconds: number;
  /** The order of the groups it names; groups it names but does not list follow by name. */
  groups?: string[];
  /** The lists it decorates (`lists`), as written; unset means the sidebar's workspaces only (`listsOf`). */
  lists?: DecoratorList[];
}

/** What a decorator can decorate: the sidebar's workspace cards, the Tickets list, the Pull Requests lists. */
const DECORATOR_LISTS = ["workspaces", "tickets", "prs"] as const;

export type DecoratorList = (typeof DECORATOR_LISTS)[number];

const isDecoratorList = (v: string): v is DecoratorList => DECORATOR_LISTS.some((l) => l === v);

const DECORATOR_KEYS = ["id", "run", "timeout-seconds", "refresh-seconds", "groups", "lists"];
const DECORATOR_ID_RE = /^[A-Za-z0-9][A-Za-z0-9._-]*$/;
const DEFAULT_DECORATOR_TIMEOUT_SECONDS = 10;
const MAX_DECORATOR_TIMEOUT_SECONDS = 120;
const DEFAULT_DECORATOR_REFRESH_SECONDS = 60;

/** The root `decorators` list; ids must be unique. An entry with a problem is left out (and the problem reported). */
function parseDecorators(p: Problems, raw: Json | undefined): DecoratorSpec[] {
  if (raw === undefined || raw === null) return [];

  if (!Array.isArray(raw)) {
    p.add("decorators", "expected a list of { id, run, timeout-seconds?, refresh-seconds?, groups?, lists? }");

    return [];
  }

  const seen = new Set<string>();

  return raw.flatMap((entry, i): DecoratorSpec[] => {
    const at = `decorators[${i}]`;

    if (!isRecord(entry)) {
      p.add(at, "expected a mapping with id and run");

      return [];
    }

    p.unknownKeys(entry, DECORATOR_KEYS, at);
    const id = p.string(entry, "id", at, true);
    const run = p.string(entry, "run", at, true);
    const timeoutSeconds = p.positiveInt(entry, "timeout-seconds", at, MAX_DECORATOR_TIMEOUT_SECONDS) ?? DEFAULT_DECORATOR_TIMEOUT_SECONDS;
    const refreshSeconds = p.positiveInt(entry, "refresh-seconds", at) ?? DEFAULT_DECORATOR_REFRESH_SECONDS;
    const groups = p.stringList(entry, "groups", at);
    const lists = decoratorLists(p, p.stringList(entry, "lists", at), at);

    if (id === undefined || run === undefined) return [];

    if (!DECORATOR_ID_RE.test(id)) {
      p.add(`${at}.id`, `expected letters, digits, '.', '_' or '-', starting with a letter or digit (got ${JSON.stringify(id)})`);

      return [];
    }

    if (seen.has(id)) {
      p.add(`${at}.id`, `'${id}' is already the id of another decorator`);

      return [];
    }

    seen.add(id);
    const spec: DecoratorSpec = { id, run, timeoutSeconds, refreshSeconds };

    if (groups?.length) spec.groups = groups;

    if (lists) spec.lists = lists;

    return [spec];
  });
}

/** A decorator's `lists`: each one of `DECORATOR_LISTS`, once, and at least one; undefined (the default) when unset or wrong. */
function decoratorLists(p: Problems, raw: string[] | undefined, at: string): DecoratorList[] | undefined {
  if (raw === undefined) return undefined;

  if (!raw.length) {
    p.add(`${at}.lists`, `expected at least one of ${DECORATOR_LISTS.join(", ")}`);

    return undefined;
  }

  const lists: DecoratorList[] = [];

  for (const name of raw) {
    if (!isDecoratorList(name)) p.add(`${at}.lists`, `expected ${DECORATOR_LISTS.join(", ")} (got ${JSON.stringify(name)})`);
    else if (lists.includes(name)) p.add(`${at}.lists`, `'${name}' is listed twice`);
    else lists.push(name);
  }

  return lists.length === raw.length ? lists : undefined;
}


const WORKING_HOURS_KEYS = ["days", "start", "end", "breaks"];
const BREAK_KEYS = ["start", "end"];

function clockField(p: Problems, obj: JsonObject, key: string, path: string): number | undefined {
  const v = obj[key];

  if (v === undefined || v === null) {
    p.add(`${path}.${key}`, 'required, a quoted local time such as "09:00"');

    return undefined;
  }

  const minutes = isString(v) ? parseClock(v) : undefined;

  if (minutes === undefined) {
    p.add(`${path}.${key}`, `expected a quoted local time from "00:00" to "24:00", such as "09:00" (got ${JSON.stringify(v)})`);
  }

  return minutes;
}

/** `working-hours.days`: the listed weekdays; unknown names and an empty list are problems. */
function parseWorkingDays(p: Problems, raw: JsonObject): Weekday[] {
  const names = p.stringList(raw, "days", "working-hours") ?? [];
  const days = names.filter((d): d is Weekday => WEEKDAYS.some((w) => w === d));

  names.filter((d) => !WEEKDAYS.some((w) => w === d)).forEach((d) => p.add("working-hours.days", `expected days from ${WEEKDAYS.join(", ")} (got "${d}")`));

  if (isAbsent(raw.days) || names.length === 0) {
    p.add("working-hours.days", `required, a non-empty list such as [mon, tue, wed, thu, fri]`);
  }

  return days;
}

/** `working-hours.breaks`: the usable spans, each inside `startMin` to `endMin` when both are known. */
function parseBreaks(p: Problems, rawBreaks: Json[], startMin: number | undefined, endMin: number | undefined): ClockSpan[] {
  return rawBreaks.flatMap((b, i): ClockSpan[] => {
    const at = `working-hours.breaks[${i}]`;

    if (!isRecord(b)) {
      p.add(at, 'expected { start, end }, such as { start: "12:00", end: "13:00" }');

      return [];
    }

    p.unknownKeys(b, BREAK_KEYS, at);
    const s = clockField(p, b, "start", at);
    const e = clockField(p, b, "end", at);

    if (s === undefined || e === undefined) {
      return [];
    }

    if (s >= e) {
      p.add(`${at}.end`, "expected a time after start");

      return [];
    }

    if (startMin !== undefined && endMin !== undefined && (s < startMin || e > endMin)) {
      p.add(at, "expected a break inside start and end");
    }

    return [{ startMin: s, endMin: e }];
  });
}

function parseWorkingHours(p: Problems, raw: Json | undefined): WorkingHours | undefined {
  if (isAbsent(raw)) {
    return undefined;
  }

  if (!isRecord(raw)) {
    p.add("working-hours", `expected a mapping with ${WORKING_HOURS_KEYS.join(", ")}`);

    return undefined;
  }

  p.unknownKeys(raw, WORKING_HOURS_KEYS, "working-hours");
  const days = parseWorkingDays(p, raw);
  const startMin = clockField(p, raw, "start", "working-hours");
  const endMin = clockField(p, raw, "end", "working-hours");

  if (startMin !== undefined && endMin !== undefined && startMin >= endMin) {
    p.add("working-hours.end", "expected a time after start");
  }

  const rawBreaks = raw.breaks ?? [];

  if (!Array.isArray(rawBreaks)) {
    p.add("working-hours.breaks", 'expected a list of { start, end }, such as [{ start: "12:00", end: "13:00" }]');

    return undefined;
  }

  const breaks = parseBreaks(p, rawBreaks, startMin, endMin);

  if (startMin === undefined || endMin === undefined || days.length === 0 || startMin >= endMin) {
    return undefined;
  }

  return { days: [...new Set(days)], startMin, endMin, breaks };
}

const NATIVE_TOOLS_KEYS = ["mode", "allow"];

export interface NativeToolsConfig {
  mode: NativeMode;
  allow: string[];
}

export const defaultNativeTools = (): NativeToolsConfig => ({ mode: "ban", allow: [] });

/** `native-tools`: a mapping of `NATIVE_TOOLS_KEYS`; `false` is `mode: off`. */
function parseNativeTools(p: Problems, raw: Json | undefined): NativeToolsConfig {
  const d = defaultNativeTools();

  if (raw === false) return { ...d, mode: "off" };

  if (raw === undefined || raw === null) return d;

  if (!isRecord(raw)) {
    p.add("native-tools", `expected false or a mapping with ${NATIVE_TOOLS_KEYS.join(", ")}`);

    return d;
  }

  p.unknownKeys(raw, NATIVE_TOOLS_KEYS, "native-tools");

  return { mode: p.oneOf(p.string(raw, "mode", "native-tools", false), NATIVE_MODES, "native-tools.mode") ?? d.mode, allow: p.stringList(raw, "allow", "native-tools") ?? d.allow };
}

/** `agent-gate`: false, or a mapping of `AGENT_GATE_KEYS`; unset keys take the defaults. */
function parseAgentGate(p: Problems, raw: Json | undefined): AgentGate {
  const d = defaultAgentGate();

  if (raw === false) {
    return { ...d, enabled: false };
  }

  if (raw === undefined || raw === null) {
    return d;
  }

  if (!isRecord(raw)) {
    p.add("agent-gate", `expected false or a mapping with ${AGENT_GATE_KEYS.join(", ")}`);

    return d;
  }

  p.unknownKeys(raw, AGENT_GATE_KEYS, "agent-gate");

  return {
    enabled: true,
    maxRunning: p.positiveInt(raw, "max-running", "agent-gate") ?? d.maxRunning,
    maxCpuPercent: p.positiveInt(raw, "max-cpu-percent", "agent-gate") ?? d.maxCpuPercent,
    waitSeconds: p.positiveInt(raw, "wait-seconds", "agent-gate") ?? d.waitSeconds,
  };
}

function parseCheckWake(p: Problems, raw: Json | undefined): CheckWakeConfig {
  const d = defaultCheckWake();

  if (raw === false) {
    return { ...d, enabled: false };
  }

  if (raw === undefined || raw === null) {
    return d;
  }

  if (!isRecord(raw)) {
    p.add("check-wake", `expected false or a mapping with ${CHECK_WAKE_KEYS.join(", ")}`);

    return d;
  }

  p.unknownKeys(raw, CHECK_WAKE_KEYS, "check-wake");
  const icebox = raw["icebox-after-minutes"];

  return {
    enabled: true,
    agentWaitSeconds: p.positiveInt(raw, "agent-wait-seconds", "check-wake") ?? d.agentWaitSeconds,
    iceboxAfterMinutes: icebox === false ? 0 : (p.positiveInt(raw, "icebox-after-minutes", "check-wake") ?? d.iceboxAfterMinutes),
  };
}

/** `prices`: a mapping of model name (or a prefix of it) to `{ input, output, cache-write-5m?, cache-write-1h?, cache-read? }` in USD per million tokens. */
function parsePrices(p: Problems, raw: Json | undefined): PriceTable {
  const out: PriceTable = {};

  if (raw === undefined || raw === null) return out;

  if (!isRecord(raw)) {
    p.add("prices", "expected a mapping of model name to { input, output, cache-write-5m, cache-write-1h, cache-read }");

    return out;
  }

  for (const [model, entry] of Object.entries(raw)) {
    const at = `prices.${model}`;

    if (!isRecord(entry)) {
      p.add(at, "expected a mapping with input, output and optionally cache-write-5m, cache-write-1h, cache-read (USD per million tokens)");
      continue;
    }

    p.unknownKeys(entry, PRICE_KEYS, at);

    const num = (key: string, required: boolean): number | undefined => {
      const v = entry[key];

      if (v === undefined || v === null) {
        if (required) p.add(`${at}.${key}`, "required");

        return undefined;
      }

      if (!isNumber(v) || v < 0) {
        p.add(`${at}.${key}`, `expected a price in USD per million tokens, 0 or more (got ${JSON.stringify(v)})`);

        return undefined;
      }

      return v;
    };

    const input = num("input", true);
    const output = num("output", true);
    const write5m = num("cache-write-5m", false);
    const write1h = num("cache-write-1h", false);
    const read = num("cache-read", false);

    if (input === undefined || output === undefined) continue;
    const price: ModelPrice = { input, output };

    if (write5m !== undefined) price.cacheWrite5m = write5m;

    if (write1h !== undefined) price.cacheWrite1h = write1h;

    if (read !== undefined) price.cacheRead = read;
    out[model] = price;
  }

  return out;
}

/** `agent-rules`: a list of `{ agent, priority?, labels?, parent? }`, each with at least one criterion. */
function parseAgentRules(p: Problems, raw: Json | undefined): AgentRule[] {
  if (raw === undefined || raw === null) {
    return [];
  }

  if (!Array.isArray(raw)) {
    p.add("agent-rules", "expected a list of { agent, priority, labels, parent }");

    return [];
  }

  return raw.flatMap((entry, i): AgentRule[] => {
    const at = `agent-rules[${i}]`;

    if (!isRecord(entry)) {
      p.add(at, "expected a mapping with agent and at least one of priority, labels, parent");

      return [];
    }

    p.unknownKeys(entry, ["agent", ...RULE_CRITERIA], at);
    const agent = p.oneOf(p.string(entry, "agent", at, true), AGENT_KINDS, `${at}.agent`);
    const priority = p.stringList(entry, "priority", at) ?? [];
    const labels = p.stringList(entry, "labels", at) ?? [];
    const parent = p.stringList(entry, "parent", at) ?? [];

    parent.forEach((id, j) => {
      if (/^#?\d+$/.test(id.trim())) {
        p.add(`${at}.parent[${j}]`, `"${id}" names no repo; write a GitHub issue as owner/repo#${id.trim().replace(/^#/, "")}, since the rules apply to every repo`);
      }
    });

    if (!priority.length && !labels.length && !parent.length) {
      p.add(at, `set at least one of ${RULE_CRITERIA.join(", ")}; the top-level agent is the default for every item`);

      return [];
    }

    return agent ? [{ agent, priority, labels, parent }] : [];
  });
}

/** `agent-launch`: per agent kind, an `env` mapping (scalar values read as strings) and an `args` list. */
function parseAgentLaunch(p: Problems, raw: Json | undefined): Partial<Record<AgentKind, AgentLaunch>> {
  if (raw === undefined || raw === null) return {};

  if (!isRecord(raw)) {
    p.add("agent-launch", `expected a mapping of agent (${AGENT_KINDS.join(", ")}) to env and args`);

    return {};
  }

  p.unknownKeys(raw, AGENT_KINDS, "agent-launch");

  return Object.fromEntries(
    AGENT_KINDS.flatMap((kind): [AgentKind, AgentLaunch][] => {
      const layer = raw[kind];
      const at = `agent-launch.${kind}`;

      if (layer === undefined || layer === null) return [];

      if (!isRecord(layer)) {
        p.add(at, "expected a mapping with env and args");

        return [];
      }

      p.unknownKeys(layer, ["env", "args"], at);
      const env = layer.env;

      if (env !== undefined && env !== null && !isRecord(env)) p.add(`${at}.env`, "expected a mapping of variable name to value");

      const pairs = isRecord(env)
        ? Object.entries(env).flatMap(([name, value]): [string, string][] => {
            const fault = envNameFault(name);

            if (fault !== undefined) {
              p.add(`${at}.env.${name}`, fault);

              return [];
            }

            if (!isString(value) && !isNumber(value) && !isBoolean(value)) {
              p.add(`${at}.env.${name}`, "expected a string, number or boolean");

              return [];
            }

            return [[name, String(value)]];
          })
        : [];

      return [[kind, { env: Object.fromEntries(pairs), args: p.stringList(layer, "args", at) ?? [] }]];
    }),
  );
}

/** Read and check `<root>/config.yml`. A missing or empty file has no layers. */
export function loadRootLayers(file = rootConfigPath()): RootLayers {
  return rootLayersFrom(existsSync(file) ? parseYaml(readFileSync(file, "utf8"), file) : undefined, file);
}

/** How long `cachedRootLayers` trusts its last read, so a caller in a loop or a poll never re-parses the file. */
const ROOT_LAYERS_CACHE_MS = 30_000;

let rootLayersCache: { at: number; layers: RootLayers | undefined } | undefined;

/**
 * The root layers for readers that run often (the limits, the working hours, the decorators): read at most every
 * `ROOT_LAYERS_CACHE_MS`, and again after the clock steps back. Undefined while the file does not load: each caller then
 * falls back to its own default, since a broken root config is reported by the commands that need it.
 */
export function cachedRootLayers(now: number = Date.now()): RootLayers | undefined {
  if (rootLayersCache === undefined || now - rootLayersCache.at > ROOT_LAYERS_CACHE_MS || now < rootLayersCache.at) {
    let layers: RootLayers | undefined;

    try {
      layers = loadRootLayers();
    } catch {
      layers = undefined;
    }

    rootLayersCache = { at: now, layers };
  }

  return rootLayersCache.layers;
}

/** Forget the cached root layers (tests, and a caller that has just written the file). */
export function resetRootLayersCache(): void {
  rootLayersCache = undefined;
}

/** The run/send half of a binding: exactly one of the two must be set. */
function checkRunOrSend(p: Problems, spec: JsonObject, here: string, run: string | undefined, send: string | undefined): void {
  if (run !== undefined && send !== undefined) {
    p.add(here, "set run or send, not both");
  } else if (isAbsent(spec.run) && isAbsent(spec.send)) {
    p.add(here, "needs run or send");
  }
}

/** The `send` half of a binding: no leading `!`, and a `to` target only with `send`. */
function checkSendTarget(p: Problems, here: string, send: string | undefined, to: string | undefined): void {
  // a leading ! runs a shell command in the agent's own TUI, outside every tool call the guard sees
  if (send?.startsWith("!")) {
    p.add(`${here}.send`, "may not start with '!': it would run a shell command outside the guard");
  }

  if (to !== undefined && send === undefined) {
    p.add(`${here}.to`, "only a send binding has a target");
  } else if (to !== undefined && !to.startsWith("@")) {
    p.add(`${here}.to`, "expected an orchestration tab such as @root");
  }
}

/** One binding at `here`: `{ label, run | send, prompt?, to? }`. Undefined when it is not usable (a problem is recorded for it). */
function parseBinding(p: Problems, spec: JsonObject, here: string): Binding | undefined {
  p.unknownKeys(spec, BINDING_FIELDS, here);
  const label = p.string(spec, "label", here, true);
  const run = p.string(spec, "run", here, false);
  const send = p.string(spec, "send", here, false);
  const prompt = p.string(spec, "prompt", here, false);
  const to = p.string(spec, "to", here, false);
  checkRunOrSend(p, spec, here, run, send);
  checkSendTarget(p, here, send, to);

  if (label === undefined || (run === undefined) === (send === undefined)) {
    return undefined;
  }

  const binding: Binding = run === undefined ? { label, send } : { label, run };

  if (prompt !== undefined) {
    binding.prompt = prompt;
  }

  if (to !== undefined) {
    binding.to = to;
  }

  return binding;
}

/** The bindings of one pane: each key of `keys` that is a printable character mapped to a usable binding. */
type PaneBindings = NonNullable<Bindings[keyof Bindings]>;

function parsePaneBindings(p: Problems, keys: JsonObject, at: string): PaneBindings {
  const table: PaneBindings = {};

  for (const key of Object.keys(keys)) {
    const here = `${at}.${key}`;
    const spec = keys[key];

    if (!isBindingKey(key)) {
      p.add(here, "a key is one printable character, such as N");
    } else if (!isRecord(spec)) {
      p.add(here, "expected a mapping with label and run or send");
    } else {
      const binding = parseBinding(p, spec, here);

      if (binding) table[key] = binding;
    }
  }

  return table;
}

/**
 * `bindings`: per pane (`BINDING_PANES`), a key of one printable character mapped to `{ label, run | send, prompt?, to? }`.
 * Only the shape is checked here; whether a key clashes with one the pane already binds is `bindingConflicts` in
 * `src/bindings.ts`, which knows the panes' key tables. Undefined when the block is absent or binds nothing.
 */
function parseBindings(p: Problems, raw: Json | undefined): Bindings | undefined {
  if (isAbsent(raw)) {
    return undefined;
  }

  if (!isRecord(raw)) {
    p.add("bindings", `expected a mapping of pane (${BINDING_PANES.join(", ")}) to key bindings`);

    return undefined;
  }

  p.unknownKeys(raw, BINDING_PANES, "bindings");
  const out: Bindings = {};

  for (const pane of BINDING_PANES) {
    const keys = raw[pane];

    if (isAbsent(keys)) {
      continue;
    }

    const at = `bindings.${pane}`;

    if (!isRecord(keys)) {
      p.add(at, "expected a mapping of key to { label, run or send }");
      continue;
    }

    const table = parsePaneBindings(p, keys, at);

    if (Object.keys(table).length) {
      out[pane] = table;
    }
  }

  return Object.keys(out).length ? out : undefined;
}

/** The root layers before any file is read: every key at its default. */
function emptyRootLayers(file: string): RootLayers {
  return { file, owners: {}, repos: {}, skillExtensions: [], personaDirs: [], guard: { readPaths: [], readRootConfig: true, deny: [], requireCheck: DEFAULT_REQUIRE_CHECK, requireCheckScripts: DEFAULT_REQUIRE_CHECK_SCRIPTS }, githubOrgs: [], checkClasses: DEFAULT_CLASSES, agent: AgentKind.Claude, agentRules: [], cpuPriority: true, reap: true, agentGate: defaultAgentGate(), checkWake: defaultCheckWake(), agentLaunch: {}, bundledMods: true, prices: {}, perf: { idleDays: DEFAULT_IDLE_DAYS, liveExport: true, usageIntervalSeconds: DEFAULT_USAGE_INTERVAL_SECONDS }, logs: defaultLogConfig(), timeouts: DEFAULT_TIMEOUT_SECONDS, watch: defaultWatchConfig(), reviewEnv: defaultReviewEnvConfig(), reclaim: defaultReclaimConfig(), ghBulk: defaultGhBulkConfig(), nativeTools: defaultNativeTools(), request: defaultRequestConfig() };
}

const LAYER_NOUNS = { owners: "GitHub owner", repos: "repo name" } as const;

/** Collect the per-owner or per-repo layers of one root block into `store`; owner names are lowercased. */
function collectLayers(p: Problems, value: Json | undefined, key: keyof typeof LAYER_NOUNS, store: Record<string, JsonObject>): void {
  if (isAbsent(value)) return;

  if (!isRecord(value)) {
    p.add(key, `expected a mapping of ${LAYER_NOUNS[key]} to settings`);

    return;
  }

  for (const [name, layer] of Object.entries(value)) {
    if (isRecord(layer)) store[key === "owners" ? name.toLowerCase() : name] = layer;
    else if (layer !== null) p.add(`${key}.${name}`, "expected a mapping in overbridge.yml's format");
  }
}

/** The shared lists, classes, agent and boolean switches of the root config. */
function readRootBasics(p: Problems, raw: JsonObject, layers: RootLayers): void {
  layers.skillExtensions = p.stringList(raw, "skill-extensions", "") ?? [];
  layers.personaDirs = p.stringList(raw, "persona-dirs", "") ?? [];
  layers.githubOrgs = p.stringList(raw, "github-orgs", "") ?? [];
  const classes = parseClasses(p, raw);
  layers.agent = p.oneOf(p.string(raw, "agent", "", false), AGENT_KINDS, "agent") ?? AgentKind.Claude;
  layers.agentRules = parseAgentRules(p, raw["agent-rules"]);
  layers.cpuPriority = enabledFlag(p, raw, "cpu-priority");
  layers.reap = enabledFlag(p, raw, "reap");

  if (classes?.length) layers.checkClasses = classes;
}

/** The blocks of the root config that each have their own parser. */
function readRootBlocks(p: Problems, raw: JsonObject, layers: RootLayers): void {
  layers.agentGate = parseAgentGate(p, raw["agent-gate"]);
  layers.checkWake = parseCheckWake(p, raw["check-wake"]);
  layers.nativeTools = parseNativeTools(p, raw["native-tools"]);
  layers.agentLaunch = parseAgentLaunch(p, raw["agent-launch"]);
  const modsDir = p.string(raw, "mods-dir", "", false);

  if (modsDir) layers.modsDir = modsDir;
  const tmuxConf = p.string(raw, "tmux-conf", "", false);

  if (tmuxConf) layers.tmuxConf = tmuxConf;
  layers.bundledMods = enabledFlag(p, raw, "bundled-mods");
  layers.prices = parsePrices(p, raw.prices);
  layers.timeouts = parseTimeouts(p, raw.timeouts);
  layers.watch = parseWatch(p, raw.watch);
  layers.reviewEnv = parseReviewEnv(p, raw["review-env"]);
  layers.reclaim = parseReclaim(p, raw.reclaim);
  layers.ghBulk = parseGhBulk(p, raw["gh-bulk"]);
  layers.request = parseRequest(p, raw.request);
  layers.logs = parseLogs(p, raw.logs);
}

/** `pty`: the scrollback each hosted terminal keeps. Unset when the block is absent or empty. */
function parsePty(p: Problems, pty: Json | undefined): PtyConfig | undefined {
  if (isAbsent(pty)) return undefined;

  if (!isRecord(pty)) {
    p.add("pty", `expected a mapping with ${PTY_KEYS.join(", ")}`);

    return undefined;
  }

  p.unknownKeys(pty, PTY_KEYS, "pty");
  const scrollbackKib = p.positiveInt(pty, "scrollback-kib", "pty");

  return scrollbackKib === undefined ? undefined : { scrollbackKib };
}

/** `perf`: the idle window, the live export switch and the usage interval. */
function readPerf(p: Problems, perf: Json | undefined, out: RootLayers["perf"]): void {
  if (isAbsent(perf)) return;

  if (!isRecord(perf)) {
    p.add("perf", `expected a mapping with ${PERF_KEYS.join(", ")}`);

    return;
  }

  p.unknownKeys(perf, PERF_KEYS, "perf");
  out.idleDays = p.positiveInt(perf, "idle-days", "perf") ?? DEFAULT_IDLE_DAYS;
  out.liveExport = perf["live-export"] !== false;
  out.usageIntervalSeconds = p.positiveInt(perf, "usage-interval-seconds", "perf") ?? DEFAULT_USAGE_INTERVAL_SECONDS;
}

/** `guard.deny`: a list of `{ pattern, reason }` whose patterns compile. */
function readGuardDeny(p: Problems, deny: Json | undefined, out: RootLayers["guard"]["deny"]): void {
  if (isAbsent(deny)) return;

  if (!Array.isArray(deny)) {
    p.add("guard.deny", "expected a list of { pattern, reason }");

    return;
  }

  deny.forEach((rule, i) => {
    const at = `guard.deny[${i}]`;

    if (!isRecord(rule)) return p.add(at, "expected a mapping with pattern and reason");
    p.unknownKeys(rule, ["pattern", "reason"], at);
    const source = p.string(rule, "pattern", at, true);
    const reason = p.string(rule, "reason", at, true);

    if (!source || !reason) return;

    try {
      out.push({ pattern: new RegExp(source), reason });
    } catch (e) {
      p.add(`${at}.pattern`, `not a valid regular expression: ${errorMessage(e)}`);
    }
  });
}

/** `guard`: the paths agents may read, whether the root config is one of them, the deny rules and the checks that must run. */
function readGuard(p: Problems, guard: Json | undefined, out: RootLayers["guard"]): void {
  if (isAbsent(guard)) return;

  if (!isRecord(guard)) {
    p.add("guard", "expected a mapping with read-paths and deny");

    return;
  }

  p.unknownKeys(guard, GUARD_KEYS, "guard");
  out.readPaths = p.stringList(guard, "read-paths", "guard") ?? [];
  out.readRootConfig = enabledFlag(p, guard, "read-root-config", "guard");
  out.requireCheck = p.stringList(guard, "require-check", "guard") ?? DEFAULT_REQUIRE_CHECK;
  out.requireCheckScripts = p.stringList(guard, "require-check-scripts", "guard") ?? DEFAULT_REQUIRE_CHECK_SCRIPTS;
  readGuardDeny(p, guard.deny, out.deny);
}

/** Check parsed root config YAML (`file` names it in errors), validating every layer with `validateConfig`. */
export function rootLayersFrom(raw: Json | undefined, file: string): RootLayers {
  const layers = emptyRootLayers(file);

  if (raw === null || raw === undefined) return layers;

  if (!isRecord(raw)) fail(`${file}: expected a mapping at the top level`);

  const p = new Problems();
  p.unknownKeys(raw, ROOT_KEYS, "");
  checkVersion(p, raw);

  if (!isAbsent(raw.defaults)) {
    if (isRecord(raw.defaults)) layers.defaults = raw.defaults;
    else p.add("defaults", "expected a mapping in overbridge.yml's format");
  }

  collectLayers(p, raw.owners, "owners", layers.owners);
  collectLayers(p, raw.repos, "repos", layers.repos);
  readRootBasics(p, raw, layers);
  readRootBlocks(p, raw, layers);
  const workingHours = parseWorkingHours(p, raw["working-hours"]);

  if (workingHours) layers.workingHours = workingHours;
  const decorators = parseDecorators(p, raw.decorators);

  if (decorators.length) layers.decorators = decorators;
  const bindings = parseBindings(p, raw.bindings);

  if (bindings) layers.bindings = bindings;
  const pty = parsePty(p, raw.pty);

  if (pty) layers.pty = pty;
  readPerf(p, raw.perf, layers.perf);
  readGuard(p, raw.guard, layers.guard);

  if (p.list.length) fail(`${file}:\n${p.list.map((line) => `  ${line}`).join("\n")}`);

  if (layers.defaults) validateConfig(layers.defaults, `${file} (defaults)`, { partial: true, root: true });

  for (const [owner, layer] of Object.entries(layers.owners)) validateConfig(layer, `${file} (owners.${owner})`, { partial: true, root: true });

  for (const [name, layer] of Object.entries(layers.repos)) validateConfig(layer, `${file} (repos.${name})`, { partial: true, root: true });

  return layers;
}

/** The GitHub owner of a registered repo's remote, lowercased; undefined when it is not registered or not on GitHub. */
function repoOwner(repo: string | undefined): string | undefined {
  if (repo === undefined) return undefined;

  try {
    const url = loadRepos()[repo]?.url;

    return url === undefined ? undefined : slugFromUrl(url)?.split("/")[0]?.toLowerCase();
  } catch {
    return undefined;
  }
}

/** `repo`'s owner, read from `repos.toml` only when the root config has an `owners` layer to match. */
function ownerOf(layers: RootLayers, repo: string | undefined): string | undefined {
  return Object.keys(layers.owners).length ? repoOwner(repo) : undefined;
}

/** The `owners.<owner>` layer for `repo`, with its key; `owner` overrides the owner read from `repos.toml`. */
function ownerLayerOf(layers: RootLayers, repo: string | undefined, owner: string | undefined): { owner: string; layer: JsonObject } | undefined {
  const known = owner?.toLowerCase() ?? ownerOf(layers, repo);
  const layer = known === undefined ? undefined : layers.owners[known];

  return known === undefined || layer === undefined ? undefined : { owner: known, layer };
}

export function hasRootCiGates(layers: RootLayers): boolean {
  const all = [layers.defaults, ...Object.values(layers.owners), ...Object.values(layers.repos)];

  return all.some((layer) => isRecord(layer) && isRecord(layer.ci) && Array.isArray(layer.ci.gates) && layer.ci.gates.length > 0);
}

export function rootCiGates(repo: string | undefined, layers = loadRootLayers(), owner?: string): string[] {
  const merged = overlay(overlay(layers.defaults, ownerLayerOf(layers, repo, owner)?.layer), repo === undefined ? undefined : layers.repos[repo]) ?? {};

  return validateConfig(merged, layers.file, { partial: true, root: true }).ci.gates;
}

/** `repo`'s `mcp-servers` from the root layers alone, so nothing in a repo's own file can change the list. */
export function rootMcpServers(repo: string, layers = loadRootLayers(), owner?: string): string[] {
  const merged = overlay(overlay(layers.defaults, ownerLayerOf(layers, repo, owner)?.layer), layers.repos[repo]) ?? {};

  return validateConfig(merged, layers.file, { partial: true, root: true }).mcpServers;
}

/**
 * Lay `over` on `base`: mappings merge key by key, anything else (lists included) replaces, and a
 * `null` in `over` removes the key.
 */
export function overlay(base: Json | undefined, over: Json | undefined): Json | undefined {
  if (over === undefined || over === null) return base;

  return merge(base, over);
}

/** `overlay` for an `over` that is set: a mapping merges onto a mapping, anything else replaces. */
function merge(base: Json | undefined, over: Json): Json {
  if (!isRecord(base) || !isRecord(over)) return over;
  const out: JsonObject = { ...base };

  for (const [key, value] of Object.entries(over)) {
    if (value === null) delete out[key];
    else out[key] = merge(out[key], value);
  }

  return out;
}

/**
 * The config for `repo`: built-in defaults, then the root `defaults`, then the root's `owners.<owner>`, then the
 * repo's own file (`repoRaw`, parsed from `file`; undefined when there is none), then the root's `repos.<repo>`.
 */
export function resolveConfig(
  repoRaw: Json | undefined,
  repo: string | undefined,
  file: string,
  layers = loadRootLayers(),
  owner?: string,
): ProjectConfig {
  if (repoRaw !== undefined && repoRaw !== null) validateConfig(repoRaw, file, { partial: true });
  const under = ownerLayerOf(layers, repo, owner);
  const over = repo === undefined ? undefined : layers.repos[repo];

  const sources = [
    layers.defaults && `${layers.file} (defaults)`,
    under && `${layers.file} (owners.${under.owner})`,
    repoRaw !== undefined && repoRaw !== null && file,
    over && `${layers.file} (repos.${repo})`,
  ].filter(Boolean);

  const label = sources.join(" + ") || file;
  // a repo file's root-only check-queue keys are dropped here, so any left come from the root config
  const [base, owned, own, top] = [layers.defaults, under?.layer, withoutRootOnlyTimeout(repoRaw), over].map(ideAsMapping);
  const merged = overlay(overlay(overlay(base, owned), own), top);
  const config = validateConfig(merged, label, { root: true });
  // the per-crate sections are validated by their crates; the resolved config carries them through untouched
  const sections = Object.fromEntries(SECTION_NAMES.flatMap((name) => (isRecord(merged) && merged[name] !== undefined ? [[name, merged[name]]] : [])));

  // an unknown class name falls back to the default class (`classInfo`), so a repo file naming a class this user's root lacks never blocks loading; `overbridge config check` reports it
  return { ...config, ...sections, checkQueue: { ...config.checkQueue, classes: layers.checkClasses } };
}

/** The check-queue keys only the root config sets: a repo file can never raise the root's limits. */
const ROOT_ONLY_QUEUE_KEYS = new Set(["timeout-seconds", "heavy-timeout-seconds", "timeout-rules", "timeout-headroom", "max-timeout-seconds", "heavy-max-parallel", "heavy-threads", "heavy-memory-mb"]);

/** `raw` without the root-only `check-queue` keys. A `check-queue: null` goes too, since the overlay would drop the root's limits with it. */
function withoutRootOnlyTimeout(raw: Json | undefined): Json | undefined {
  if (isRecord(raw) && raw["check-queue"] === null) {
    return Object.fromEntries(Object.entries(raw).filter(([key]) => key !== "check-queue"));
  }

  if (!isRecord(raw) || !isRecord(raw["check-queue"])) {
    return raw;
  }

  const checkQueue = Object.fromEntries(Object.entries(raw["check-queue"]).filter(([key]) => !ROOT_ONLY_QUEUE_KEYS.has(key)));

  return { ...raw, "check-queue": checkQueue };
}

/**
 * A layer whose `ide` names an editor, written as a name or a mapping with `name` and no `link`, gets
 * `{ name, link: null }`. A plain name then layers under a mapping that sets only `github`, and naming a
 * different editor drops a lower layer's `link` for the other editor.
 */
function ideAsMapping(layer: Json | undefined): Json | undefined {
  if (!isRecord(layer)) {
    return layer;
  }

  const ide = layer.ide;

  if (isString(ide) && IDES.some((name) => name === ide)) {
    return { ...layer, ide: { name: ide, link: null } };
  }

  if (isRecord(ide) && ide.name !== undefined && ide.link === undefined) {
    return { ...layer, ide: { ...ide, link: null } };
  }

  return layer;
}

/** Load a config file for `repo` with the root layers applied. A missing file means the root layers alone. */
function loadConfigFile(file: string, repo: string | undefined): ProjectConfig {
  const raw = existsSync(file) ? parseYaml(readFileSync(file, "utf8"), file) : undefined;

  return resolveConfig(raw, repo, file);
}

/**
 * Load `<repoDir>/overbridge.yml` with the root layers applied. `repo` defaults to the repo name of the
 * worktree `repoDir` is in; outside a workspace only the root `defaults` apply.
 */
export function loadRepoConfig(repoDir: string, repo = repoOf(repoDir)): ProjectConfig {
  return loadConfigFile(configPath(repoDir), repo);
}

const camel = (key: string) => key.replace(/-([a-z])/g, (_, c: string) => c.toUpperCase());

/**
 * Look up a dotted key (`commands.test`, `project-management.name`, `review.local-dir`) in a resolved
 * config. Keys use the file's spelling. An `x-<name>` key reads an extension's settings as written.
 * Returns undefined when the key is unset.
 */
export function getConfigValue(config: ProjectConfig, key: string): Json | undefined {
  const [first = "", ...rest] = key.split(".");
  const extension = isExtensionKey(first);
  // SAFETY: a resolved config holds only plain data (strings, numbers, booleans, arrays and objects of them), so any of its values is `Json`; an unknown key reads as undefined.
  let node = (extension ? config.extensions?.[first] : config[camel(first) as keyof ProjectConfig]) as Json | undefined;

  for (const segment of rest) {
    if (!isRecord(node)) return;
    node = node[extension ? segment : camel(segment)];
  }

  return node;
}
