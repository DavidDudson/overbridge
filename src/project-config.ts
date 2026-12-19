import { type AgentLaunch } from "./agent-launch";
import { AgentKind } from "./agent-kind";
import { type Bindings } from "./binding-types";
import type { TimeoutRule } from "./check-timeout";
import { type TimeoutSeconds } from "./bounded";
import { GateMode } from "./assertion-gate";
import { type AgentRule } from "./agent-rules";
import { type CodeRabbitConfig, DEFAULT_CODERABBIT } from "./coderabbit";
import { DEFAULT_CLASSES, type PriorityClass, type PriorityRule } from "./check-priority";
import { type LogConfig } from "./log";
import { defaultPreCommit, type PreCommitConfig } from "./pre-commit";
import type { PriceTable } from "./prices";
import { type WorklistScope } from "./pm/board-github";
import type { WorkStatus } from "./pm/worklist";
import { type UniqueMode } from "./branch-unique";
import { type IdeConfig } from "./ide";
import { type WorkingHours } from "./working-hours";
import { type Json, type JsonObject } from "./util";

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

const BROWSER_MODES = ["auto", "manual", "off"] as const;

const BROWSER_PROFILES = ["workspace", "repo"] as const;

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

export interface CheckWakeConfig {
  enabled: boolean;
  agentWaitSeconds: number;
  iceboxAfterMinutes: number;
}

export const defaultCheckWake = (): CheckWakeConfig => ({ enabled: true, agentWaitSeconds: 30, iceboxAfterMinutes: 10 });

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

/** Seconds between usage samples. */
export const DEFAULT_USAGE_INTERVAL_SECONDS = 60;

/** The GitHub webhook events the receiver acts on. */
const WEBHOOK_EVENTS = ["pull_request", "pull_request_review", "pull_request_review_comment", "issue_comment", "check_suite", "check_run", "push"] as const;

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
interface GhBulkConfig {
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

/**
 * `reclaim.machine`: the machine-level control loop. When the whole machine (not one workspace) is over a limit for `samples`
 * passes, it climbs a ladder, one step per `cooldown-seconds`: deprioritise the heaviest low-priority workspaces, SIGSTOP their
 * heavy process trees, then kill the worst ones. Everything it stops resumes when the machine has been calm for `clear-samples`
 * passes, and never later than `sleep-max-seconds`.
 */
interface MachineConfig {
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

/** `reclaim` (root-only): the server ends a workspace's build and test process tree when that workspace alone holds most of the machine. */
interface ReclaimConfig {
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

interface NativeToolsConfig {
  mode: NativeMode;
  allow: string[];
}

