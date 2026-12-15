/**
 * Claude Code PreToolUse hook. Installed into every workspace's
 * .claude/settings.json; keeps a workspace Claude inside its workspace and
 * routes branch changes through `overbridge checkout` so claims stay authoritative.
 * An orchestration tab's Claude gets the stricter `checkOrchestrator` (guard-orchestrator.ts) instead.
 *
 * Exit 2 blocks the tool call and shows stderr to Claude. Under agy (`guard --agy`) the payload is translated
 * from agy's shape first; a deny is agy's JSON decision on stdout and an allow prints nothing.
 */
import { homedir } from "node:os";
import { join, relative, resolve } from "node:path";
import { agyToolDecision, fromAgy, UNREADABLE_TOOL } from "./agy-hook";
import { recordHook } from "./agent-hook";
import { guardDenial, recordDenial } from "./denial";
import { AgentKind } from "./agent-kind";
import { commandInvocations } from "./check-scope";
import { checkWaitRefusal } from "./check-wait";
import { suggestCheck } from "./check-suggest";
import { runnerRefusal } from "./runner-ban";
import { titleRefusal } from "./title-limit";
import { checkOrchestrator } from "./guard-orchestrator";
import { PROPOSE_CALL, rootConfigOf, WORKSPACE_PROPOSE_HINT } from "./propose-hint";
import { isJsonString, type JsonObject, stringField } from "./json";
import { currentWorkspace, isInside, metaDir, ORCHESTRATION_ENV, realPath, root, silenceLegacyWarnings } from "./paths";
import type { GuardConfig, NativeToolsConfig } from "./project-config";
import { guardLayersOf, type LayersOf } from "./guard-config";
import { backtickedData, cdTarget, pathView, shellView } from "./shell-view";
import { readState } from "./state";
import { hookWorkspace, NO_TIMER, recordHookTiming, startHookTimer, type HookTimer } from "./hook-timing";
import type { HookOutcome } from "./history";
import { fileStore, ghNudge } from "./gh-nudge";
import { mcpLoaded, nativeVerdictFor, overbridgeCalls } from "./native-guard";
import { wrapperRefusal } from "./wrapper-refusal";
import { allowOutput, rmTargetOfCommand, rmTargetOfTool, rmVerdict } from "./rm-allow";
import type { NativePolicy } from "./native-tools";
import { ASK_TOOL } from "./ask-rule";
import { isAdmin } from "./admin";
import { awaitsLocalReview, hasPr } from "./cleanup-mark";
import { asksToShip, SHIP_ASK_REASON } from "./ship-ask";
import { shadowWanted, spawnShadow } from "./guard-shadow";
import type { RustMode } from "./project-config";

/** `agent_cwd` is set for agy, whose tool calls can name their own folder in `cwd`; the workspace comes from it. */
export type HookInput = { hook_event_name?: string; cwd?: string; agent_cwd?: string; tool_name?: string; tool_input?: JsonObject };

/** `extra` is the root config's `guard` block: more paths to read and more commands to block. */
export type GuardCtx = { root: string; ws: string; home: string; extra?: GuardConfig; checkWake?: boolean; agent?: AgentKind; /** The repos the workspace holds, for the check command the guard suggests. */ repos?: readonly string[]; /** The workspace is a review environment: someone else's PR, where nothing is posted without the user. */ review?: boolean; /** The per-item `gh` read nudge: given the command with its data dropped and as typed, a reason to refuse it with the bulk command, or undefined. Unset: no nudge. */ ghNudge?: (view: string, raw: string) => string | undefined; /** `overbridge` through Bash: refused (ban) or advised (nudge) in favour of the native tools. Unset: left alone. */ native?: { policy: NativePolicy; advise: (text: string) => void }; shipAsk?: boolean };


const WRITE_TOOLS = new Set(["Write", "Edit", "MultiEdit", "NotebookEdit"]);
const READ_TOOLS = new Set(["Read", "Glob", "Grep", "LS"]);
const PATH_KEYS = ["file_path", "path", "notebook_path"];

// `git`, optionally followed by global options like `-C dir` or `--no-pager`.
const GIT = String.raw`\bgit(?:\s+(?:-[cC]\s+\S+|--?[\w.-]+(?:=\S+)?))*\s+`;

// Command position: start of line, or after a separator, subshell or backtick; optional path prefix.
const CMD = String.raw`(?:^|[;&|(\x60\n])\s*(?:\S*/)?`;

