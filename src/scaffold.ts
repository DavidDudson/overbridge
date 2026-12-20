import { mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { agentDirOf } from "./layout";
import { excludeInRepo } from "./git";
import { ghReposCache, metaDir, PLANS_DIR, root, scratchEnv, worktreePath, wsDir } from "./paths";
import { workspacePluginSettings } from "./plugins";
import { defaultIde, fileLinkSection } from "./file-links";
import { type IdeConfig, ideFromEnv } from "./ide";
import { defaultAgentGate, defaultCheckWake } from "./project-config";
import { loadRepoConfig, loadRootLayers, resolveRootOnly, rootMcpServers } from "./config-read";
import { ADMIN_ASK, isAdmin } from "./admin";
import { agentOf, getWorkspace, readState } from "./state";
import { zeroCommentsForRepos, zeroCommentsSection } from "./zero-comments";
import { zeroCommentsMarker } from "./zero-comments-nudge";
import { AgentKind } from "./agent-kind";
import { scaffoldAgy } from "./agy";
import { errorMessage, log, shellQuote } from "./util";

/** The MCP server's name, so Claude's tool names are `mcp__overbridge__<tool>`; `proto/native-tools.json` names the same server. */
const MCP_SERVER = "overbridge";

/**
 * Commands the overbridge skills run that auto mode's classifier otherwise blocks as unrequested writes to a
 * connected app. Merging a PR (`gh pr merge`, `gh stack merge`) stays gated: the user merges.
 */
const ALLOWED_COMMANDS = [
  "Bash(overbridge:*)",
  `mcp__${MCP_SERVER}`,
  "Bash(gh pr create:*)",
  "Bash(gh pr edit:*)",
  "Bash(gh pr ready:*)",
  ...["init", "add", "link", "push", "submit", "sync", "rebase"].map((sub) => `Bash(gh stack ${sub}:*)`),
];

/** Intent rules for the classifier: actions a command pattern cannot express. */
const AUTO_MODE_ALLOW = [
  "Requesting a Copilot review on the user's own PR (POST requested_reviewers) is allowed.",
  "Replying to and resolving review threads left by automated reviewers (Copilot and other bots) on the user's own PR is allowed. Never resolve a human's thread.",
  "Force-pushing with --force-with-lease to a feature branch of the user's own open PR, including through gh stack push, is allowed. Never force-push the default branch or another person's branch, and never use bare --force.",
];

/**
 * (Re)write the files that bind a Claude session to workspace `ws`.
 * Idempotent; run on every launch so the hook path tracks the installed binary.
 */
export const FINISH_LOCAL_REVIEW = `- When the work is done, committed and not yet shipped, mark it with the \`local_review_ready\` tool and a one-line
  summary, mark its riskiest chunks with \`local_review_risk\`, then end the turn: the user reviews it from the sidebar.
  Do not ask whether to ship it.
- When you need the user for anything else, such as a choice, a plan to approve, or how to continue, ask`;

export const FINISH_ASK_ONLY = "- When you need the user, such as for a choice, a plan to approve, whether a PR can ship, or how to continue, ask";

function finishAsk(): string {
  try {
    return loadRootLayers().watch.localReview ? FINISH_LOCAL_REVIEW : FINISH_ASK_ONLY;
  } catch {
    return FINISH_LOCAL_REVIEW;
  }
}

export function scaffold(ws: string) {
  const dir = wsDir(ws);
  mkdirSync(join(dir, ".claude"), { recursive: true });
  const mcp = mcpServerSettings(ws);
  const settings = JSON.stringify(workspaceSettings(ws, mcp), null, 2) + "\n";
  writeFileSync(join(dir, ".claude", "settings.json"), settings);
  // a Claude started in a repo folder does not read the workspace's .claude, so it loads this copy with `--settings`
  mkdirSync(dirname(workspaceSettingsPath(ws)), { recursive: true });
  writeFileSync(workspaceSettingsPath(ws), settings);
  excludePlans(ws);
  const zeroComments = workspaceZeroComments(ws);
  const brief = claudeMd(ws, dir, devShellSection(ws) + fileLinkSection(workspaceIde(ws)) + zeroCommentsSection(zeroComments));
  writeFileSync(join(dir, "CLAUDE.md"), brief);
  writeZeroCommentsMarker(ws, zeroComments);

  if (agentOf(readState().workspaces[ws]) === AgentKind.Agy) scaffoldAgy(ws, brief, rustHookBin());
}

/** The marker the agent hook reads for the mode: present while it is on, gone while it is off. */
function writeZeroCommentsMarker(ws: string, on: boolean) {
  const file = zeroCommentsMarker(metaDir(), ws);

  if (on) {
    mkdirSync(dirname(file), { recursive: true });
    writeFileSync(file, "");
  } else rmSync(file, { force: true });
}

/** Whether workspace `ws` is in zero-comments mode: its own setting, else any of its repos' `agent.zero-comments`. A repo whose config does not load counts as off: the generated files must never block a launch. */
function workspaceZeroComments(ws: string): boolean {
  const w = getWorkspace(readState(), ws);

  if (w.zeroComments !== undefined) return w.zeroComments;

  return zeroCommentsForRepos(
    w,
    Object.keys(w.repos).map((repo) => {
      try {
        return loadRepoConfig(worktreePath(ws, repo), repo).agent.zeroComments;
      } catch (e) {
        log(`${repo}: cannot read overbridge.yml for agent.zero-comments (${errorMessage(e)}); zero-comments mode is off for it`);

        return false;
      }
    }),
  );
}

/** The copy of workspace `ws`'s settings kept in the meta dir, for a Claude whose cwd is a repo folder. */
export const workspaceSettingsPath = (ws: string) => join(metaDir(), "workspaces", `${ws}.settings.json`);

const workspaceSettings = (ws: string, mcp: McpServerSettings) => ({
  env: { OVERBRIDGE_NAME: ws, OVERBRIDGE_ROOT: root(), ...scratchEnv(ws) },
  ...workspacePluginSettings(),
  // relative, so plans land in the folder the agent starts in, which the guard lets it write
  plansDirectory: PLANS_DIR,
  permissions: isAdmin(getWorkspace(readState(), ws)) ? { allow: ALLOWED_COMMANDS, ask: [...ADMIN_ASK] } : { allow: ALLOWED_COMMANDS },
  autoMode: { allow: ["$defaults", ...AUTO_MODE_ALLOW] },
  hooks: agentStateHooks(),
  ...mcp,
});

/** Keep plans out of `git status` in every repo the agent could start in. */
function excludePlans(ws: string) {
  Object.keys(getWorkspace(readState(), ws).repos).forEach((repo) => {
    try {
      excludeInRepo(worktreePath(ws, repo), `/${PLANS_DIR}/`);
    } catch (e) {
      // the generated files must never block a launch
      log(`warning: ${errorMessage(e)}\n${repo}'s git status may list ${PLANS_DIR}`);
    }
  });
}

interface McpServerSettings {
  enabledMcpjsonServers?: string[];
}

/**
 * Claude honours `enabledMcpjsonServers` from `--settings` even in a folder it does not trust. Only the repo the
 * agent starts in counts, since that is the only `.mcp.json` Claude loads.
 */
function mcpServerSettings(ws: string): McpServerSettings {
  const agentDir = agentDirOf(ws);
  const repo = Object.keys(getWorkspace(readState(), ws).repos).find((r) => worktreePath(ws, r) === agentDir);

  if (!repo) {
    return {};
  }

  try {
    const servers = rootMcpServers(repo);

    return servers.length ? { enabledMcpjsonServers: servers } : {};
  } catch (e) {
    // the generated files must never block a launch
    log(`warning: ${errorMessage(e)}\nClaude will ask before starting ${repo}'s .mcp.json servers`);

    return {};
  }
}

const agentGateWaitSeconds = () => {
  try {
    return loadRootLayers().agentGate.waitSeconds;
  } catch {
    return defaultAgentGate().waitSeconds;
  }
};

/**
 * The agent gate's hook, with the wait it may take: Claude reads the hook's timeout once, when the session starts, so
 * the gate never waits past that even after `wait-seconds` changes. The timeout leaves room for the refusal.
 */
function agentGateHook(bin: string) {
  const waitSeconds = agentGateWaitSeconds();

  return { type: "command", command: hookCommand(bin, "agent-gate", ["--wait-seconds", String(waitSeconds)]), timeout: waitSeconds + 30 };
}

const permissionPromptSeconds = (): number | undefined => {
  try {
    const request = loadRootLayers().request;

    return request.enabled && request.prompts ? request.promptTimeoutSeconds : undefined;
  } catch {
    return undefined;
  }
};

/** The hook that routes a permission prompt to @requests: only when `request.prompts` is on, with a timeout past the wait. */
function permissionGateHook(bin: string, seconds: number) {
  return { type: "command", command: hookCommand(bin, "permission-gate", []), timeout: seconds + 30 };
}

/** Claude kills a hook at its timeout and carries on without it, so each gets one: a stuck hook must not stall a tool call for Claude's long default. */
const GUARD_TIMEOUT_SECONDS = 30;

/** The recorder after a tool call, which never blocks it. */
const HOOK_TIMEOUT_SECONDS = 15;

/** The state hooks (turn start and end, session start and end) snapshot or close a turn in git, which can take a while on a big worktree. */
const STATE_HOOK_TIMEOUT_SECONDS = 60;

/**
 * The hook binary: `OVERBRIDGE_HOOK_BIN`, else `ob-hook` on `PATH`. Undefined when no binary is installed: then the workspace gets no hooks (see `agentStateHooks`).
 */
export function rustHookBin(env: Record<string, string | undefined> = process.env): string | undefined {
  return env.OVERBRIDGE_HOOK_BIN || Bun.which("ob-hook", { PATH: env.PATH }) || undefined;
}

/** A hook command: `bin` run directly (no shell wrapper); `sub` is its subcommand, none for the recording hook. */
function hookCommand(bin: string, sub: string, args: readonly string[]): string {
  return [bin, ...(sub === "hook" ? [] : [sub]), ...args].map(shellQuote).join(" ");
}

/**
 * The hooks every Claude gets, all run by `ob-hook`: the guard (one process that decides the call and then records it, `--record`), the agent gate, and the
 * recorder of what the agent is doing (the sidebar glyphs, and the history of where its time goes). With no `ob-hook` installed there are
 * no hooks at all, and a loud warning says so. The permission-prompt gate (`request.prompts`) is `ob-hook permission-gate`.
 */
function agentStateHooks() {
  const bin = rustHookBin();
  const promptSeconds = permissionPromptSeconds();

  if (!bin) {
    log("WARNING: no hooks written: ob-hook is not installed (set OVERBRIDGE_HOOK_BIN or put ob-hook on PATH). This agent has no guard, no sidebar state and no history.");

    return {};
  }

  const hook = (sub: string, timeout = HOOK_TIMEOUT_SECONDS) => ({ type: "command", command: hookCommand(bin, sub, sub === "guard" ? ["--record"] : []), timeout });
  const state = [{ hooks: [hook("hook", STATE_HOOK_TIMEOUT_SECONDS)] }];

  return {
    PreToolUse: [{ matcher: "*", hooks: [hook("guard", GUARD_TIMEOUT_SECONDS)] }, { matcher: "Agent|Task", hooks: [agentGateHook(bin)] }],
    ...Object.fromEntries(["SessionStart", "UserPromptSubmit", "Notification", "SubagentStart", "SubagentStop", "PreCompact", "Stop", "SessionEnd"].map((event) => [event, state])),
    PermissionRequest: promptSeconds === undefined ? state : [{ hooks: [hook("hook"), permissionGateHook(bin, promptSeconds)] }],
    PostToolUse: [{ matcher: "*", hooks: [hook("hook")] }],
    // a tool that fails never reaches PostToolUse, and its time would count as the model's
    PostToolUseFailure: [{ matcher: "*", hooks: [hook("hook")] }],
  };
}

/**
 * The `ide` a workspace's file links follow: the first repo whose config sets one, else the root `defaults`,
 * else `$OVERBRIDGE_IDE`, as the top panel's editor button does. A config that does not load is skipped with a
 * warning: the generated files must never block a launch.
 */
function workspaceIde(ws: string): IdeConfig | undefined {
  const fromRepos = Object.keys(getWorkspace(readState(), ws).repos).flatMap((repo) => {
    try {
      return [loadRepoConfig(worktreePath(ws, repo), repo).ide];
    } catch (e) {
      log(`warning: ${errorMessage(e)}\n${repo}'s ide is left out of the file links in CLAUDE.md`);

      return [];
    }
  });

  return fromRepos.find((ide) => ide !== undefined) ?? rootIde();
}

/** The root `defaults` layer's `ide`, else `$OVERBRIDGE_IDE`; undefined when neither names one. */
function rootIde(env: NodeJS.ProcessEnv = process.env): IdeConfig | undefined {
  try {
    const ide = resolveRootOnly(undefined).ide;

    if (ide) {
      return ide;
    }
  } catch (e) {
    log(`warning: ${errorMessage(e)}\nfile links follow $OVERBRIDGE_IDE alone`);
  }

  const name = ideFromEnv(env.OVERBRIDGE_IDE);

  return name && defaultIde(name);
}

/**
 * Tells the agent to run repo commands through `overbridge shell` when the workspace holds several repos and
 * some declare a dev shell (a one-repo workspace starts the agent inside the shell instead). Empty otherwise.
 * A repo whose config does not load is skipped: the generated files must never block a launch.
 */
function devShellSection(ws: string): string {
  const repos = Object.keys(getWorkspace(readState(), ws).repos);

  if (repos.length < 2) return "";

  const withShell = repos.filter((repo) => {
    try {
      return loadRepoConfig(worktreePath(ws, repo), repo).shell !== undefined;
    } catch {
      return false;
    }
  });

  if (!withShell.length) return "";

  return `
## Dev shells

This workspace holds several repos, so you run in none of their dev shells. Run a repo's own tools through
\`overbridge shell <repo> -- <cmd>\`, such as \`overbridge shell ${withShell[0]} -- <cmd>\`. Run its lint, typecheck, test
and build commands (\`overbridge config get commands.test <repo-dir>\`) through \`overbridge check <repo> -- <cmd>\`,
which uses the same shell. Repos with a dev shell: ${withShell.join(", ")}.
A repo without one runs the command as it is, so both are always safe to use.
`;
}

const checkWakeOn = (): boolean => {
  try {
    return loadRootLayers().checkWake.enabled;
  } catch {
    return defaultCheckWake().enabled;
  }
};

const queuedCheckLine = (): string =>
  checkWakeOn()
    ? "If it cannot start within a short wait, it keeps its place in the queue, exits 75 and types its result into this session when it ends:\n  end your turn then. Never sleep, poll, rerun it or read its output while it waits, and never give it `run_in_background` (the guard refuses both)."
    : "If it cannot start in time, it gives up with exit 75.";

const claudeMd = (ws: string, dir: string, devShells: string, agentDir = agentDirOf(ws)) => `# Workspace ${ws}

<!-- Generated by ws. Edits are overwritten. -->

You are bound to workspace **${ws}** (\`${dir}\`). A \`overbridge guard\` hook blocks
access to other workspaces and direct branch switching. Do not try to work around it.

- Each subdirectory is a git worktree of a repo. Commit, push and run tools there as normal.
- Your session starts in \`${agentDir}\`, and every Bash call and REPL \`$\` command runs there. Never open a command with
  \`cd <that folder> &&\`, and never pass it to \`.cwd(...)\` in a REPL: \`$\` turns \`.cwd(dir)\` into that same \`cd\` prefix. For another
  folder, give the path to the tool, not a \`cd\`: \`git -C <dir>\`, \`gh -R <owner>/<repo>\`, \`rg <pattern> <path>\`, \`overbridge check <repo> --dir <path>\`,
  \`overbridge shell <repo> --dir <path> -- <cmd>\`, and the Read, Edit and Grep tools with absolute paths.
- Read files with Read and search with Grep (or \`rg -n -C <n> <pattern> <path>\`): find the line first, then Read with \`offset\` and \`limit\`.
  Never loop \`sed -n\`, \`cat\` or \`head\` over a file. A relative path resolves from \`${agentDir}\`, not from the repo you mean, so give Read and
  \`rg\` an absolute path or one that starts at the repo folder. A path from a handoff, a note or memory may be stale: check it with Glob or
  \`git -C <repo> ls-files '*<name>'\` first, and when it is gone search by name once instead of trying variants.
- Call overbridge through its tools, not the CLI through Bash (the guard refuses that and names the tool): \`overbridge <command>\` below
  is the tool \`mcp__overbridge__<tool>\` with the same arguments as named fields, so \`overbridge status --all\` is
  \`mcp__overbridge__status {"all":true}\`, and in a REPL \`tools.mcp__overbridge__status({all: true})\`. \`overbridge native-tools ls\` lists them all.
  \`overbridge check\` and \`overbridge shell\` stay Bash. A command with no tool yet still runs in Bash.
- The workspace may start empty. \`overbridge repo ls\` lists registered repos; \`overbridge checkout <repo> <branch>\`
  adds the repo here if needed. \`overbridge repo add <name> <url>\` registers a new one.
- Change branch or pick up a PR only via \`overbridge checkout <repo> <branch>\` / \`overbridge checkout <repo> #<pr>\`.
  Never \`git switch\`, \`git checkout <branch>\`, or \`gh pr checkout\`.
- A branch, PR or issue claimed by another workspace cannot be taken (\`feat/383-x\` claims issue 383, so
  \`fix/383-y\` elsewhere is refused). If \`overbridge checkout\` refuses, stop and tell the user.
- After \`gh pr create\`, run \`overbridge pr <repo>\` to record the PR against this workspace.
- \`overbridge status\` shows this workspace's claims; \`overbridge status --all\` shows every workspace.
- \`overbridge release <repo>\` frees a branch when you are done with it. \`overbridge cleanup mark --reason <why> [--items a,b]\` (or \`release --cleanup --reason <why>\`) tells the orchestrator the workspace ended with no PR to ship (split, tickets filed, spike done, duplicate, blocked); a commit, push or PR clears it.
- Audited helpers for what the guard blocks: \`overbridge repo unlock\` clears a stale \`index.lock\` of this workspace's worktree;
  \`overbridge pr reply|resolve <thread-id>\` answers or resolves a bot's review thread; \`overbridge scratch-tree <repo> <rev>\`
  makes a throwaway detached worktree (never \`git worktree add\`).
- A change to the root \`config.yml\` (a guard rule that keeps blocking you, a default the user asks for) is a proposal, never a
  hand edit or a workaround. Read the root \`config.yml\` with the Read tool, then run \`overbridge guard propose --why <reason> --diff <unified diff of config.yml>\` (tool \`guard_propose\`).
  The user applies it. A blocked command is \`overbridge request\` instead; the \`@requests\` tab lists those, not proposals.
- \`overbridge icebox <workspace>\` pauses a workspace you will not touch for a while (no process, no tab; claims stay);
  commit and push first. \`overbridge thaw <workspace>\` brings it back.
- One workspace per work item. To start a different item, run \`overbridge start <repo> <id>\` (it opens the
  item's own workspace and tab) rather than switching this one.
- Stacked PRs (\`gh stack\`): a claim covers every layer of its stack. \`gh stack init/add/up/down/top/bottom\`,
  \`push\`, \`submit\`, \`rebase\` and \`sync\` work as normal; pull an existing stack with \`overbridge checkout <repo> #<pr>\`
  (never \`gh stack checkout\` or \`gh stack trunk\`). Run \`overbridge pr <repo>\` after moving between layers or submitting.
- Run lint, typecheck, test and build commands (\`ng\`, \`nx\`, \`vite\`, \`pnpm build\`, \`npm run test\`) through \`overbridge check <repo> -- <cmd>\`. It queues them
  across all workspaces and runs several at once, in the repo's dev shell, while the machine's CPU and load allow. overbridge kills a run that
  goes over its time limit (exit 124: split it into smaller checks, the limit can't be raised) or stops using CPU (exit 137). ${queuedCheckLine()}
- One check is one command: never chain commands inside it (\`sh -c 'a; b'\`, \`a && b\`). Queue each as its own
  \`overbridge check\`; it runs in the named repo's worktree, and \`--dir <path>\` (relative to it) picks a folder inside, so no \`cd\` is needed. Never pipe or wrap a check (no \`set -o pipefail\`, no \`bash -c\`, no \`| tail\`; the guard refuses it): shape the output with \`--quiet\` (one line on a pass, the last 40 lines of a failure), \`--tail <n>\` or \`--grep <regex>\`, which keep the exit code (\`overbridge check <repo> --quiet -- vitest run a.ts\`).
  Run package bins by name (\`nx\`, \`vitest\`, \`eslint\`, \`tsc\`): they run from \`node_modules/.bin\` with no \`npx\` or \`sh -c\`.
  Never run \`npx\`, \`bunx\`, \`pnpx\` or \`pnpm dlx\`: the guard blocks them. Use an installed tool, or stop and ask the user.
- Scope each check to what the branch changed: one file, one project, or an affected-only mode (\`nx affected -t <target> --base=origin/<base>\`,
  \`vitest run --changed origin/<base>\`, \`<base>\` being the PR's base branch). CI runs the full suite. \`overbridge check\` refuses an unscoped run:
  \`nx run-many\` with no \`-p\`, a \`-p\` list over the cap or a \`*\`/\`tag:\` pattern, \`nx affected --all\`, a \`test\`/\`test:unit\` target or vitest or jest run
  with no \`--changed\`, \`--related\` or spec file path, and \`--skip-nx-cache\`, also inside \`sh -c\`, \`npx\` or \`pnpm exec\`. When it refuses the repo's
  configured command, scope that command as the message says (add \`--changed origin/<base>\`, after \`--\` for a package script, or spec paths); do not work around the check.
- Narrowest check first: run the one spec file or project you changed, widen to the project's target only once it passes, and use the affected-only run last.
  After a failure, fix the cause and rerun only what failed (the failing command, or the "rerun only what failed" block that \`check --changed\` prints), never the full set: each wide rerun
  waits in the queue again. A result marked \`unchanged since last run\` means the code did not change; fix it before you rerun.
- Waiting: a queued check (exit 75) types its result into this session when it ends, and a background task or detached script reports when it finishes, so end the
  turn and let that result wake you instead of calling \`Poll\` in a loop. Call \`Poll\` once, only when a result you started is due. Every \`Poll\` result stays in your
  context: keep what a script returns small (in a REPL \`preview(out, 2000)\`; on a check \`--quiet\`, \`--tail <n>\` or \`--grep <regex>\`), and never return a whole log or file.

## Finishing a turn

${finishAsk()}
  with the \`AskUserQuestion\` tool, never as a question in text. The tool marks this workspace as waiting. A turn
  that ends on a plain-text question, or on an offer waiting for a go-ahead ("ready to ship once you approve", "let me
  know if you want me to", "say the word"), is sent back to you to ask with the tool. Never end a turn that waits on the user
  with a statement.
- End a turn only when the work is done or you are waiting on the user. The sidebar marks a workspace finished
  only once nothing is left. That means no uncommitted or unpushed work, and its PR open or merged.
- When overbridge watches the PR (\`overbridge ship prepare\` prints \`"watch": true\`: one claimed branch, no stack),
  stop once the PR is open and everything is pushed, without waiting for CI or reviews. The watch removes this
  workspace once it has idled for the root \`watch.idle-minutes\` (10 by default), and brings it back with
  \`--continue\` and a task when a review bot comments, a conflict appears or CI fails.
- Read GitHub through \`overbridge gh\`, not one \`gh issue view\` / \`gh pr view\` / \`gh pr list\` per item: \`overbridge gh issues <n>...\` (issues and PRs
  mixed, in one GraphQL call), \`overbridge gh pr-state [<n>...]\` (checks, mergeability, review decision, unresolved threads),
  \`overbridge gh linked <n>...\`, \`overbridge gh prs --head <branch>... | --search <text>\`, \`overbridge gh search <query>\`. They come
  from the server's shared cache and print how old each answer is; add \`--fresh\` before you act on one (right after a push, before a
  merge, when resolving review threads). Merged PRs and closed issues never change, so they are not re-read. The guard sends a loop of
  per-item \`gh\` reads back with the exact command, and answers a second one within two minutes once. Writes stay \`gh\`.
- Never wait on CI: no \`gh pr checks --watch\`, \`gh run watch\` or poll loop. The guard refuses them. Push, then stop: the watch takes
  every PR this workspace owns (each layer of a stack, each claimed branch) and brings it back when CI fails, a conflict appears or a
  review bot comments. Read the checks once with the \`pr_checks\` tool when you need them.
${devShells}
## GitHub repos

Name → URL map of the user's GitHub repos, cached at \`${ghReposCache()}\`. Refresh with:

\`\`\`
mkdir -p ${dirname(ghReposCache())} && gh repo list --limit 1000 --json name,url,sshUrl,isFork,isArchived,description > ${ghReposCache()}
\`\`\`

Register one with \`overbridge repo add <name> <sshUrl>\`; https clones of private repos fail.
${repoTable()}`;

type GhRepo = { name: string; url: string; isFork?: boolean; isArchived?: boolean };

/** Markdown table from the `gh repo list` cache, or a hint when there is none yet. */
function repoTable(): string {
  let repos: GhRepo[];

  try {
    repos = JSON.parse(readFileSync(ghReposCache(), "utf8"));
  } catch {
    return "\nNo cache yet; run the refresh command above.\n";
  }

  const rows = repos
    .sort((a, b) => a.name.localeCompare(b.name, undefined, { sensitivity: "base" }))
    .map((r) => `| ${r.name} | ${r.url} | ${[r.isFork && "fork", r.isArchived && "archived"].filter(Boolean).join(", ")} |`);

  return ["", "| name | url | |", "| --- | --- | --- |", ...rows, ""].join("\n");
}
