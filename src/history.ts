import { appendFileSync, mkdirSync, readdirSync, readFileSync, statSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { isJsonObject, isJsonString, numberField, parseJson, type JsonObject, type JsonValue } from "./json";
import { addHuman, addPrompt, emptyHuman, type HumanStats } from "./human-stats";
import { metaDir } from "./paths";
import { addCost, type CostTotals, emptyCost, usageCost, type PriceTable } from "./prices";
import type { TurnContext } from "./context-track";
import { addTokens, contextOf, emptyTokens, type TokenTotals, type TurnUsage } from "./usage";
import type { LimitSampleRecord, MachineSampleRecord, UsageSampleRecord } from "./usage-series";
import type { WaitsMs } from "./wait-cause";
import { isWatchPrompt } from "./watch-turn";

/**
 * What each workspace's agent and checks spent their time on. Events are appended by the agent hook and by
 * `overbridge check`, and read by `overbridge history` and the `@perf` tab. The agent hook runs on every tool
 * call, so this file imports node builtins and `paths.ts` only.
 *
 * `HistoryStore` is the seam for the server the refresh spike proposes: it can provide another implementation and
 * `historyStore()` returns it, with no change to the writers or readers.
 */

/** Claude Code hook events that are recorded. */
const CLAUDE_EVENTS = ["SessionStart", "UserPromptSubmit", "PreToolUse", "PostToolUse", "PostToolUseFailure", "Notification", "Stop", "SessionEnd", "PreCompact", "PostCompact", "SubagentStart", "SubagentStop"] as const;

export type ClaudeEvent = (typeof CLAUDE_EVENTS)[number];

/** A coarse class for a command, so history never needs to keep a Claude Bash call's text. */
const COMMAND_CLASSES = ["test", "lint", "build", "typecheck", "format", "git", "other"] as const;

export type CommandClass = (typeof COMMAND_CLASSES)[number];

const CLASS_PATTERNS: readonly [CommandClass, RegExp][] = [
  ["git", /^\s*(git|gh)\b/],
  ["typecheck", /\b(typecheck|tsc|mypy|pyright|type-check)\b/],
  ["lint", /\b(lint|eslint|clippy|ruff|biome|shellcheck|statix)\b/],
  ["format", /\b(fmt|format|prettier|rustfmt|nixfmt|treefmt)\b/],
  ["test", /\b(test|tests|vitest|jest|pytest|spec|e2e)\b/],
  ["build", /\b(build|compile|bundle|nix build|cargo build|webpack|vite)\b/],
];

/** The class of a command line: the first pattern it matches, else `other`. */
export function classifyCommand(command: string): CommandClass {
  return CLASS_PATTERNS.find(([, re]) => re.test(command))?.[0] ?? "other";
}

/**
 * What a check command is, for display: its leading words up to the first flag, assignment or quote, at most four.
 * `API_TOKEN=x bun test --token=y` is `bun test`. Arguments are where secrets sit, so they are never kept.
 */
export function commandLabel(command: string): string {
  const words = command.trim().split(/\s+/);
  const start = words.findIndex((w) => !/^\w+=/.test(w));
  const label: string[] = [];

  for (const w of words.slice(start < 0 ? words.length : start)) {
    if (w.startsWith("-") || /[=:'"$]/.test(w) || label.length === 4) break;
    label.push(w);
  }

  return label.join(" ");
}

/** Programs whose second word is a subcommand, not an argument: `git status`, `cargo build`. */
const SUBCOMMAND_PROGRAMS = new Set(["git", "gh", "cargo", "nix", "docker", "kubectl", "systemctl", "go", "rustup", "brew", "terraform", "helm", "overbridge", "tmux"]);

const SUBCOMMAND = /^[a-z][a-z0-9:_-]*$/;

/** Shell setup and loop headers that run nothing themselves: the command after them is the one that runs. */
const SETUP_WORDS = new Set(["cd", "set", "export", "unset", "source", ".", "shopt", "umask"]);

/** Loop headers: `for x in a b; do cmd` runs `cmd`. */
const LOOP_WORDS = new Set(["for", "while", "until"]);

/**
 * The segment of a Bash command that does the work: the first one that is not `cd`, `set -o pipefail`, `export` and
 * the like, and for a `for`/`while` loop the first command of its body. A pipeline or chain stops at that segment.
 */
export function runningSegment(command: string): string {
  const segments = command.split(/&&|\|\||;|\||\n/).map((x) => x.trim()).filter(Boolean);
  const active = segments.filter((x) => !SETUP_WORDS.has(x.split(/\s+/)[0] ?? ""));
  const first = active[0] ?? segments[0] ?? "";

  if (!LOOP_WORDS.has(first.split(/\s+/)[0] ?? "")) return first;
  const at = active.findIndex((x, i) => i > 0 && /^do\b/.test(x));

  return at < 0 ? first : active[at]!.replace(/^do\s*/, "") || active[at + 1] || first;
}

/** The program a segment runs: its first word that is not `VAR=x`, by basename. */
function programOf(segment: string): string {
  return (segment.split(/\s+/).find((w) => w !== "" && !/^\w+=/.test(w)) ?? "").split("/").pop() ?? "";
}

/** Programs that read, move or print files. A `test` in their arguments is a path, not a test run. */
const PASSIVE_PROGRAMS = new Set(["sed", "awk", "rg", "grep", "fd", "find", "cat", "bat", "ls", "eza", "head", "tail", "wc", "echo", "printf", "jq", "yq", "sleep", "cp", "mv", "rm", "mkdir", "touch", "diff", "sort", "uniq", "tee", "stat", "file", "read"]);

/** Interpreters: passive when they run a script or `-c` snippet, but `python3 -m pytest` and `node --test` run tests. */
const INTERPRETERS = new Set(["python3", "python", "node"]);

/**
 * The class of a Claude Bash call, from the command that runs. A file tool (`sed`, `rg`, `cat`, `python3`) is `other`
 * even when a path in its arguments says `test`; every other command is classified as a whole by `classifyCommand`.
 */
export function bashClass(command: string): CommandClass {
  const running = runningSegment(command);
  const program = programOf(running);

  if (INTERPRETERS.has(program)) return /\s(-m|--test)\b/.test(running) ? classifyCommand(running) : "other";

  return PASSIVE_PROGRAMS.has(program) ? "other" : classifyCommand(running);
}

/**
 * What a Claude Bash call is, for display and kept in history: the program (its basename) and, for a task runner,
 * package manager or a program in `SUBCOMMAND_PROGRAMS`, the task or subcommand. Every other word is an argument and is
 * dropped, since a secret passed as a bare argument cannot be told from any other word. Only the command that runs is
 * labelled: a leading `cd <dir> &&` is skipped and a pipeline or chain stops at its first command. Empty when unreadable.
 */
export function bashLabel(command: string): string {
  // `bash -c '<script>'` (after an optional `cd dir &&`): label what the script runs, so the wrapper does not hide the program
  const shellCall = /^(?:cd\s+\S+\s*&&\s*)?(bash|sh|zsh)\s+-[a-z]*c\s+(?:"([^"]*)"|'([^']*)')\s*$/.exec(command.trim());

  if (shellCall) {
    const inner = bashLabel(shellCall[2] ?? shellCall[3] ?? "");

    return inner ? `${shellCall[1]} -c ${inner}` : shellCall[1]!;
  }

  const running = runningSegment(command);
  const words = running.split(/\s+/).filter((w) => !/^\w+=/.test(w));
  const program = programOf(running);

  if (!/^[\w.+-]+$/.test(program)) return "";

  if (TASK_RUNNERS.has(program) || PACKAGE_MANAGERS.has(program)) {
    const task = commandGroup(running);

    return SUBCOMMAND.test(task) && task !== program ? `${program} ${task}` : program;
  }

  const sub = words[1];

  return SUBCOMMAND_PROGRAMS.has(program) && sub && SUBCOMMAND.test(sub) ? `${program} ${sub}` : program;
}

/** Words that name a secret: the value after one is never kept. */
const SECRET_FLAG = String.raw`--?[\w-]*(?:token|secret|passw|key|auth|cred)[\w-]*`;
const VALUE = String.raw`"[^"]*"|'[^']*'|[^\s'"]+`;

const REDACTIONS: readonly [RegExp, string][] = [
  // https://user:pw@host
  [/(\b[a-z][a-z0-9+.-]{0,15}:\/\/)[^/\s@'"]+@/gi, "$1***@"],
  // ?token=x, &api_key=x, X-Amz-Signature=x in a URL
  [/([?&;][\w-]*(?:token|secret|passw|key|auth|cred|sig)[\w-]*=)[^&\s'"]*/gi, "$1***"],
  // Authorization: Bearer x, Bearer x, Basic x
  [/(authorization:?\s*)(?:(?:bearer|basic|token)\s+)?[^\s'"]+/gi, "$1***"],
  [/\b(bearer|basic)\s+[^\s'"]+/gi, "$1 ***"],
  // NAME=value anywhere, quoted values included (`bash -c "API_TOKEN=x just check"`)
  [new RegExp(String.raw`(^|[\s'"])([A-Za-z_]\w*)=(?:${VALUE})?`, "g"), "$1$2=***"],
  // a secret-looking flag's value, `--token x` or `--api-key=x`
  [new RegExp(String.raw`(${SECRET_FLAG})(=|\s+)(?!-)(?:${VALUE})`, "gi"), "$1$2***"],
  // header and basic-auth arguments
  [new RegExp(String.raw`(-H|--header|--user)(=|\s*)(?:${VALUE})`, "g"), "$1$2***"],
  [/(\s-u\s*)[^\s'"]*:[^\s'"]*/g, "$1***"],
];

/**
 * A command line for history: the whole line with what looks like a secret blanked. Best effort, by pattern: it blanks
 * every `NAME=value`, URL credentials, `Authorization`/`Bearer`/`Basic` values, the value of a flag whose name looks
 * secret (`--token x`), secret-looking URL query parameters and the arguments of `-H`, `--header`, `--user` and `-u user:pass`.
 * A secret passed as a bare positional argument or after a flag like `-p` (a port, a package or a password), or one
 * inside an escaped quote, cannot be told apart from any other word and is kept. At most 500 characters.
 */
export function redactCommand(command: string): string {
  return REDACTIONS.reduce((text, [re, to]) => text.replace(re, to), command.trim().slice(0, 2000).replace(/\s+/g, " ")).slice(0, REDACTED_MAX_CHARS);
}

/** `redactCommand` keeps at most this many characters, so two commands alike up to here share one text. */
export const REDACTED_MAX_CHARS = 500;

/** Programs whose next word is the task they run: `just check`, `make lint`. */
const TASK_RUNNERS = new Set(["just", "make", "task", "nx", "turbo", "mise"]);

/** Package managers: `bun run lint`, `npm test`, `pnpm lint`. */
const PACKAGE_MANAGERS = new Set(["bun", "npm", "pnpm", "yarn"]);

/** Flags that take the next word as their value, so it is not the task: `just --justfile ci.just check`. */
const VALUE_FLAGS = new Set(["-C", "-f", "-d", "-w", "--justfile", "--working-directory", "--directory", "-j", "-E", "-l", "--file", "--filter", "--cwd", "--prefix", "--workspace", "--set"]);

/** Words after a package manager that run another program: `bun x vitest`. */
const EXEC_WORDS = new Set(["run", "x", "exec", "dlx"]);

/** The words after a runner that are not flags (nor flag values). */
function runnerArgs(words: readonly string[]): string[] {
  const out: string[] = [];

  for (let i = 0; i < words.length; i++) {
    const w = words[i]!;

    if (VALUE_FLAGS.has(w)) i++;
    else if (!w.startsWith("-")) out.push(w);
  }

  return out;
}

/**
 * The group a check command belongs to, for display: the task it runs, so `nix develop --command just check` and
 * `just check` are both `check`. Other commands group under their label (`cargo clippy`).
 */
export function commandGroup(command: string): string {
  const words = command.trim().split(/\s+/).filter((w) => !/^\w+=/.test(w));
  const at = words.findIndex((w) => TASK_RUNNERS.has(w) || PACKAGE_MANAGERS.has(w));

  if (at >= 0) {
    const rest = runnerArgs(words.slice(at + 1));
    const task = PACKAGE_MANAGERS.has(words[at]!) && rest[0] && EXEC_WORDS.has(rest[0]) ? rest[1] : rest[0];

    if (task && !/[='"$]/.test(task)) return task;
  }

  return commandLabel(words.join(" ")) || command.trim().split(/\s+/)[0] || "?";
}

/** What an interpreter script does: the interpreter, its size, the modules it imports and rough counts of file reads and writes. Never its text. */
export interface ScriptProfile {
  interp: string;
  /** Script size in characters; 0 when it is a file the command only names. */
  bytes: number;
  imports: string[];
  reads: number;
  writes: number;
  /** Whether it reads or writes JSON. */
  json?: true;
}

export interface ClaudeRecord {
  kind: "claude";
  /** Epoch ms. */
  at: number;
  event: ClaudeEvent;
  /** The tool, on `PreToolUse` and `PostToolUse`. */
  tool?: string;
  /** Pairs a `PreToolUse` with its `PostToolUse`. */
  id?: string;
  /** What a Bash call is, never its text. */
  cls?: CommandClass;
  /** What the call ran, for display: `bashLabel` of a Bash command (a program and at most a subcommand), the name of a Skill. */
  label?: string;
  /** A Bash call's normalised pattern (`bashPattern`): programs, subcommands and flag names, every other word collapsed to a placeholder. On `PreToolUse`. */
  pattern?: string;
  /** How many commands a Bash call chains, and how many of the joins are pipes. On `PreToolUse`. */
  segs?: number;
  pipes?: number;
  /** What an interpreter script does (`scriptProfile`), never its text. On `PreToolUse`. */
  script?: ScriptProfile;
  /** What a tool call returned, in characters: stdout (or all text), stderr, and the lines of stdout. On `PostToolUse`. */
  out?: number;
  err?: number;
  lines?: number;
  /** Why a call failed, as a fixed class (`failureClass`), never the message. On `PostToolUseFailure`. */
  fail?: string;
  /** Claude's session id, on `SessionStart`, `UserPromptSubmit` and `Stop`: what ties a turn to its transcript and its export. */
  session?: string;
  /** A `Notification`'s type (`permission_prompt`, `elicitation_dialog`, `idle_prompt`): what it waits on. */
  ntype?: string;
  /** A `SessionStart`'s source: `startup`, `resume`, `clear` or `compact` (the signal that a compaction finished). */
  source?: string;
  /** A compaction event's trigger: `auto` or `manual`. */
  trigger?: string;
  /** A `UserPromptSubmit`'s length in characters, never its text (`human-input.ts` keeps that, locally). */
  chars?: number;
  /** A `UserPromptSubmit` the watch typed: automation, not a person. */
  auto?: boolean;
  /** A subagent's id, on `SubagentStart` and `SubagentStop`. */
  agent?: string;
  /** The subagent's type (its agent name), on `SubagentStart` and `SubagentStop`. */
  atype?: string;
}

/**
 * What one turn cost in tokens, read from Claude's transcript when the turn stopped (`takeUsage`). Written right
 * after the turn's `Stop`. A turn that was interrupted fires no `Stop`, so its calls land in the next turn's record.
 */
export interface UsageRecord extends TurnUsage {
  kind: "usage";
  /** Epoch ms: the `Stop` it belongs to. */
  at: number;
}

/**
 * Where one turn's context growth came from, read from Claude's transcript when the turn stopped (`parseContext`): the size
 * before and after the turn, each tool call's before and after (keyed by the call's `id`, as in `ClaudeRecord`) and the
 * context loads (nested CLAUDE.md, rules, the skill list) with their source. Written right after the turn's `usage` record.
 */
interface ContextRecord extends TurnContext {
  kind: "context";
  /** Epoch ms: the `Stop` it belongs to. */
  at: number;
}

/**
 * What one subagent cost in tokens, read from its own transcript when it stopped. Written right after its `SubagentStop`;
 * its duration comes from the `SubagentStart`/`SubagentStop` pair.
 */
export interface SubagentRecord {
  kind: "subagent";
  /** Epoch ms: the `SubagentStop` it belongs to. */
  at: number;
  /** The subagent's id. */
  agent: string;
  atype?: string;
  usage: TurnUsage;
}

export interface CheckRecord {
  kind: "check";
  /** Epoch ms when the run ended. */
  at: number;
  repo: string;
  /** `commandLabel` of the command: its leading words. */
  command: string;
  /** The whole command line, secrets blanked (`redactCommand`). Absent on records from before it was kept. */
  full?: string;
  /** `commandGroup` of the command. Absent on older records: `command` stands in. */
  group?: string;
  cls: CommandClass;
  /** Time waiting in the check queue. */
  queuedMs: number;
  /** `queuedMs` split by what held the run back, measured as it waited. Absent on older records and runs that skipped the queue. */
  waitsMs?: WaitsMs;
  /** A heavy run (`isHeavy`), held by `heavy-max-parallel`. */
  heavy?: true;
  /** Time the command ran. */
  runMs: number;
  exit: number;
  /** Someone stopped the run (the @perf check queue view, Ctrl-C): not a failure of the command. */
  killed?: true;
  /** The time limit the run had, in seconds (`check-queue` limits). Absent on older records and runs that never started. */
  limitS?: number;
  /** Nx task cache results of the run, read from its output as it streamed (`nx-output.ts`). Only on an Nx task run whose output was not a terminal. */
  nx?: {
    /** Tasks restored from the cache. */
    hit: number;
    /** Tasks that ran. */
    miss: number;
    /** Cache hits whose outputs were already in place. */
    replay: number;
    /** Ms before the first task header: Nx's start-up. */
    startupMs?: number;
    /** Whether the Nx daemon was on, when the environment said. */
    daemon?: boolean;
  };
}

/** Findings by severity. */
export interface SeverityCounts {
  changeRequested: number;
  nit: number;
  future: number;
}

/** What started a mob-review panel. */
export const REVIEW_TRIGGERS = ["ship-pr", "review-pr", "manual"] as const;

export type ReviewTrigger = (typeof REVIEW_TRIGGERS)[number];

/** How a panel or one of its reviewers ended. `skipped`: its guard or its own `inScope:false` left it out; `mark-reused`: the tree was already marked reviewed, so no panel ran. */
const REVIEW_STATUSES = ["ok", "failed", "timed-out", "skipped", "mark-reused"] as const;

export type ReviewRunStatus = (typeof REVIEW_STATUSES)[number];

/**
 * What became of a finding. `open` is what the aggregate kept; `duplicate`, `copilot-duplicate` and `style-dropped` are the aggregate's own
 * drops; `fixed` and `skipped` are what the apply step did with it; `confirmed` and `contradicted` are what CI or a human review later said.
 */
const FINDING_OUTCOMES = ["open", "fixed", "skipped", "duplicate", "copilot-duplicate", "style-dropped", "confirmed", "contradicted"] as const;

export type FindingOutcome = (typeof FINDING_OUTCOMES)[number];

/** One finding as history keeps it: where it is and the one-line summary already in the report, never the diff, the detail or the fix. */
export interface FindingRecord {
  /** Stable for this reviewer, file, line and severity: what a later outcome names. */
  id: string;
  /** A `Severity` of `src/review-aggregate.ts`. */
  severity: string;
  category: string;
  file: string;
  line: number;
  /** The report's summary line, redacted and cut (`redactSummary`). */
  summary: string;
  outcome: FindingOutcome;
}

/** What one reviewer of a mob-review panel reported (`found`) and what survived the aggregate's filters (`kept`). */
export interface ReviewerTally {
  /** The persona's name without `persona-`; `code-review` for the built-in review. */
  name: string;
  inScope: boolean;
  found: SeverityCounts;
  kept: SeverityCounts;
  /** Absent on records from before it was kept: the reviewer returned a result. */
  status?: ReviewRunStatus;
  /** Epoch ms the panel started and the reviewer's result was written; `ms` is the difference, so it includes any wait in the agent gate. */
  startedAt?: number;
  endedAt?: number;
  ms?: number;
  /** Time spent waiting before it ran, when known. */
  queueMs?: number;
  /** The reviewer's effort, for `code-review`. */
  effort?: string;
  model?: string;
  tokens?: number;
  /** Dollars, when the model's price is known. */
  costUsd?: number;
  findings?: FindingRecord[];
}

/** One mob-review panel, written by `overbridge review aggregate`: who ran, what each found, who was skipped. */
export interface ReviewRecord {
  kind: "review";
  /** Epoch ms when the aggregate ran. */
  at: number;
  repo?: string;
  branch?: string;
  head?: string;
  /** The reviewed tree: a rerun of the same review replaces an earlier record with the same tree. */
  tree?: string;
  pr?: number;
  /** Added plus removed lines of the reviewed diff. */
  lines?: number;
  own: boolean;
  reviewers: ReviewerTally[];
  skipped: string[];
  /** One id per `review plan`: the panel's runs and a later outcome share it. */
  run?: string;
  base?: string;
  trigger?: ReviewTrigger;
  /** Epoch ms of the plan, and the whole panel's wall time to the aggregate. */
  startedAt?: number;
  wallMs?: number;
  status?: ReviewRunStatus;
  /** Why each persona the plan left out was left out. */
  skippedWhy?: { name: string; reason: string }[];
  /** Whether Claude's built-in `/code-review` was part of the panel. */
  codeReview?: boolean;
  /** How the panel was chosen: `review.personas` or the guards. */
  panel?: string;
  /** What the panel's subagents cost, where their usage was read and priced. */
  costUsd?: number;
  /** Fields filled in at read time from the workspace's other records (`enrichReview`), not written by the aggregate. */
  derived?: true;
}

/**
 * What became of findings after the panel (`overbridge review outcome`): the apply step fixed or skipped them, or CI or a human review
 * later confirmed or contradicted them. Names them by `FindingRecord.id` within a run; the newest record for an id wins.
 */
export interface ReviewOutcomeRecord {
  kind: "review-outcome";
  at: number;
  /** The panel's `ReviewRecord.run`. */
  run: string;
  outcomes: { id: string; outcome: FindingOutcome }[];
  inferred?: true;
}

/**
 * The workspace's progress bar moved to another stage (`src/stage-track.ts`). A stage lasts until the next record, so
 * turns, checks and subagents are counted against the stage that was current when they started (`src/stage-stats.ts`).
 */
export interface StageRecord {
  kind: "stage";
  /** Epoch ms when the stage was first seen. */
  at: number;
  /** A `Stage` from `src/progress.ts`. */
  stage: string;
  /** The stage's cell state when it was entered: a `Cell` from `src/progress.ts`. */
  cell?: string;
  /** The stage before it, when there was one. */
  from?: string;
}

/**
 * The reclaimer (`src/reclaim-run.ts`) force-stopped this workspace's build/test processes because it alone held most of the machine's
 * CPU or memory. Written to the workspace's own history, so the @perf dashboard can show it.
 */
export interface ReclaimRecord {
  kind: "reclaim";
  /** Epoch ms when the processes were stopped. */
  at: number;
  reason: "cpu" | "memory";
  /** The workspace's share of the machine's CPU and memory (percent) when it was stopped. */
  cpuPercent: number;
  memPercent: number;
  /** Processes stopped. */
  procs: number;
  /** The shortened command lines of the trees' top processes (for a machine-loop `action`, the program acted on, whatever the action). */
  killed: string[];
  /** Whether the agent was told. */
  told: boolean;
  /**
   * What the machine-level loop did (`src/pressure-run.ts`); unset is a per-workspace kill. `deprioritise` reniced a build tree,
   * `sleep` stopped it with SIGSTOP, `resume` continued it, `kill` ended it.
   */
  action?: "kill" | "sleep" | "resume" | "deprioritise" | "pause" | "unpause" | "remove";
  /** The full command line of the tree acted on. */
  command?: string;
  /** For `resume`: how long it was stopped, in ms. */
  sleptMs?: number;
}

/** Who refused a tool call. */
const DENIAL_SOURCES = ["guard", "classifier", "permission", "user"] as const;

export type DenialSource = (typeof DENIAL_SOURCES)[number];

/**
 * A tool call was refused (`src/denial.ts`): by overbridge's guard (written by the guard), or by Claude's permission
 * classifier, a permission rule or the user (read from the `PostToolUseFailure` hook). Never the prompt or the command's text: only a
 * rule id, the guard's own reason with its paths and numbers collapsed, and the command class.
 */
export interface DenialRecord {
  kind: "denial";
  /** Epoch ms of the refusal. */
  at: number;
  source: DenialSource;
  /** Claude's tool name. */
  tool: string;
  /** A stable id for the case: `<source>:<slug>`. */
  rule: string;
  /** The normalised reason: paths, hashes and numbers collapsed. Fixed wording for every source but the guard. */
  reason: string;
  /** For a Bash call, its class. */
  cls?: CommandClass;
}

/** The audited privileged commands an agent may run (`overbridge repo unlock`, `pr reply|resolve`, `scratch-tree`). */
export const AuditAction = { RepoUnlock: "repo-unlock", PrReply: "pr-reply", PrResolve: "pr-resolve", ScratchTree: "scratch-tree", ScratchRemove: "scratch-remove" } as const;

export type AuditAction = (typeof AuditAction)[keyof typeof AuditAction];

/**
 * One run of an audited command, allowed or refused. Never holds a reply's text, only what it acted on.
 */
export interface AuditRecord {
  kind: "audit";
  at: number;
  action: AuditAction;
  /** What it acted on: a lock file, a thread id with its PR, a worktree. */
  target: string;
  /** Whether it did what was asked. */
  ok: boolean;
  /** Why it refused or failed, or a note on what it did. */
  detail?: string;
}

/**
 * A request an agent made (`src/request-run.ts`): who decided it and how it ended. It names the program only, never the arguments or
 * the agent's reason, like the Claude records that keep a tool name and no command text.
 */
export interface RequestHistoryRecord {
  kind: "request";
  /** Epoch ms of the event. */
  at: number;
  event: "approved" | "denied" | "ran" | "refused";
  /** The program of the argv. */
  program: string;
  /** How it was approved: once by the user, for the workspace, or by the root config's allow list. */
  decision?: "once" | "workspace" | "allowed";
  /** Whether the turn had outside text in it. */
  tainted: boolean;
  /** For `ran`: the exit code (null when it was killed) and how long it took. */
  exit?: number | null;
  ms?: number;
}

/** The hooks whose runs are timed (`src/hook-timing.ts`). */
const HOOK_NAMES = ["guard", "hook", "agent-gate"] as const;

export type HookName = (typeof HOOK_NAMES)[number];

/** How a hook run ended: allowed or recorded, blocked a call, failed inside the hook, or hit its own deadline. */
const HOOK_OUTCOMES = ["ok", "block", "error", "timeout"] as const;

export type HookOutcome = (typeof HOOK_OUTCOMES)[number];

/** Which implementation ran the hook: the TypeScript CLI or the Rust `ob` binary. */
const HOOK_IMPLS = ["ts", "rust"] as const;

export type HookImpl = (typeof HOOK_IMPLS)[number];

/**
 * One run of an overbridge hook process, from the process start to its exit, written by the hook itself into its own store
 * (`<meta>/hook-timing`, so the volume never shortens the Claude history). Never the payload: the event, the tool name and times.
 */
export interface HookRecord {
  kind: "hook";
  /** Epoch ms when the process finished. */
  at: number;
  hook: HookName;
  /** Claude's event name (`PreToolUse`); empty when the payload could not be read. */
  event: string;
  tool?: string;
  /** Process start to exit. */
  ms: number;
  /** Process start to the hook's main: the runtime boot and the imports. */
  boot: number;
  /** Time in each named stage after boot, in ms; stages do not overlap. */
  stages: Record<string, number>;
  outcome: HookOutcome;
  /** The implementation that ran it; a record written before the field existed was the TypeScript one. */
  impl?: HookImpl;
}

/** How a periodic server pass ended: exit 0, a failure, its time limit, or a tick skipped because the last pass was still running. */
const JOB_OUTCOMES = ["ok", "error", "timeout", "skipped"] as const;

export type JobOutcome = (typeof JOB_OUTCOMES)[number];

/** One run (or skipped tick) of a periodic server pass, written by the server into `<meta>/job-history` (`src/job-record.ts`). */
export interface JobRecord {
  kind: "job";
  /** Epoch ms when the pass ended (or the tick that was skipped). */
  at: number;
  job: string;
  /** Start to end; 0 for a skipped tick. */
  ms: number;
  outcome: JobOutcome;
  /** The pass child's exit code, when it ran. */
  exit?: number;
  /** Cpu the recording process used while the job ran, in ms (`src/job-meter.ts`). Absent on records written before it was measured. */
  cpuMs?: number;
  /** Child processes the job started under a limit. */
  children?: number;
  /** `gh` calls the job started. */
  gh?: number;
  /** The implementation that ran the pass (`obd` writes `rust`); a record written before the field existed was the TypeScript one. */
  impl?: HookImpl;
}

/**
 * An internal error the engine caught or crashed on (`reportError`, `src/engine-error.ts`). One record per fingerprint per throttle window:
 * `count` is the occurrences it stands for, so a loop writes a line a minute, not a line a turn. Never holds a prompt, a Bash text or a secret
 * (the message and stack are redacted). Kept in the engine's own store (`<meta>/engine-errors`), not a workspace's history.
 */
export interface EngineErrorRecord {
  kind: "engine-error";
  /** Epoch ms of the latest occurrence this record counts. */
  at: number;
  /** `fingerprint` of component, normalised message and top frame. */
  fp: string;
  component: string;
  message: string;
  /** The top stack frame, as `function file`. */
  frame?: string;
  /** The stack of the first occurrence in the window. */
  stack?: string;
  /** Occurrences this record stands for. */
  count: number;
  /** The workspace it affected, when known. */
  ws?: string;
  /** The operation that failed: program, argv class, exit code, duration, timeout. */
  op?: { cmd?: string; argv?: string; exit?: number | null; ms?: number; timeout?: boolean };
  /** The build that reported it. */
  build?: string;
  /** Whether the process went down with it. */
  fatal?: boolean;
}

export type HistoryRecord = EngineErrorRecord | UsageSampleRecord | MachineSampleRecord | LimitSampleRecord | ClaudeRecord | CheckRecord | UsageRecord | ContextRecord | SubagentRecord | ReviewRecord | ReviewOutcomeRecord | StageRecord | ReclaimRecord | DenialRecord | AuditRecord | RequestHistoryRecord | HookRecord | JobRecord;

export interface HistoryStore {
  append(ws: string, record: HistoryRecord): void;
  /** `ws`'s records at or after `sinceMs`, oldest first. */
  read(ws: string, sinceMs?: number): HistoryRecord[];
  /** Every workspace with history. */
  workspaces(): string[];
}

/** A history file is cut to its newest half once it passes this size. */
const MAX_FILE_BYTES = 4 * 1024 * 1024;

const safeName = (ws: string) => ws.replace(/[^\w@.-]/g, "_");

/** A parsed line is ours when it has a numeric `at` and a known kind; the other fields come from `append`, which serialises a HistoryRecord. */
const HISTORY_KINDS: ReadonlySet<JsonValue | undefined> = new Set(["usage-sample", "machine-sample", "limit-sample", "claude", "check", "usage", "context", "subagent", "review", "review-outcome", "stage", "reclaim", "audit", "denial", "request", "hook", "engine-error", "job"]);

const isHistoryRecord = (raw: JsonValue): raw is JsonObject & HistoryRecord => isJsonObject(raw) && numberField(raw, "at") !== undefined && HISTORY_KINDS.has(raw.kind);

/** One JSON line per record in `<dir>/<ws>.jsonl`. A line is one `appendFileSync`, so concurrent writers do not interleave. */
export function fileStore(dir: string, maxBytes = MAX_FILE_BYTES): HistoryStore {
  const file = (ws: string) => historyFile(ws, dir);

  const parse = (text: string): HistoryRecord[] =>
    text.split("\n").flatMap((line) => {
      if (!line) return [];

      try {
        const raw = parseJson(line);

        return isHistoryRecord(raw) ? [raw] : [];
      } catch {
        return [];
      }
    });

  return {
    append(ws, record) {
      mkdirSync(dir, { recursive: true, mode: 0o700 });
      const path = file(ws);
      appendFileSync(path, JSON.stringify(record) + "\n", { mode: 0o600 });

      if (statSync(path).size > maxBytes) {
        const lines = readFileSync(path, "utf8").split("\n").filter(Boolean);
        writeFileSync(path, lines.slice(Math.floor(lines.length / 2)).join("\n") + "\n");
      }
    },
    read(ws, sinceMs = 0) {
      try {
        return parse(readFileSync(file(ws), "utf8")).filter((r) => r.at >= sinceMs);
      } catch {
        return [];
      }
    },
    workspaces() {
      try {
        return readdirSync(dir)
          .filter((f) => f.endsWith(".jsonl"))
          .map((f) => f.slice(0, -".jsonl".length))
          .sort();
      } catch {
        return [];
      }
    },
  };
}

export const historyDir = () => join(metaDir(), "history");

/** The file `fileStore` keeps `ws`'s records in. */
export const historyFile = (ws: string, dir = historyDir()) => join(dir, `${safeName(ws)}.jsonl`);

/** The store in use. The server, when it lands, is returned here. */
export const historyStore = (): HistoryStore => fileStore(historyDir());

/** The parts of a Claude hook payload that history reads. */
export interface HookPayload {
  hook_event_name?: string;
  tool_name?: string;
  tool_use_id?: string;
  tool_input?: JsonObject;
  /** The folder Claude ran the call from. */
  cwd?: string;
  session_id?: string;
  transcript_path?: string;
  notification_type?: string;
  /** `SessionStart`: why it started. */
  source?: string;
  /** `PreCompact`: `auto` or `manual`. */
  trigger?: string;
  agent_id?: string;
  agent_type?: string;
  /** `SubagentStop`: the subagent's own transcript, when Claude gives it. */
  agent_transcript_path?: string;
  /** `PostToolUse`: what the tool returned. A Bash call's holds `stdout` and `stderr`. */
  tool_response?: JsonValue;
  /** `UserPromptSubmit`: what was typed. History keeps only its length. */
  prompt?: string;
  /** `PostToolUseFailure`: Claude's failure text. History keeps only its class. */
  error?: string;
  is_interrupt?: boolean;
}

const TOOL_EVENTS: readonly ClaudeEvent[] = ["PreToolUse", "PostToolUse", "PostToolUseFailure"];
const SESSION_EVENTS: readonly ClaudeEvent[] = ["SessionStart", "UserPromptSubmit", "Stop"];

/** The tool, its Bash class and its label, as the record keeps them. */
function toolFields(record: ClaudeRecord, input: HookPayload, tool: string | undefined): void {
  const text = input.tool_input?.command;
  const command = tool === "Bash" && isJsonString(text) ? text : undefined;
  const skillName = input.tool_input?.skill;
  const skill = tool === "Skill" && isJsonString(skillName) ? skillName.slice(0, 80) : undefined;
  const label = command === undefined ? skill : bashLabel(command) || undefined;

  if (tool) record.tool = tool;

  if (tool && input.tool_use_id) record.id = input.tool_use_id;

  if (command !== undefined) record.cls = bashClass(command);

  if (label) record.label = label;
}

function promptFields(record: ClaudeRecord, input: HookPayload): void {
  if (!input.prompt) return;
  record.chars = input.prompt.length;

  if (isWatchPrompt(input.prompt)) record.auto = true;
}

function agentFields(record: ClaudeRecord, input: HookPayload): void {
  if (!input.agent_id) return;
  record.agent = input.agent_id.slice(0, 80);

  if (input.agent_type) record.atype = input.agent_type.slice(0, 80);
}

/** The fields only some events carry. */
function eventFields(record: ClaudeRecord, event: ClaudeEvent, input: HookPayload): void {
  if (SESSION_EVENTS.includes(event) && input.session_id) record.session = input.session_id;

  if (event === "UserPromptSubmit") promptFields(record, input);

  if (event === "Notification" && input.notification_type) record.ntype = input.notification_type;

  if (event === "SessionStart" && input.source) record.source = input.source.slice(0, 20);

  if ((event === "PreCompact" || event === "PostCompact") && input.trigger) record.trigger = input.trigger.slice(0, 20);

  if (event === "SubagentStart" || event === "SubagentStop") agentFields(record, input);
}

/** The record for a Claude hook payload, or undefined for an event that is not recorded. */
export function claudeRecord(input: HookPayload, at = Date.now()): ClaudeRecord | undefined {
  const event = CLAUDE_EVENTS.find((e) => e === input.hook_event_name);

  if (!event) return undefined;
  const record: ClaudeRecord = { kind: "claude", at, event };
  toolFields(record, input, TOOL_EVENTS.includes(event) ? input.tool_name : undefined);
  eventFields(record, event, input);

  return record;
}

/** A tool call that has started and not yet finished. */
interface OpenCall {
  at: number;
  tool: string;
  cls?: CommandClass;
  label?: string;
}

function openCall(r: ClaudeRecord): OpenCall {
  const call: OpenCall = { at: r.at, tool: r.tool ?? "?" };

  if (r.cls) call.cls = r.cls;

  if (r.label) call.label = r.label;

  return call;
}

export interface Tally {
  count: number;
  ms: number;
}

/** Check runs of one group: what `just check` costs, however it was invoked. */
export interface GroupTally extends Tally {
  failed: number;
  queuedMs: number;
  cls: CommandClass;
  /** The slowest single run. */
  maxMs: number;
  /** The distinct full command lines, newest first, at most three. */
  fulls: string[];
}

/** A run that ended non-zero on its own; a killed run is not the command's failure. */
export const checkFailed = (r: Pick<CheckRecord, "exit" | "killed">) => r.exit !== 0 && !r.killed;

/** Add a check run to `groups`. */
function addCheck(groups: Record<string, GroupTally>, r: CheckRecord): void {
  const key = r.group ?? r.command;
  const prev: GroupTally = groups[key] ?? { count: 0, ms: 0, failed: 0, queuedMs: 0, cls: r.cls, maxMs: 0, fulls: [] };
  const full = r.full ?? r.command;
  groups[key] = {
    count: prev.count + 1,
    ms: prev.ms + r.runMs,
    failed: prev.failed + (checkFailed(r) ? 1 : 0),
    queuedMs: prev.queuedMs + r.queuedMs,
    cls: r.cls,
    maxMs: Math.max(prev.maxMs, r.runMs),
    fulls: [full, ...prev.fulls.filter((f) => f !== full)].slice(0, 3),
  };
}

/** One repo's check runs, whichever workspace ran them. */
export interface RepoSummary {
  repo: string;
  count: number;
  ms: number;
  queuedMs: number;
  failed: number;
  groups: Record<string, GroupTally>;
}

/** Fold check records from every workspace into one summary per repo. Records need not be sorted. */
export function summarizeRepos(records: readonly HistoryRecord[]): RepoSummary[] {
  const repos = new Map<string, RepoSummary>();

  for (const r of [...records].sort((a, b) => a.at - b.at)) {
    if (r.kind !== "check") continue;
    const t = repos.get(r.repo) ?? { repo: r.repo, count: 0, ms: 0, queuedMs: 0, failed: 0, groups: {} };
    t.count++;
    t.ms += r.runMs;
    t.queuedMs += r.queuedMs;

    if (checkFailed(r)) t.failed++;
    addCheck(t.groups, r);
    repos.set(r.repo, t);
  }

  return [...repos.values()];
}

/** Claude Bash calls of one command label: what it was (`cls`), how often, how long. */
interface CommandTally extends Tally {
  /** Context the calls added (`context` records), summed over the `ctxN` calls that were measured. */
  ctx: number;
  ctxN: number;
  cls: CommandClass;
  failed: number;
  /** The slowest single call. */
  maxMs: number;
}

/** Token totals for a summary, with the context sizes of its turns. */
export interface SummaryTokens extends TokenTotals {
  /** Turns that have a usage record; older history has none. */
  turns: number;
  /** The largest context any turn reached, and the sum of each turn's last-call context (divide by `turns` for the mean). */
  peakContext: number;
  contextSum: number;
  /** Calls made by subagents, a part of `calls`. */
  sidechainCalls: number;
  /** API calls by model. */
  models: Record<string, number>;
}

/** Compactions of Claude's context: how often, why, how big the context was before and after, and how many turns lay between them. */
export interface CompactionStats {
  count: number;
  auto: number;
  manual: number;
  /** Context tokens before and after, summed over the compactions that have both (`measured`); divide for the mean. */
  beforeSum: number;
  afterSum: number;
  measured: number;
  /** Finished turns between one compaction and the next of the same conversation, summed over `gaps` gaps. */
  gapTurns: number;
  gaps: number;
}

const emptyCompaction = (): CompactionStats => ({ count: 0, auto: 0, manual: 0, beforeSum: 0, afterSum: 0, measured: 0, gapTurns: 0, gaps: 0 });

/** Subagents of one type: runs, time, tokens read and written, and cost. */
interface SubagentTally extends Tally {
  /** Input (with cache) plus output tokens of the runs that kept their transcript. */
  tokens: number;
  usd: number;
  /** Runs priced; `usd` is unknown when 0. */
  priced: number;
}

/** The fan-out: subagent runs, their time (they run side by side, so it adds up past the turn time) and their sidechain tokens and cost. */
export interface SubagentStats extends Tally {
  /** Runs whose transcript was read for tokens. */
  measured: number;
  tokens: TokenTotals;
  cost: CostTotals;
  types: Record<string, SubagentTally>;
}

const emptySubagents = (): SubagentStats => ({ count: 0, ms: 0, measured: 0, tokens: emptyTokens(), cost: emptyCost(), types: {} });

/** What the turns that invoked a skill spent: each turn's tokens and cost split equally between the skills it invoked. */
interface SkillCost {
  turns: number;
  /** Input (with cache) plus output tokens. */
  tokens: number;
  output: number;
  usd: number;
  /** Turns whose cost is in `usd`; unknown when 0. */
  priced: number;
}

const emptySummaryTokens = (): SummaryTokens => ({ ...emptyTokens(), turns: 0, peakContext: 0, contextSum: 0, sidechainCalls: 0, models: {} });

/** Notification types that ask the user for something: a permission prompt or an elicitation dialog. */
const BLOCKING_NOTICES = ["permission_prompt", "elicitation_dialog"];

/** The tools that put a question or a plan to the user and wait: their whole call is time blocked on the user. */
const QUESTION_TOOLS: readonly string[] = ["AskUserQuestion", "ExitPlanMode"];

export interface Summary {
  /** `SessionStart` events: a resume, clear or compaction starts one too. */
  sessions: number;
  turns: number;
  /** Prompt to stop, summed. */
  turnMs: number;
  /** Turn time not spent in a tool or blocked on the user. */
  modelMs: number;
  /** Tool time, apart from the time blocked on the user. */
  toolMs: number;
  /** Blocked on the user, kind 1: a permission or elicitation prompt, from the notification to the tool running. */
  permissionMs: number;
  /** Permission and elicitation prompts raised. */
  permissions: number;
  /** Blocked on the user, kind 2: an `AskUserQuestion` or plan approval, the whole call. */
  questionMs: number;
  /** Questions asked through `QUESTION_TOOLS`. */
  questions: number;
  /** How often a person got involved: prompts and their lengths, questions and prompts put to them, and how those went. */
  human: HumanStats;
  /** Blocked on the user, either kind: `permissionMs + questionMs`. The agent could not go on. */
  blockedMs: number;
  /** Idle: the turn ended and nothing is running until someone sends more. Stop to the next prompt, when the gap is at most `awayAfterMs`. */
  idleMs: number;
  /** The same as `idleMs`, kept under its first name for readers of older summaries (and the perf cache). */
  userMs: number;
  /** Gaps between turns longer than `awayAfterMs`: the user left. */
  awayMs: number;
  /** Tool calls in finished turns, and the most in one turn. */
  toolCalls: number;
  maxCallsPerTurn: number;
  /** Tool calls that failed or were denied (`PostToolUseFailure`), in finished turns. */
  toolFailures: number;
  /** Turns cut short: a prompt arrived while the previous turn had not stopped. */
  interrupted: number;
  tools: Record<string, Tally>;
  /** Bash tool time by command class. */
  bash: Partial<Record<CommandClass, Tally>>;
  /** Bash tool time by command label (`bun test`), never the arguments. Calls recorded before labels existed are `(<class>)`. */
  commands: Record<string, CommandTally>;
  /** Skill invocations by skill name. */
  skills: Record<string, Tally>;
  /** `overbridge check` runs by class: count, and run time. */
  checks: Partial<Record<CommandClass, Tally & { failed: number; queuedMs: number }>>;
  /** `overbridge check` runs by group (`check`, `lint`): what the user can optimise. */
  groups: Record<string, GroupTally>;
  tokens: SummaryTokens;
  /** Cost in USD of the turns' tokens at the root config's prices; unknown (`priced` 0) with no price for the model. */
  cost: CostTotals;
  compaction: CompactionStats;
  subagents: SubagentStats;
  /** Tokens and cost by skill name. */
  skillTokens: Record<string, SkillCost>;
}

/** A summary with nothing in it. */
export const emptySummary = (): Summary => ({
  sessions: 0, turns: 0, turnMs: 0, modelMs: 0, toolMs: 0, permissionMs: 0, permissions: 0, questionMs: 0, questions: 0, human: emptyHuman(), blockedMs: 0, idleMs: 0, userMs: 0, awayMs: 0,
  toolCalls: 0, maxCallsPerTurn: 0, toolFailures: 0, interrupted: 0, tools: {}, bash: {}, commands: {}, skills: {}, checks: {}, groups: {}, tokens: emptySummaryTokens(),
  cost: emptyCost(), compaction: emptyCompaction(), subagents: emptySubagents(), skillTokens: {},
});

const addTally = <T>(into: Partial<Record<string, T>>, key: string, t: T, join: (a: T, b: T) => T) => {
  const prev = into[key];
  into[key] = prev ? join(prev, t) : { ...t };
};

const plus = (a: Tally, b: Tally) => ({ count: a.count + b.count, ms: a.ms + b.ms });

/** Add `t` into `into`; a summary from before tokens were kept has none. */
function addSummaryTokens(into: SummaryTokens, t: SummaryTokens | undefined) {
  if (!t) return;
  addTokens(into, t);
  into.turns += t.turns;
  into.contextSum += t.contextSum;
  into.sidechainCalls += t.sidechainCalls;
  into.peakContext = Math.max(into.peakContext, t.peakContext);

  for (const [m, n] of Object.entries(t.models)) into.models[m] = (into.models[m] ?? 0) + n;
}

function addCostTotals(into: CostTotals, c: CostTotals | undefined) {
  if (!c) return;
  into.usd += c.usd;
  into.priced += c.priced;
  into.unpriced += c.unpriced;
}

function addCompaction(into: CompactionStats, c: CompactionStats | undefined) {
  if (!c) return;

  into.count += c.count;
  into.auto += c.auto;
  into.manual += c.manual;
  into.beforeSum += c.beforeSum;
  into.afterSum += c.afterSum;
  into.measured += c.measured;
  into.gapTurns += c.gapTurns;
  into.gaps += c.gaps;
}

function addSubagents(into: SubagentStats, s: SubagentStats | undefined) {
  if (!s) return;
  into.count += s.count;
  into.ms += s.ms;
  into.measured += s.measured;
  addTokens(into.tokens, s.tokens);
  addCostTotals(into.cost, s.cost);

  for (const [k, t] of Object.entries(s.types)) addTally(into.types, k, t, (a, b) => ({ count: a.count + b.count, ms: a.ms + b.ms, tokens: a.tokens + b.tokens, usd: a.usd + b.usd, priced: a.priced + b.priced }));
}

/** Add the counters of `s` into `out`. */
function mergeCounters(out: Summary, s: Summary): void {
out.sessions += s.sessions;
out.turns += s.turns;
out.turnMs += s.turnMs;
out.modelMs += s.modelMs;
out.toolMs += s.toolMs;
out.permissionMs += s.permissionMs;
out.permissions += s.permissions ?? 0;
out.questionMs += s.questionMs ?? 0;
out.questions += s.questions ?? 0;
addHuman(out.human, s.human);
out.blockedMs += s.blockedMs ?? 0;
out.idleMs += s.idleMs ?? s.userMs;
out.userMs += s.userMs;
out.awayMs += s.awayMs;
out.toolCalls += s.toolCalls ?? 0;
out.maxCallsPerTurn = Math.max(out.maxCallsPerTurn, s.maxCallsPerTurn ?? 0);
out.toolFailures += s.toolFailures ?? 0;
out.interrupted += s.interrupted ?? 0;
addSummaryTokens(out.tokens, s.tokens);
addCostTotals(out.cost, s.cost);
addCompaction(out.compaction, s.compaction);
addSubagents(out.subagents, s.subagents);
}

/** Add the keyed tallies of `s` into `out`. */
function mergeTallies(out: Summary, s: Summary): void {
for (const [k, t] of Object.entries(s.skillTokens ?? {})) addTally(out.skillTokens, k, t, (a, b) => ({ turns: a.turns + b.turns, tokens: a.tokens + b.tokens, output: a.output + b.output, usd: a.usd + b.usd, priced: a.priced + b.priced }));

for (const [k, t] of Object.entries(s.tools)) addTally(out.tools, k, t, plus);

for (const [k, t] of Object.entries(s.skills)) addTally(out.skills, k, t, plus);

for (const [k, t] of Object.entries(s.bash)) addTally(out.bash, k, t, plus);

for (const [k, t] of Object.entries(s.commands)) addTally(out.commands, k, t, (a, b): CommandTally => ({ ...plus(a, b), cls: a.cls, failed: a.failed + b.failed, maxMs: Math.max(a.maxMs, b.maxMs), ctx: (a.ctx ?? 0) + (b.ctx ?? 0), ctxN: (a.ctxN ?? 0) + (b.ctxN ?? 0) }));

for (const [k, t] of Object.entries(s.checks)) {
  if (t) addTally(out.checks, k, t, (a, b) => ({ ...plus(a, b), failed: a.failed + b.failed, queuedMs: a.queuedMs + b.queuedMs }));
}

for (const [k, g] of Object.entries(s.groups)) {
  addTally(out.groups, k, g, (a, b): GroupTally => ({ ...plus(a, b), failed: a.failed + b.failed, queuedMs: a.queuedMs + b.queuedMs, cls: a.cls, maxMs: Math.max(a.maxMs ?? 0, b.maxMs ?? 0), fulls: [...new Set([...a.fulls, ...b.fulls])].slice(0, 3) }));
}
}

/** Sum summaries into one: the dashboard over every workspace. Tool time adds across workspaces, which run side by side. */
export function mergeSummaries(list: readonly Summary[]): Summary {
  const out = emptySummary();

  for (const s of list) {
    mergeCounters(out, s);
    mergeTallies(out, s);
  }

  return out;
}

/** A gap between turns longer than this counts as away, not waiting. */
const AWAY_AFTER_MS = 30 * 60_000;

const bump = (t: Tally | undefined, ms: number): Tally => ({ count: (t?.count ?? 0) + 1, ms: (t?.ms ?? 0) + ms });

/** Total length covered by `spans`, counting overlapping time once. */
function unionMs(spans: [number, number][]): number {
  let total = 0;
  let end = -Infinity;

  for (const [from, to] of [...spans].sort((a, b) => a[0] - b[0])) {
    if (to <= end) continue;
    total += to - Math.max(from, end);
    end = to;
  }

  return total;
}

/** What the user was being waited on for, or why nothing ran. */
export const WaitKind = { Permission: "permission", Question: "question", Idle: "idle", Away: "away" } as const;

export type WaitKind = (typeof WaitKind)[keyof typeof WaitKind];

/** An interval with nothing running for want of the user: `permission` and `question` block a turn; `idle` and `away` are the gap before it. */
interface WaitSpan {
  kind: WaitKind;
  start: number;
  end: number;
  /** The tool the prompt was for. */
  tool?: string;
}

/** One tool call in a turn. */
interface ToolSpan {
  tool: string;
  start: number;
  end: number;
  failed: boolean;
  cls?: CommandClass;
  label?: string;
  /** What the call returned, in characters (stdout, stderr) and stdout lines; absent when the record did not say. */
  outChars?: number;
  errChars?: number;
  outLines?: number;
  /** Why the call failed, as a fixed class (`failureClass`). */
  fail?: string;
}

/** One finished turn: prompt to stop. */
export interface TurnRow {
  /** 1-based, among the workspace's finished turns in the window. */
  index: number;
  session?: string;
  start: number;
  end: number;
  durationMs: number;
  /** Tool time (calls overlapping count once), apart from the time blocked on the user. */
  toolMs: number;
  permissionMs: number;
  questionMs: number;
  /** Duration not spent in a tool or blocked on the user. */
  workingMs: number;
  calls: ToolSpan[];
  /** Waits inside the turn. */
  waits: WaitSpan[];
  /** The gap between the previous stop and this prompt, `idle` or `away`; none for a session's first turn. */
  before?: WaitSpan;
  /** The prompt arrived while the previous turn had not stopped. */
  interruptedBefore: boolean;
  usage?: UsageRecord;
  /** The turn's tokens priced at the root config's prices; absent when it has no usage or a model has no price. */
  costUsd?: number;
}

/** One compaction: when, why, and what it did to the context. */
interface CompactionRow {
  at: number;
  session?: string;
  trigger?: string;
  /** Context tokens before and after, when the transcript recorded them. */
  before?: number;
  after?: number;
  /** Finished turns since the conversation's previous compaction; absent for its first. */
  turnsSincePrevious?: number;
}

/** One subagent run. */
export interface SubagentRow {
  agent: string;
  type?: string;
  /** Epoch ms; absent when its `SubagentStart` was not recorded. */
  start?: number;
  end: number;
  durationMs?: number;
  usage?: TurnUsage;
  costUsd?: number;
}

/** What one turn has gathered so far. */
interface TurnAcc {
  calls: ToolSpan[];
  waits: WaitSpan[];
  spans: [number, number][];
  permissionMs: number;
  questionMs: number;
  interruptedBefore: boolean;
}

const freshTurn = (): TurnAcc => ({ calls: [], waits: [], spans: [], permissionMs: 0, questionMs: 0, interruptedBefore: false });

/** A workspace's records, folded. */
export interface Folded {
  summary: Summary;
  turns: TurnRow[];
  compactions: CompactionRow[];
  subagents: SubagentRow[];
}

/** Everything one fold of a workspace's records has gathered so far. */
interface FoldState {
  s: Summary;
  turns: TurnRow[];
  compactions: CompactionRow[];
  subagents: SubagentRow[];
  started: Map<string, { at: number; type?: string }>;
  /** Finished turns since the conversation's last compaction; undefined before its first. */
  sinceCompact: number | undefined;
  measuredFrom: number;
  turnStart: number | undefined;
  lastStop: number | undefined;
  notifiedAt: number | undefined;
  session: string | undefined;
  before: WaitSpan | undefined;
  cur: TurnAcc;
  open: Map<string, OpenCall>;
  /** Parallel tool calls overlap, so tool time is the union of the intervals, not their sum. */
  spans: [number, number][];
  /** What each call added to the context: written after its turn's Stop, so read ahead. */
  added: Map<string, number>;
  awayAfterMs: number;
  prices: PriceTable | undefined;
}

type EventFold = (st: FoldState, r: ClaudeRecord) => void;

function newFoldState(records: readonly HistoryRecord[], awayAfterMs: number, prices: PriceTable | undefined): FoldState {
  const added = new Map<string, number>();

  for (const r of records) if (r.kind === "context") for (const c of r.calls) if (c.added !== undefined) added.set(c.id, c.added);

  return {
    s: emptySummary(),
    turns: [],
    compactions: [],
    subagents: [],
    started: new Map(),
    sinceCompact: undefined,
    measuredFrom: 0,
    turnStart: undefined,
    lastStop: undefined,
    notifiedAt: undefined,
    session: undefined,
    before: undefined,
    cur: freshTurn(),
    open: new Map(),
    spans: [],
    added,
    awayAfterMs,
    prices,
  };
}

function foldCheck(st: FoldState, r: CheckRecord): void {
  const { s } = st;
  const prev = s.checks[r.cls];
  s.checks[r.cls] = { ...bump(prev, r.runMs), failed: (prev?.failed ?? 0) + (checkFailed(r) ? 1 : 0), queuedMs: (prev?.queuedMs ?? 0) + r.queuedMs };
  addCheck(s.groups, r);
}

const subagentTally = (s: Summary, type: string): SubagentTally => (s.subagents.types[type] ??= { count: 0, ms: 0, tokens: 0, usd: 0, priced: 0 });

function foldSubagentUsage(st: FoldState, r: SubagentRecord): void {
  const { s } = st;
  const row = st.subagents.find((x) => x.agent === r.agent) ?? addSubagentRow(st.subagents, r.agent, r.at, r.atype);
  const cost = usageCost(r.usage, st.prices);
  row.usage = r.usage;

  if (cost !== undefined) row.costUsd = cost;
  const t = subagentTally(s, row.type ?? r.atype ?? "unknown");
  s.subagents.measured++;
  addTokens(s.subagents.tokens, r.usage);
  addCost(s.subagents.cost, cost);
  t.tokens += contextOf(r.usage) + r.usage.output;

  if (cost !== undefined) {
    t.usd += cost;
    t.priced++;
  }
}

/** Split a turn's cost equally between the skills it invoked. */
function addSkillCosts(s: Summary, turn: TurnRow, r: UsageRecord, cost: number | undefined): void {
  const skills = [...new Set(turn.calls.flatMap((c) => (c.tool === "Skill" && c.label ? [c.label] : [])))];

  for (const name of skills) {
    const k = (s.skillTokens[name] ??= { turns: 0, tokens: 0, output: 0, usd: 0, priced: 0 });
    k.turns++;
    k.tokens += (contextOf(r) + r.output) / skills.length;
    k.output += r.output / skills.length;

    if (cost !== undefined) {
      k.usd += cost / skills.length;
      k.priced++;
    }
  }
}

/** The compactions this turn's transcript lines recorded fill in the PreCompact rows, oldest first. */
function foldCompactionNotes(st: FoldState, notes: NonNullable<UsageRecord["compactions"]>): void {
  const { s } = st;

  for (const note of notes) {
    const row = st.compactions.slice(st.measuredFrom).find((c) => c.before === undefined && c.after === undefined);
    st.measuredFrom = row ? st.compactions.indexOf(row) + 1 : st.measuredFrom;

    if (row) {
      if (note.before !== undefined) row.before = note.before;

      if (note.after !== undefined) row.after = note.after;

      if (!row.trigger && note.trigger) row.trigger = note.trigger;
    }

    if (note.before !== undefined && note.after !== undefined) {
      s.compaction.beforeSum += note.before;
      s.compaction.afterSum += note.after;
      s.compaction.measured++;
    }
  }
}

function addTurnTokens(t: SummaryTokens, r: UsageRecord): void {
  addTokens(t, r);
  t.turns++;
  t.contextSum += r.lastContext;
  t.peakContext = Math.max(t.peakContext, r.peakContext);
  t.sidechainCalls += r.sidechainCalls;

  for (const [m, n] of Object.entries(r.models)) t.models[m] = (t.models[m] ?? 0) + n;
}

function foldUsage(st: FoldState, r: UsageRecord): void {
  const { s } = st;
  const last = st.turns[st.turns.length - 1];
  const cost = usageCost(r, st.prices);
  const hasCalls = r.calls > 0;

  // a chunk of transcript with only a compaction boundary has no calls: it is no turn and no cost
  if (hasCalls) addCost(s.cost, cost);

  // written right after the Stop it belongs to
  if (hasCalls && last && !last.usage && r.at >= last.end) {
    last.usage = r;

    if (cost !== undefined) last.costUsd = cost;
    addSkillCosts(s, last, r, cost);
  }

  foldCompactionNotes(st, r.compactions ?? []);

  if (hasCalls) addTurnTokens(s.tokens, r);
}

function foldPreCompact(st: FoldState, r: ClaudeRecord): void {
  const { s } = st;
  const row: CompactionRow = { at: r.at };
  const trigger = r.trigger;

  if (st.session) row.session = st.session;

  if (trigger) row.trigger = trigger;

  if (st.sinceCompact !== undefined) {
    row.turnsSincePrevious = st.sinceCompact;
    s.compaction.gapTurns += st.sinceCompact;
    s.compaction.gaps++;
  }

  s.compaction.count++;

  if (trigger === "auto") s.compaction.auto++;
  else if (trigger === "manual") s.compaction.manual++;
  st.compactions.push(row);
  st.sinceCompact = 0;
}

function foldSubagentStart(st: FoldState, r: ClaudeRecord): void {
  if (r.agent) st.started.set(r.agent, r.atype ? { at: r.at, type: r.atype } : { at: r.at });
}

function foldSubagentStop(st: FoldState, r: ClaudeRecord): void {
  if (!r.agent) return;
  const { s } = st;
  const begun = st.started.get(r.agent);
  st.started.delete(r.agent);
  // the subagent's usage record can sort before its stop when both share a timestamp
  const type0 = r.atype ?? begun?.type;
  const row = st.subagents.find((x) => x.agent === r.agent) ?? addSubagentRow(st.subagents, r.agent, r.at, type0);

  if (!row.type && type0) row.type = type0;

  if (begun) {
    row.start = begun.at;
    row.durationMs = Math.max(0, r.at - begun.at);
  }

  const t = subagentTally(s, row.type ?? "unknown");
  s.subagents.count++;
  t.count++;

  if (row.durationMs !== undefined) {
    s.subagents.ms += row.durationMs;
    t.ms += row.durationMs;
  }
}

function foldSession(st: FoldState, r: ClaudeRecord): void {
  if (r.event === "SessionStart") st.s.sessions++;

  // a new conversation starts its compaction count over; a resume or a compaction continues it
  if (r.event === "SessionStart" && (r.source === "startup" || r.source === "clear")) st.sinceCompact = undefined;
  st.turnStart = st.lastStop = st.notifiedAt = st.before = undefined;
  st.session = r.session ?? st.session;
  st.open.clear();
}

function foldPrompt(st: FoldState, r: ClaudeRecord): void {
  const { s } = st;
  st.before = undefined;
  const interrupted = st.turnStart !== undefined;

  if (interrupted) s.interrupted++;

  if (st.lastStop !== undefined) {
    const gap = r.at - st.lastStop;
    const kind = gap <= st.awayAfterMs ? WaitKind.Idle : WaitKind.Away;

    if (kind === WaitKind.Idle) s.idleMs += gap;
    else s.awayMs += gap;
    st.before = { kind, start: st.lastStop, end: r.at };
  }

  addPrompt(s.human, r.chars, r.auto === true);
  st.turnStart = r.at;
  st.session = r.session ?? st.session;
  st.lastStop = st.notifiedAt = undefined;
  st.cur = { ...freshTurn(), interruptedBefore: interrupted };
  st.open.clear();
}

function foldPreTool(st: FoldState, r: ClaudeRecord): void {
  if (st.turnStart === undefined) return;

  if (r.id) st.open.set(r.id, openCall(r));

  if (r.tool !== undefined && QUESTION_TOOLS.includes(r.tool)) st.s.human.questionsAsked++;
}

function foldNotification(st: FoldState, r: ClaudeRecord): void {
  // only a prompt for the user is a wait (an idle or auth notice is not), and none after the turn ended
  if (st.turnStart !== undefined && st.notifiedAt === undefined && (r.ntype === undefined || BLOCKING_NOTICES.includes(r.ntype))) {
    st.notifiedAt = r.at;
    st.s.human.permissionsAsked++;
  }
}

function toolSpan(begun: OpenCall, r: ClaudeRecord, failed: boolean): ToolSpan {
  const call: ToolSpan = { tool: begun.tool, start: begun.at, end: r.at, failed };

  if (begun.cls) call.cls = begun.cls;

  if (begun.label) call.label = begun.label;

  // the hook measures a failure's error text as out; it is not what the call returned
  if (!failed && r.out !== undefined) call.outChars = r.out;

  if (!failed && r.err !== undefined) call.errChars = r.err;

  if (!failed && r.lines !== undefined) call.outLines = r.lines;

  if (r.fail !== undefined) call.fail = r.fail;

  return call;
}

/** The whole call is the user answering; a prompt raised inside it is the same wait, and not a permission asked. */
function foldQuestionEnd(st: FoldState, begun: OpenCall, r: ClaudeRecord, failed: boolean): void {
  const { s } = st;
  const ms = Math.max(0, r.at - begun.at);

  if (st.notifiedAt !== undefined && st.notifiedAt >= begun.at) s.human.permissionsAsked--;
  st.notifiedAt = undefined;
  s.questionMs += ms;
  s.questions++;

  if (failed) s.human.questionsDeclined++;
  else s.human.questionsAnswered++;
  st.cur.questionMs += ms;
  st.cur.waits.push({ kind: WaitKind.Question, start: begun.at, end: r.at, tool: begun.tool });
  s.tools[begun.tool] = bump(s.tools[begun.tool], 0);
}

/** A permission prompt raised during this call is time waiting on the user, not in the tool: returns that wait. */
function foldPermissionWait(st: FoldState, begun: OpenCall, r: ClaudeRecord, failed: boolean): number {
  const raisedAt = st.notifiedAt;

  if (raisedAt === undefined || raisedAt < begun.at) return 0;
  const { s } = st;
  const wait = r.at - raisedAt;
  s.permissions++;

  if (failed) s.human.permissionsDeclined++;
  else s.human.permissionsAnswered++;
  s.permissionMs += wait;
  st.cur.permissionMs += wait;
  st.cur.waits.push({ kind: WaitKind.Permission, start: raisedAt, end: r.at, tool: begun.tool });

  return wait;
}

function foldBashCommand(st: FoldState, begun: OpenCall & { cls: CommandClass }, id: string, ms: number, failed: boolean): void {
  const { s } = st;
  s.bash[begun.cls] = bump(s.bash[begun.cls], ms);
  const key = begun.label ?? `(${begun.cls})`;
  const prev = s.commands[key];
  const grew = st.added.get(id);

  s.commands[key] = { ...bump(prev, ms), cls: begun.cls, failed: (prev?.failed ?? 0) + (failed ? 1 : 0), maxMs: Math.max(prev?.maxMs ?? 0, ms), ctx: (prev?.ctx ?? 0) + (grew ?? 0), ctxN: (prev?.ctxN ?? 0) + (grew === undefined ? 0 : 1) };
}

function foldToolEnd(st: FoldState, r: ClaudeRecord): void {
  const begun = r.id ? st.open.get(r.id) : undefined;

  if (!begun || r.id === undefined) return;
  const { s } = st;
  st.open.delete(r.id);
  const failed = r.event === "PostToolUseFailure";
  st.cur.calls.push(toolSpan(begun, r, failed));

  if (QUESTION_TOOLS.includes(begun.tool)) {
    foldQuestionEnd(st, begun, r, failed);

    return;
  }

  const wait = foldPermissionWait(st, begun, r, failed);
  st.notifiedAt = undefined;
  const ms = Math.max(0, r.at - begun.at - wait);
  st.spans.push([begun.at, begun.at + ms]);
  st.cur.spans.push([begun.at, begun.at + ms]);
  s.tools[begun.tool] = bump(s.tools[begun.tool], ms);

  if (begun.cls) foldBashCommand(st, { ...begun, cls: begun.cls }, r.id, ms, failed);

  if (begun.tool === "Skill" && begun.label) s.skills[begun.label] = bump(s.skills[begun.label], ms);
}

function foldStop(st: FoldState, r: ClaudeRecord): void {
  if (st.turnStart !== undefined) {
    const { s, cur } = st;
    const durationMs = r.at - st.turnStart;
    const toolMs = unionMs(cur.spans);
    s.turns++;
    s.turnMs += durationMs;
    st.lastStop = r.at;

    if (st.sinceCompact !== undefined) st.sinceCompact++;
    s.toolCalls += cur.calls.length;
    s.maxCallsPerTurn = Math.max(s.maxCallsPerTurn, cur.calls.length);
    s.toolFailures += cur.calls.filter((c) => c.failed).length;

    const row: TurnRow = {
      index: st.turns.length + 1,
      start: st.turnStart,
      end: r.at,
      durationMs,
      toolMs,
      permissionMs: cur.permissionMs,
      questionMs: cur.questionMs,
      workingMs: Math.max(0, durationMs - toolMs - cur.permissionMs - cur.questionMs),
      calls: cur.calls,
      waits: cur.waits,
      interruptedBefore: cur.interruptedBefore,
    };

    const sid = r.session ?? st.session;

    if (sid) row.session = sid;

    if (st.before) row.before = st.before;
    st.turns.push(row);
  }

  st.turnStart = st.notifiedAt = st.before = undefined;
  st.open.clear();
}

const noFold: EventFold = () => undefined;

const EVENT_FOLDS: Record<ClaudeEvent, EventFold> = {
  PreCompact: foldPreCompact,
  PostCompact: noFold,
  SubagentStart: foldSubagentStart,
  SubagentStop: foldSubagentStop,
  SessionStart: foldSession,
  SessionEnd: foldSession,
  UserPromptSubmit: foldPrompt,
  PreToolUse: foldPreTool,
  Notification: foldNotification,
  PostToolUse: foldToolEnd,
  PostToolUseFailure: foldToolEnd,
  Stop: foldStop,
};

function foldRecord(st: FoldState, r: HistoryRecord): void {
  switch (r.kind) {
    case "check":
      foldCheck(st, r);
      break;
    case "subagent":
      foldSubagentUsage(st, r);
      break;
    case "usage":
      foldUsage(st, r);
      break;
    case "claude":
      EVENT_FOLDS[r.event](st, r);
      break;
    default:
      break;
  }
}

/** A workspace's records folded into time totals and its turns. Records need not be sorted. */
export function foldHistory(records: readonly HistoryRecord[], awayAfterMs = AWAY_AFTER_MS, prices?: PriceTable): Folded {
  const st = newFoldState(records, awayAfterMs, prices);

  for (const r of [...records].sort((a, b) => a.at - b.at)) foldRecord(st, r);

  const { s } = st;
  s.toolMs = unionMs(st.spans);
  s.blockedMs = s.permissionMs + s.questionMs;
  s.userMs = s.idleMs;
  s.modelMs = Math.max(0, s.turnMs - s.toolMs - s.blockedMs);

  return { summary: s, turns: st.turns, compactions: st.compactions, subagents: st.subagents };
}

/** Add a subagent's row; a stop seen after its tokens (or tokens with no stop) still has one row per agent. */
function addSubagentRow(rows: SubagentRow[], agent: string, end: number, type?: string): SubagentRow {
  const row: SubagentRow = { agent, end };

  if (type) row.type = type;
  rows.push(row);

  return row;
}

/** Fold a workspace's records into time totals. Records need not be sorted. */
export const summarize = (records: readonly HistoryRecord[], awayAfterMs = AWAY_AFTER_MS, prices?: PriceTable): Summary => foldHistory(records, awayAfterMs, prices).summary;