// `gh stack`, or its default `gs` shell alias in command position.
const GH_STACK = CMD + String.raw`(?:gh\s+stack|gs)\s+`;
const END =String.raw`(?![^;&|\n]*\s--(?:\s|$))`; // no ` -- ` (pathspec) later in the same command

/** Shell rules for agy workspaces only. Best effort: the guard's own config lives in `.agents/hooks.json`, which every launch rewrites. */
const AGY_BASH_RULES: [RegExp, string][] = [
  [/\.agents\b[\s\S]*\b(?:hooks|skills)\.json\b|\b(?:hooks|skills)\.json\b[\s\S]*\.agents\b|\bcd\s+\S*\.agents\b/, "workspace .agents config is managed by overbridge"],
  [
    new RegExp(CMD + String.raw`(?:rm|rmdir|mv|cp|ln|chmod|chown|touch|truncate|tee|install|sed\s+-i|perl\s+-p?i)\b[^;&|\n]*(?:^|[\s/'"=])\.agents\b|>\s*['"]?\S*\.agents\b`),
    "workspace .agents config is managed by overbridge",
  ],
];

/** Commands that block on CI. Nothing waits on CI: an agent stops after the push and the watch takes every PR it owns. */
const CI_WAIT_REASON =
  "nothing waits on CI: push, make sure the PR is open and everything is pushed, then stop. overbridge's watch brings this workspace back when CI fails on any of its PRs (every layer of a stack), a conflict appears or a review bot comments. `overbridge pr-checks` (the `pr_checks` tool) reads the checks once";

/** Whether `cmd` blocks on CI, found with the quote-aware parser (wrappers such as `timeout`, `command` and `sh -c` unwrapped). */
function waitsOnCi(cmd: string): boolean {
  return commandInvocations(cmd).some((inv) => {
    // `gh -R o/r pr checks`: drop the repo flag and its value
    const words = inv.args.filter((a, i) => !(a === "-R" || a === "--repo" || inv.args[i - 1] === "-R" || inv.args[i - 1] === "--repo" || a.startsWith("--repo=")));
    const isCiWait = (inv.program === "overbridge" || inv.program === "ws") && words[0] === "ci" && words[1] === "wait";
    const isChecksWatch = inv.program === "gh" && words[0] === "pr" && words[1] === "checks" && words.includes("--watch");
    const isRunWatch = inv.program === "gh" && words[0] === "run" && words[1] === "watch";

    return isCiWait || isChecksWatch || isRunWatch;
  });
}

const BASH_RULES: [RegExp, string][] = [
  [new RegExp(GIT + String.raw`switch\b`), "branch changes go through `overbridge checkout <repo> <branch|#pr>`, not `git switch`"],
  [
    // `--ours`/`--theirs` take a side of a conflict in a file: no branch changes
    new RegExp(GIT + String.raw`checkout\b(?![^;&|\n]*\s--(?:ours|theirs)\b)` + END),
    "branch changes go through `overbridge checkout <repo> <branch|#pr>`; to discard file changes use `git restore <path>` or `git checkout -- <path>`",
  ],
  [/\bgh\s+pr\s+checkout\b/, "use `overbridge checkout <repo> #<number>` so the PR is claimed for this workspace"],
  [
    // a loop keyword in command position (so a commit message saying "wait for it" never matches), a `do` and a `sleep` somewhere (a poll, not a plain loop over items), and a gh read or run after it
    new RegExp(CMD + String.raw`(?:for\s+\S+\s+in|while|until)\b(?=[\s\S]*\bdo\b)(?=[\s\S]*\bsleep\b)[\s\S]*\bgh\s+(?:pr|api|run)\b`),
    "do not poll GitHub in a shell loop: push, make sure the PR is open and everything is pushed, then stop and let overbridge's watch take the PR; `overbridge pr-checks` reads the checks once",
  ],
  [
    new RegExp(GH_STACK + String.raw`checkout\b`),
    "use `overbridge checkout <repo> #<pr>`; it claims the whole stack and runs `gh stack checkout` for stacked PRs",
  ],
  [
    new RegExp(GH_STACK + String.raw`trunk\b`),
    "the trunk is shared across workspaces; stay on stack layers (`gh stack bottom`) or `overbridge release <repo>`",
  ],
  [
    // Allow list: every other subcommand (unstack, modify, link, merge, switch...) rewrites or deletes stacks
    // across workspaces, or is interactive. Leading flags are skipped, so `-R x unstack` cannot hide the subcommand (a flag value then reads as an unknown word and blocks); a bare flag (`--version`, `--help`) passes; a quoted or expanded word (`"link"`, `$x`) is not a known subcommand, so it is blocked.
    new RegExp(GH_STACK + String.raw`(?:-\S*\s+)*(?!(?:init|add|up|down|top|bottom|push|submit|rebase|sync|view)\b)[^\s-]`),
    "only `gh stack init/add/up/down/top/bottom/push/submit/rebase/sync/view` are allowed here; ask the user to run other stack commands",
  ],
  [new RegExp(GIT + String.raw`worktree\b(?!\s+list\b)`), "worktrees are managed by overbridge; `git worktree list` and `overbridge worktree ls` read them, `overbridge scratch-tree <repo> <rev>` makes a throwaway one, anything else is the user's"],
  [new RegExp(CMD + String.raw`(?:overbridge|ws)\s+watch\s+(?:wake|toggle)\b`), "waking or pausing a watched PR is the user's, from the @prs tab"],
  [new RegExp(String.raw`\b(?:overbridge|ws)\s+review\s+(?:post|approve|toggle|dismiss)\b`), "posting, approving and dismissing a review are the user's: hold the feedback with `overbridge review hold` and stop"],
  [new RegExp(CMD + String.raw`(?:overbridge|ws)\s+guard\s+(?:apply|reject)\b`), "applying or rejecting a rule change is the user's: propose it with " + PROPOSE_CALL + " and the user decides"],
  [new RegExp(CMD + String.raw`(?:overbridge|ws)\s+admin\b`), "an admin workspace is started by the user, not by an agent"],
  [new RegExp(String.raw`\b(?:overbridge|ws)\s+request\s+(?:approve|deny|revoke|ls|show|grants)\b`), "approving, denying and listing requests are the user's: ask with `overbridge request --why <reason> -- <argv...>` and wait"],
  [new RegExp(CMD + String.raw`(?:overbridge|ws)\s+(?:new|rm|up|claude|send|init|layout|spinup|checks|config\s+set|mods\s+(?:install|update|rm))\b`),"workspace admin commands are for the user, not a workspace Claude"],
  [
    new RegExp(CMD + String.raw`(?:overbridge|ws)\s+relaunch\b[^;&|\n]*\s['"]?(?:--env\b|--['"]?(?:\s|$))`),
    "an agent can relaunch only with --no-code-mode and --chrome; --env and agent arguments are for the user",
  ],
];

// Absolute, home-relative or parent-relative path tokens in a shell command.
const PATH_TOKEN = /(?:^|[\s=:'"(<>])((?:~|\.\.|\/)[^\s'";|&()<>]*)/g;

/** Returns a reason to block the call, or undefined to allow it. */
export function check(input: HookInput, ctx: GuardCtx): string | undefined {
  const rootPath = realPath(ctx.root);
  const wsPath = realPath(join(ctx.root, ctx.ws));
  // the workspace's own scratch folder in the meta dir (its TMPDIR): the one place under the root, outside the workspace, it may use
  // granted only when not reached through a symlink: `tmp/ws1 -> ws2` would otherwise hand ws1 the other workspace's scratch
  const tmpExpected = join(rootPath, ".overbridge", "tmp", ctx.ws);
  const tmpPath = realPath(join(ctx.root, ".overbridge", "tmp", ctx.ws)) === tmpExpected ? tmpExpected : undefined;
  const inTmp = (abs: string) => tmpPath !== undefined && isInside(abs, tmpPath);
  const cwd = input.cwd ?? wsPath;
  const tool = input.tool_name ?? "";
  const ti = input.tool_input ?? {};

  const expandIn = (dir: string, p: string) => realPath(resolve(dir, p === "~" || p.startsWith("~/") ? join(ctx.home, p.slice(1)) : p));

  const expand = (p: string) => expandIn(cwd, p);

  const readable = (ctx.extra?.readPaths ?? []).map(expand);

  // the read tools may open the root config.yml, so an agent can write a proposal's diff against it; Bash never may, and a review environment never does
  const rootConfig = rootConfigOf(ctx.root);
  const readsRootConfig = ctx.extra?.readRootConfig !== false && ctx.review !== true;

  // Under the root but outside this workspace. `read-paths` only ever relaxes reads, never writes.
  const foreign = (abs: string) =>
    isInside(abs, rootPath) && !isInside(abs, wsPath) && !inTmp(abs) && !readable.some((dir) => isInside(abs, dir));

  if (tool === UNREADABLE_TOOL) return stringField(ti, "reason") ?? "overbridge cannot read this agy tool call";

  if (tool === ASK_TOOL && ctx.shipAsk === true && asksToShip(ti)) {
    return SHIP_ASK_REASON;
  }

  if (WRITE_TOOLS.has(tool) || READ_TOOLS.has(tool)) {
    const listed = Array.isArray(ti.paths) ? ti.paths.filter(isJsonString) : [];

    const paths = [
      ...PATH_KEYS.flatMap((k) => {
        const value = stringField(ti, k);

        return value ? [value] : [];
      }),
      ...listed,
    ];

    const pattern = stringField(ti, "pattern");

    if (tool === "Glob" && pattern && /^[~/]/.test(pattern)) paths.push(pattern);

    for (const p of paths) {
      const abs = expand(p);

      if (WRITE_TOOLS.has(tool)) {
        if (!isInside(abs, wsPath) && !inTmp(abs)) {
          return `${tool} on ${abs} is outside workspace ${ctx.ws} (${wsPath})${abs === rootConfig ? `. ${WORKSPACE_PROPOSE_HINT}` : ""}`;
        }

        if (isInside(abs, join(wsPath, ".claude"))) return "workspace .claude config is managed by overbridge";

        if (isInside(abs, join(wsPath, ".agents"))) return "workspace .agents config is managed by overbridge";
      } else if (foreign(abs) && !(readsRootConfig && abs === rootConfig)) {
        return `${abs} is outside workspace ${ctx.ws}; only ${wsPath} is accessible`;
      }
    }

    return;
  }

  if (tool === "Bash") {
    // the folder the command runs in, whole: the token scan below stops at a space in it
    if (foreign(expand(cwd))) return `${expand(cwd)} is outside workspace ${ctx.ws}; only ${wsPath} is accessible`;

    if (ctx.agent === AgentKind.Agy && isInside(expand(cwd), join(wsPath, ".agents"))) return "workspace .agents config is managed by overbridge";

    // a script's string literals (agy's run_workflow) are each checked as a command of their own, so anchored rules see them
    const literals = Array.isArray(ti.commands) ? ti.commands.filter(isJsonString) : [];

    for (const [i, each] of [String(ti.command ?? ""), ...literals].entries()) {
      // only the Bash command is shell text; an agy script literal keeps every string visible
      const isBashCommand = i === 0;
      const reason = shellReason(each.replace(/\$\{?HOME\}?/g, ctx.home), { ctx, wsPath, expand, expandIn, foreign, cwd: expand(cwd) }, isBashCommand);

      if (reason) {
        return reason;
      }
    }

    if (!ctx.checkWake) {
      return undefined;
    }

    const background = ti.run_in_background === true;

    return [String(ti.command ?? ""), ...literals].map((each) => checkWaitRefusal(shellView(each), background)).find((reason) => reason !== undefined);
  }
}

/** What `shellReason` needs from `check`: the guard's context, path expansion from the call's cwd, and the foreign-path test. */
interface ShellScope {
  ctx: GuardCtx;
  wsPath: string;
  expand: (p: string) => string;
  /** `expand` from another folder: where a `cd` in the command leads. */
  expandIn: (dir: string, p: string) => string;
  foreign: (abs: string) => boolean;
  /** The folder the command runs in. */
  cwd: string;
}

/**
 * What a review environment's agent may run against GitHub: reads. Any other `gh` subcommand, any `gh api` that writes and `git push`
 * are blocked, wherever they sit in the command (a `bash -c '...'` or `env` wrapper included), so the user alone decides what leaves.
 */
const GH_READS = String.raw`(?:pr\s+(?:view|diff|checks|list|status)|issue\s+(?:view|list|status)|repo\s+view|search\b|auth\s+status|--version|--help|api\b)`;
const GH_API_WRITE = String.raw`\bgh\s+api\b(?=[^;&|\n]*(?:\s(?:-X|--method)[\s=]*['"]?(?:POST|PUT|PATCH|DELETE)\b|\s(?:-f|-F|--field|--raw-field|--input)\b|graphql[^;&|\n]*mutation))`;
const REVIEW_BLOCK = "this is a review environment: nothing is posted, pushed or changed on GitHub. Hold the feedback with `overbridge review hold`; the user posts it";

const GH_WRITES: [RegExp, string][] = [
  [new RegExp(String.raw`\bgh\s+(?!${GH_READS})`), REVIEW_BLOCK],
  [new RegExp(GH_API_WRITE, "i"), REVIEW_BLOCK],
  [new RegExp(GIT + String.raw`push\b`), REVIEW_BLOCK],
];

/** Why the shell command `cmd` is blocked, by the branch, admin and deny rules and the paths it names, or undefined. */
function shellReason(cmd: string, { ctx, wsPath, expandIn, foreign, cwd }: ShellScope, isShell = true): string | undefined {
  // the text rules read the command without its data (heredoc bodies, commit messages, echo strings), which they would otherwise take for commands and paths
  const view = isShell ? shellView(cmd) : cmd;

  for (const [re, reason] of BASH_RULES) if (re.test(view)) return reason;

  // before the runner ban: `bunx nx run app:build` is a compile that belongs in the queue, and the reply says how
  const unchecked = uncheckedTool(cmd, ctx.extra?.requireCheck ?? [], ctx.extra?.requireCheckScripts ?? []);

  if (unchecked) return uncheckedReason(cmd, unchecked, repoOf(ctx, wsPath, cwd));

  const runner = runnerRefusal(cmd);

  if (runner) return runner;

  if (waitsOnCi(cmd)) return CI_WAIT_REASON;

  const wrapper = isShell ? wrapperRefusal(view, overbridgeCalls(cmd).length > 0) : undefined;

  if (wrapper) return wrapper;

  const title = isShell ? titleRefusal(cmd) : undefined;

  if (title) return title;

  const ticks = isShell ? backtickedData(cmd) : undefined;

  if (ticks) return `${ticks} is double-quoted with backticks, which the shell runs as commands and pastes their output into the text: write the text to a file and pass it (\`--body-file\`, \`git commit -F\`), single-quote it, or use \`$(cat <<'EOF' ... EOF)\``;

  const native = isShell && ctx.agent !== AgentKind.Agy && ctx.native ? nativeVerdictFor(cmd, ctx.native.policy) : {};

  if (native.block) return native.block;

  if (native.advice) ctx.native?.advise(native.advice);

  if (ctx.review) for (const [re, reason] of GH_WRITES) if (re.test(cmd)) return reason;

  if (ctx.agent === AgentKind.Agy) for (const [re, reason] of AGY_BASH_RULES) if (re.test(cmd)) return reason;

  for (const { pattern, reason } of ctx.extra?.deny ?? []) if (pattern.test(cmd)) return reason;
  const other = /--ws[=\s]+(\S+)/.exec(view);

  if (other && other[1] !== ctx.ws) return `workspace ${ctx.ws} cannot act on workspace ${other[1]}`;

  // a relative path means what it does after the `cd` that came before it: `cd app && rg x ../lib`
  // a cd that may have failed (`cd x || ...`, `cd x; ...`) leaves the shell where it was, so both folders count
  let dirs = [cwd];
  const parts = (isShell ? pathView(view) : view).split(/(&&|\|\||;|\n)/);

  for (let i = 0; i < parts.length; i += 2) {
    const piece = parts[i]!;

    for (const dir of dirs) {
      for (const m of piece.matchAll(PATH_TOKEN)) {
        const abs = expandIn(dir, m[1]!);

        if (foreign(abs)) {
          return `${abs} is outside workspace ${ctx.ws}; only ${wsPath} is accessible${abs === rootConfigOf(ctx.root) ? `. Read the root config.yml with the Read tool. ${WORKSPACE_PROPOSE_HINT}` : ""}`;
        }
      }
    }

    const target = isShell ? cdTarget(piece) : undefined;

    if (target !== undefined) {
      const moved = dirs.map((d) => expandIn(d, target));
      const bad = moved.find(foreign);

      if (bad !== undefined) return `${bad} is outside workspace ${ctx.ws}; only ${wsPath} is accessible`;

      dirs = parts[i + 1] === "&&" ? moved : [...new Set([...dirs, ...moved])];
    }
  }

  // last, so a call another rule blocks is not recorded as a read
  return isShell ? ctx.ghNudge?.(view, cmd) : undefined;
}

/** The repo a command in `cwd` belongs to: the first folder under the workspace, else the workspace's only repo, else a placeholder. */
function repoOf(ctx: GuardCtx, wsPath: string, cwd: string): string {
  const first = relative(wsPath, cwd).split("/")[0];

  if (first && first !== ".." && !first.startsWith(".") && (!ctx.repos || ctx.repos.includes(first))) return first;

  return ctx.repos?.length === 1 ? ctx.repos[0]! : "<repo>";
}

/** The block message for a compile or test run outside the check queue: the exact `overbridge check` command to run instead. */
function uncheckedReason(cmd: string, unchecked: string, repo: string): string {
  const exact = suggestCheck(cmd, unchecked, repo);
  const instead = exact ? `run exactly: \`${exact}\`` : `run it as \`overbridge check ${repo} -- <the same command>\``;

  return `${unchecked} is a compile or test run, so it goes through the check queue, where it waits behind every workspace's checks instead of loading the machine beside them: ${instead}. Package runners (bunx, npx, pnpm dlx, bun x) are not needed: a check runs package bins by name, and builds go through \`--graph-build\`, one project at a time in dependency order. A long-running server goes through \`overbridge app\``;
}

/**
 * The first of `programs` that `cmd` runs directly: in command position, or unwrapped from a shell, a package runner
 * (`npx`, `pnpm exec`, `bunx`, `yarn`), env assignments or a wrapper such as `timeout`. A command that goes through
 * `overbridge check` runs only `overbridge`, so it never matches. A package script (`pnpm build`, `npm run test:unit`)
 * matches when its name, before any `:`, is one of `scripts`; it comes back as written. Undefined when it runs none.
 */
export function uncheckedTool(cmd: string, programs: readonly string[], scripts: readonly string[] = []): string | undefined {
  const calls = commandInvocations(cmd);
  const run = new Set(calls.map((inv) => inv.program));
  const program = programs.find((p) => run.has(p));

  if (program) return program;

  return calls.find((inv) => inv.isPackageScript && scripts.includes(inv.program.split(":")[0]!))?.program;
}

/** The guard gives up on its own at this: a call is decided by then or the guard answers for it (see `guardMain`). Under the hook's timeout, so Claude never kills it first. */
export const GUARD_DEADLINE_MS = 20_000;

/** The recorder's share when the guard also records the call (`--record`): the decision is made, so a slow record is abandoned, not waited for. */
export const RECORD_BUDGET_MS = 3_000;

export interface GuardOptions {
  /** Record the call too, as `overbridge hook` would: one process for PreToolUse. */
  record?: boolean;
  deadlineMs?: number;
  readStdin?: () => Promise<string>;
}

export interface GuardArgs {
  agent: AgentKind;
  record: boolean;
}

/** `overbridge guard [--agy] [--record]`. */
export function guardArgs(args: readonly string[]): GuardArgs {
  return { agent: args.includes("--agy") ? AgentKind.Agy : AgentKind.Claude, record: args.includes("--record") };
}

/** The entry for `overbridge guard`: the flags, then the guard. */
export function guardCommand(args: readonly string[]): Promise<number> {
  silenceLegacyWarnings();
  const { agent, record } = guardArgs(args);

  return guardMain(agent, { record });
}

/** Tools that only read or search: the ones the guard lets through when it runs out of time. A write, an edit, a Bash command and any other tool are blocked. */
const READ_ONLY_TOOLS: ReadonlySet<string> = new Set(["Read", "Glob", "Grep", "WebFetch", "WebSearch", "TodoWrite"]);

/** Resolves when `promise` does, or after `ms`, and never leaves its timer behind. */
async function within(promise: Promise<unknown>, ms: number): Promise<void> {
  let timer: ReturnType<typeof setTimeout> | undefined;

  try {
    await Promise.race([promise, new Promise<void>((resolve) => (timer = setTimeout(resolve, ms)))]);
  } finally {
    clearTimeout(timer);
  }
}

export async function guardMain(agent: AgentKind = AgentKind.Claude, opts: GuardOptions = {}): Promise<number> {
  const timer = startHookTimer("guard");
  let outcome: HookOutcome = "ok";
  let ws = hookWorkspace();
  let tool: string | undefined;
  let code: number;
  // the verdict, once made: a deadline that fires after it answers with it, never with a fail-open
  let verdict: { message: string | undefined } | undefined;
  let expired = false;

  const decide = async (): Promise<number> => {
    const raw = await timer.run("stdin", async () => JSON.parse(await (opts.readStdin ?? (() => Bun.stdin.text()))()));
    const input: HookInput = agent === AgentKind.Agy ? fromAgy(raw) : raw;
    tool = input.tool_name;
    timer.payload(input.hook_event_name, input.tool_name);
    const advice: string[] = [];
    // a hit in the cache keeps project-config.ts (27 modules) from loading; a miss loads it here and parses config.yml lazily
    const layersOf = await timer.run("layers", () => guardLayersOf());
    const reason = guardReason(input, process.env, agent, (text) => advice.push(text), timer, layersOf);
    const message = reason && `overbridge guard: ${reason}`;
    verdict = { message };
    ws ||= currentWorkspace(input.agent_cwd ?? input.cwd ?? process.cwd()) || undefined;

    // history keeps each denial for the Stats tab; an agent outside any workspace has no history to write to
    if (reason) timer.run("denial", () => recordDenial(ws ?? "", guardDenial(input, reason)));

    // agy takes one decision per hook entry, so its PreToolUse runs only the guard, which records the call too
    if (agent === AgentKind.Agy) await recordHook(input, AgentKind.Agy, timer);
    // one process for PreToolUse: the decision is made, so the record is bounded and never costs the call more than its budget
    else if (opts.record) await within(recordHook(input, AgentKind.Claude, timer), RECORD_BUDGET_MS);

    // the deadline already answered for this call: a second answer would reach Claude too
    if (expired) return 0;

    // the orchestrator's own removal of a workspace that is marked ready for cleanup with nothing unsaved needs no prompt
    const allowed = !reason && agent === AgentKind.Claude ? await safeRmAllow(input, process.env) : undefined;
    const context = advice.length ? "overbridge guard: " + advice.join(" ") : undefined;

    // an allowed call that should have been a native tool still runs, with the advice beside it: one JSON object either way
    if (!reason && allowed) console.log(allowOutput(allowed, context));
    else if (!reason && context) console.log(JSON.stringify({ hookSpecificOutput: { hookEventName: "PreToolUse", additionalContext: context } }));

    if (reason) outcome = "block";

    const code = answer(agent, message);

    // the Rust guard decides the same call in the background and records a difference; the answer above stands
    if (shadowWanted(shadowMode(layersOf), process.env, tool, agent === AgentKind.Claude)) spawnShadow(JSON.stringify(raw), reason, tool);

    return code;
  };

  let deadlineTimer: ReturnType<typeof setTimeout> | undefined;

  try {
    const deadline = new Promise<undefined>((resolve) => {
      deadlineTimer = setTimeout(() => resolve(undefined), opts.deadlineMs ?? GUARD_DEADLINE_MS);
    });

    const result = await Promise.race([decide(), deadline]);

    if (result !== undefined) code = result;
    else if (verdict) {
      // decided, then slow to record: the decision stands
      expired = true;
      outcome = verdict.message ? "block" : "ok";
      code = answer(agent, verdict.message);
    } else {
      // undecided: a tool that only reads goes ahead; anything else, a Bash command above all, does not
      expired = true;
      outcome = "timeout";
      code = timedOut(agent, tool);
    }
  } catch (e) {
    outcome = "error";
    code = answer(agent, `overbridge guard: internal error, blocking to be safe: ${e}`);
  }

  clearTimeout(deadlineTimer);
  recordHookTiming(ws, timer.finish(outcome));

  return code;
}

/** `rust.hook` from the root config; `off` when it cannot be read (the guard already failed closed on that). */
function shadowMode(layersOf: LayersOf): RustMode {
  try {
    return layersOf().rust.hook;
  } catch {
    return "off";
  }
}

/** The workspace whose removal may skip Claude's permission prompt and its auto-mode classifier: the orchestrator's `overbridge rm <ws>` when `rmVerdict` says it is safe. An optional shortcut, so a failed read means no shortcut, never a block. */
export async function safeRmAllow(input: HookInput, env: Record<string, string | undefined>): Promise<string | undefined> {
  if (!env[ORCHESTRATION_ENV] || env.OVERBRIDGE_NAME) return undefined;
  const tool = input.tool_name ?? "";
  const ws = tool === "Bash" ? rmTargetOfCommand(String(input.tool_input?.command ?? "")) : rmTargetOfTool(tool, input.tool_input);

  if (!ws) return undefined;

  try {
    const { gatherRmFacts } = await import("./rm-allow-run");

    return rmVerdict(ws, gatherRmFacts(ws)).ok ? ws : undefined;
  } catch {
    return undefined;
  }
}


/** The answer when the guard ran out of time before deciding: a read-only tool is let through with a note, anything else (Bash, a write, an unread call) is blocked. */
export function timedOut(agent: AgentKind, tool: string | undefined): number {
  const note = "overbridge guard: timed out before it could check this call";

  if (agent === AgentKind.Claude && tool !== undefined && READ_ONLY_TOOLS.has(tool)) {
    console.log(JSON.stringify({ hookSpecificOutput: { hookEventName: "PreToolUse", additionalContext: `${note}; it ran unchecked because ${tool} only reads.` } }));

    return 0;
  }

  return answer(agent, `${note}; blocking to be safe. Retry the call.`);
}

/** Block with `message`, or allow when there is none: exit 2 and stderr for Claude; for agy, exit 0 with its JSON deny on stdout, or nothing on stdout to allow. */
function answer(agent: AgentKind, message: string | undefined): number {
  if (agent === AgentKind.Agy) {
    const decision = agyToolDecision(message);

    if (decision) {
      console.log(decision);
    }

    return 0;
  }

  if (!message) return 0;
  console.error(message);

  return 2;
}

/** The `native-tools` policy for session `key`. A config that cannot be read turns the ban off rather than blocking: it is a convenience, and the loader throws the error wherever the config is needed. */
function nativeFor(who: NativePolicy["who"], key: string, advise: (text: string) => void, layersOf: LayersOf, config?: NativeToolsConfig): NonNullable<GuardCtx["native"]> {
  let cfg = config;

  try {
    cfg ??= layersOf().nativeTools;
  } catch {
    cfg = { mode: "off", allow: [] };
  }

  return { policy: { mode: cfg.mode, allow: cfg.allow, who, loaded: mcpLoaded(key) }, advise };
}

/** The per-item `gh` read nudge for `ws`, remembering its recent reads in the meta folder. */
function ghNudgeFor(ws: string, windowMs: number): (view: string, raw: string) => string | undefined {
  const store = fileStore(join(metaDir(), "gh-nudge"), ws);

  return (view, raw) => ghNudge(view, raw, { ...store, now: Date.now, windowMs });
}

/** The repos `ws` holds; undefined when the state cannot be read. */
function reposOf(ws: string): string[] | undefined {
  try {
    return Object.keys(readState().workspaces[ws]?.repos ?? {});
  } catch {
    return undefined;
  }
}

export function shipAskFor(ws: string): boolean {
  try {
    const w = readState().workspaces[ws];

    return w !== undefined && w.review === undefined && !isAdmin(w) && !hasPr(w) && !awaitsLocalReview(ws, w);
  } catch {
    return false;
  }
}

/** Prefix of every review environment's name (`reviewWsName`). */
const REVIEW_WS_PREFIX = "review-";

/** Whether `ws` is a review environment. A state file that cannot be read counts as one for a workspace named like one, so the guard fails closed where it matters. */
export function tryReview(ws: string): boolean {
  try {
    return readState().workspaces[ws]?.review !== undefined;
  } catch {
    return ws.startsWith(REVIEW_WS_PREFIX);
  }
}

/** The default for `guardReason`'s loader: the caller supplies the layers, so a call that forgot to fails closed. */
const noLayers: LayersOf = () => {
  throw new Error("guardReason needs the root config's layers");
};

/**
 * Which guard applies: the orchestrator's when the call comes from an orchestration tab's Claude, which has
 * `OVERBRIDGE_TAB` set and no workspace name, wherever its cwd is; else the workspace guard, if the call is
 * inside a workspace.
 */
export function guardReason(input: HookInput, env: Record<string, string | undefined>, agent: AgentKind = AgentKind.Claude, advise: (text: string) => void = () => {}, timer: HookTimer = NO_TIMER, layersOf: LayersOf = noLayers): string | undefined {
  if (env[ORCHESTRATION_ENV] && !env.OVERBRIDGE_NAME) {
    return timer.run("rules", () => checkOrchestrator(input, nativeFor("orchestrator", env[ORCHESTRATION_ENV]!, advise, layersOf)));
  }

  const ws = currentWorkspace(input.agent_cwd ?? input.cwd ?? process.cwd());

  if (!ws) {
    return undefined;
  }

  // a config.yml that can't be read throws, and guardMain's catch blocks: the guard fails closed
  const layers = timer.run("config", () => layersOf());
  const nudge = layers.ghBulk.nudge ? ghNudgeFor(ws, layers.ghBulk.windowSeconds * 1000) : undefined;

  const ctx: GuardCtx = timer.run("state", () => ({ root: root(), ws, home: homedir(), extra: layers.guard, checkWake: layers.checkWake.enabled, agent, review: tryReview(ws), repos: reposOf(ws), native: nativeFor("workspace", ws, advise, layersOf, layers.nativeTools) }));

  if (nudge) ctx.ghNudge = nudge;

  if (input.tool_name === ASK_TOOL && !ctx.review && layers.watch.localReview) {
    ctx.shipAsk = timer.run("state", () => shipAskFor(ws));
  }

  return timer.run("rules", () => check(input, ctx));
}
