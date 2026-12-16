import { mkdirSync, readFileSync, renameSync, rmSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { agentDirOf } from "./layout";
import { excludeInRepo } from "./git";
import { MCP_SERVER } from "./native-tools";
import { ghReposCache, metaDir, ORCHESTRATION_ENV, orchestrationPlansDir, PLANS_DIR, root, scratchEnv, selfCommand, worktreePath, wsDir } from "./paths";
import { pluginSettings, workspacePluginSettings } from "./plugins";
import { defaultIde, fileLinkSection } from "./file-links";
import { type IdeConfig, ideFromEnv } from "./ide";
import { defaultAgentGate, defaultCheckWake, loadRepoConfig, loadRootLayers, resolveConfig, rootConfigPath, rootMcpServers } from "./project-config";
import { ADMIN_ASK, isAdmin } from "./admin";
import { agentOf, getWorkspace, readState } from "./state";
import { zeroCommentsForRepos, zeroCommentsSection } from "./zero-comments";
import { zeroCommentsMarker } from "./zero-comments-nudge";
import { AgentKind } from "./agent-kind";
import { scaffoldAgy } from "./agy";
import { errorMessage, log, shellQuote } from "./util";

/**
 * Commands the overbridge skills run that auto mode's classifier otherwise blocks as unrequested writes to a
 * connected app. Merging a PR (`gh pr merge`, `gh stack merge`) stays gated: the user merges.
 */
export const ALLOWED_COMMANDS = [
  "Bash(overbridge:*)",
  `mcp__${MCP_SERVER}`,
  "Bash(gh pr create:*)",
  "Bash(gh pr edit:*)",
  "Bash(gh pr ready:*)",
  ...["init", "add", "link", "push", "submit", "sync", "rebase"].map((sub) => `Bash(gh stack ${sub}:*)`),
];

/**
 * The Rust `ob` binary that serves the tool server, when `rust.mcp` is `on`: `OVERBRIDGE_OB`, else `ob` on `PATH`. Undefined when the mode is not `on`, the root config cannot be read or no binary is installed:
 * there is no TypeScript tool server any more, so the agent then has no overbridge tools (rolling back is a revert or an older release). The kill switch does not matter here: `ob mcp` is always served by the binary.
 */
export function rustMcpBin(env: Record<string, string | undefined> = process.env, mode: () => string = () => loadRootLayers().rust.mcp): string | undefined {
  try {
    if (mode() !== "on") return undefined;
  } catch {
    return undefined;
  }

  return env.OVERBRIDGE_OB || Bun.which("ob", { PATH: env.PATH }) || undefined;
}

/** The `--mcp-config` JSON that starts overbridge's tool server (`ob mcp`, tools named `mcp__overbridge__*`); no server, and a warning, when `rust.mcp` is not `on` or `ob` is not installed. */
export function mcpConfig(): string {
  const bin = rustMcpBin();

  if (!bin) {
    log("WARNING: no overbridge tool server: rust.mcp is off or ob is not installed (set OVERBRIDGE_OB or put ob on PATH). This agent has no mcp__overbridge__* tools.");

    return JSON.stringify({ mcpServers: {} });
  }

  return JSON.stringify({ mcpServers: { [MCP_SERVER]: { type: "stdio", command: bin, args: ["mcp"] } } });
}

/** Intent rules for the classifier: actions a command pattern cannot express. */
export const AUTO_MODE_ALLOW = [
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
export function writeZeroCommentsMarker(ws: string, on: boolean) {
  const file = zeroCommentsMarker(metaDir(), ws);

  if (on) {
    mkdirSync(dirname(file), { recursive: true });
    writeFileSync(file, "");
  } else rmSync(file, { force: true });
}

/** Whether workspace `ws` is in zero-comments mode: its own setting, else any of its repos' `agent.zero-comments`. A repo whose config does not load counts as off: the generated files must never block a launch. */
export function workspaceZeroComments(ws: string): boolean {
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
function permissionGateHook(seconds: number) {
  return { type: "command", command: [...selfCommand(), "permission-gate"].map(shellQuote).join(" "), timeout: seconds + 30 };
}

/** Claude kills a hook at its timeout and carries on without it, so each gets one: a stuck hook must not stall a tool call for Claude's long default. */
export const GUARD_TIMEOUT_SECONDS = 30;

/** The recorder after a tool call, which never blocks it. */
export const HOOK_TIMEOUT_SECONDS = 15;

/** The state hooks (turn start and end, session start and end) snapshot or close a turn in git, which can take a while on a big worktree. */
export const STATE_HOOK_TIMEOUT_SECONDS = 60;

/**
 * The hook binary: `OVERBRIDGE_HOOK_BIN`, else `ob-hook` on `PATH`. Undefined when `rust.hook` is `off`, the root config cannot be read or no binary is installed: then the workspace gets no hooks (see `agentStateHooks`).
 * The kill switch (`OVERBRIDGE_NO_RUST`) is the binary's to honour when it runs: the guard keeps deciding and recording stops, so it does not remove the hooks here.
 */
export function rustHookBin(env: Record<string, string | undefined> = process.env, mode: () => string = () => loadRootLayers().rust.hook): string | undefined {
  try {
    // the hook has no shadow stage any more: every mode but `off` runs the binary
    if (mode() === "off") return undefined;
  } catch {
    return undefined;
  }

  return env.OVERBRIDGE_HOOK_BIN || Bun.which("ob-hook", { PATH: env.PATH }) || undefined;
}

/** A hook command: `bin` run directly (no shell wrapper); `sub` is its subcommand, none for the recording hook. */
function hookCommand(bin: string, sub: string, args: readonly string[]): string {
  return [bin, ...(sub === "hook" ? [] : [sub]), ...args].map(shellQuote).join(" ");
}

/**
 * The hooks every Claude gets, all run by `ob-hook`: the guard (one process that decides the call and then records it, `--record`), the agent gate, and the
 * recorder of what the agent is doing (the sidebar glyphs, and the history of where its time goes). With `rust.hook: off` or no `ob-hook` installed there are
 * no hooks at all, and a loud warning says so; only the permission-prompt gate, which is not a hook of `ob-hook`, stays.
 */
function agentStateHooks() {
  const bin = rustHookBin();
  const promptSeconds = permissionPromptSeconds();

  if (!bin) {
    log("WARNING: no hooks written: rust.hook is off or ob-hook is not installed (set OVERBRIDGE_HOOK_BIN or put ob-hook on PATH). This agent has no guard, no sidebar state and no history.");

    return promptSeconds === undefined ? {} : { PermissionRequest: [{ hooks: [permissionGateHook(promptSeconds)] }] };
  }

  const hook = (sub: string, timeout = HOOK_TIMEOUT_SECONDS) => ({ type: "command", command: hookCommand(bin, sub, sub === "guard" ? ["--record"] : []), timeout });
  const state = [{ hooks: [hook("hook", STATE_HOOK_TIMEOUT_SECONDS)] }];

  return {
    PreToolUse: [{ matcher: "*", hooks: [hook("guard", GUARD_TIMEOUT_SECONDS)] }, { matcher: "Agent|Task", hooks: [agentGateHook(bin)] }],
    ...Object.fromEntries(["SessionStart", "UserPromptSubmit", "Notification", "SubagentStart", "SubagentStop", "PreCompact", "Stop", "SessionEnd"].map((event) => [event, state])),
    PermissionRequest: promptSeconds === undefined ? state : [{ hooks: [hook("hook"), permissionGateHook(promptSeconds)] }],
    PostToolUse: [{ matcher: "*", hooks: [hook("hook")] }],
    // a tool that fails never reaches PostToolUse, and its time would count as the model's
    PostToolUseFailure: [{ matcher: "*", hooks: [hook("hook")] }],
  };
}

/** An orchestration tab's Claude settings, kept in the meta dir so no Claude starting in a folder picks them up. */
export const orchestrationSettingsPath = (tab: string) => join(metaDir(), "orchestration", `${tab}.settings.json`);

/**
 * (Re)write the settings an orchestration tab's Claude loads with `--settings`: the agent-state hooks and the
 * guard, which sees `OVERBRIDGE_TAB` and applies the orchestrator's allow list. Idempotent.
 */
export function scaffoldOrchestration(tab: string): string {
  const file = orchestrationSettingsPath(tab);
  mkdirSync(dirname(file), { recursive: true });

  const settings = {
    env: { [ORCHESTRATION_ENV]: tab, OVERBRIDGE_ROOT: root(), OVERBRIDGE_NAME: "" },
    hooks: agentStateHooks(),
    ...pluginSettings(),
    plansDirectory: orchestrationPlansDir(),
  };

  mkdirSync(orchestrationPlansDir(), { recursive: true });
  writeFileSync(file, JSON.stringify(settings, null, 2) + "\n");

  return file;
}

/** The plugin settings a workspace Claude loads with `--settings`, kept in the meta dir like the orchestration ones. */
export const pluginSettingsPath = () => join(metaDir(), "plugins.settings.json");

/**
 * (Re)write the plugin settings and return their path. A workspace Claude gets them through `--settings` as well
 * as its settings.json, because Claude ignores a project's marketplaces in a folder it does not trust, and a
 * folder trusted by `claude-trust.ts` can lose that trust.
 */
export function scaffoldPlugins(): string {
  const file = pluginSettingsPath();
  mkdirSync(dirname(file), { recursive: true });
  // every tab's Claude launches at once when the session starts, so none may read a half-written file
  const tmp = `${file}.${process.pid}.tmp`;
  writeFileSync(tmp, JSON.stringify(workspacePluginSettings(), null, 2) + "\n");
  renameSync(tmp, file);

  return file;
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
    const ide = resolveConfig(undefined, undefined, rootConfigPath()).ide;

    if (ide) {
      return ide;
    }
  } catch (e) {
    log(`warning: ${errorMessage(e)}\nfile links follow $OVERBRIDGE_IDE alone`);
  }

  const name = ideFromEnv(env.OVERBRIDGE_IDE);

  return name && defaultIde(name);
}

/** The orchestrator's first message when its tab opens: give every open PR a decision and start the ones nothing holds. */
export const orchestratorLaunchPrompt = () =>
  "Run `overbridge prs triage` and show me its table. If it has `pickup` rows, ask me with AskUserQuestion (multiSelect) which to pick up, " +
  "then start a workspace for each one I choose, as your brief says for a PR. Silenced, claimed, watched and waiting rows need nothing; " +
  "an `unregistered` row names a repo to register first. Then stop.";

/** The orchestrator's brief, appended to its system prompt: it coordinates and starts workspaces for all work. */
export const orchestratorPrompt = () => `You are the overbridge orchestrator, running in the overbridge root (${root()}).
You coordinate: you read, check status and start workspaces. You never do the work yourself. A guard blocks
editing files, changing branches, committing, pushing, and creating or changing PRs and issues here.

You call overbridge through its tools (\`mcp__overbridge__status\`, \`start\`, \`send\`, \`tab\`, \`rm\`, \`prs_triage\`, \`cleanup\`,
\`item_view\`, \`history\`...), never the CLI through Bash: the guard refuses that and names the tool. Everywhere below,
\`overbridge <command>\` means the tool of the same name with the same arguments as named fields (\`overbridge status --all\` is
\`mcp__overbridge__status {"all":true}\`; \`overbridge start <repo> <id> --prompt <text>\` is \`mcp__overbridge__start {"repo":..,"ids":[..],"prompt":..}\`).
The text of a \`prompt\` or \`send\` is one field: no quoting, so a quote or backtick in it is fine. \`overbridge native-tools ls\` lists them.

When the user asks for any task (fixing something, filing a ticket, planning a spike, picking up or reviewing
a PR), start a workspace for it first, passing their request on, then stop. To look at issues and PRs, use
\`overbridge gh issues <n>...\` (any number, one cached GraphQL call), \`overbridge gh prs --head <branch>...\` and \`overbridge gh pr-state\`, not a \`gh\` call per item:

- For a work item: \`overbridge start <repo> <id>\`. Its agent runs \`/loop-item <id>\`: plan approval first, then
  implement, self-review, PR. The user approving the plan is what continues it into the work. To stop before the PR,
  when the user gave more than the id (a constraint, "stop before the PR"), give the whole prompt so it is not lost: \`--prompt "/loop-item <id> [--no-pr] <the request, in the user's words>"\`
- For a PR (pick up, fix, resolve a conflict or review feedback, rebase): first look for the workspace that
  already has it. Run \`overbridge status --all\` and find the row whose \`pr\` is that PR, whose \`claim\` (or
  \`head\`) is the PR's head branch (\`gh pr view <pr> --json headRefName,url\`), or whose \`stack\` holds that
  branch. If one exists, do not start a duplicate: find that workspace's Claude with \`ListAgents\` (its session
  is named after the workspace, with an optional short suffix such as \`ws5-37\`) and send it
  \`/pickup #<pr> <anything else they asked>\` with \`SendMessage\`, passing \`notify_when_idle: true\` so you
  hear when it finishes. An agy workspace gets the same message through \`overbridge send\` (below). Tell the
  user which workspace took it. If that row is \`iceboxed\`, it has no agent to message: run
  \`overbridge thaw <workspace> --prompt "/pickup <pr-url> <anything else they asked>"\` (the URL, so its agent
  needs to ask nothing about the repo), which reopens its tab and has its agent read its handoff, then pick the
  PR up. Tell the user you thawed it. If \`thaw\` refuses, say why and stop;
  never start a second workspace for a branch an iceboxed one claims.
  Only when no workspace claims the branch, find the PR's item with
  \`overbridge item from-branch <its head branch>\` and run
  \`overbridge start <repo> <that id> --prompt "/pickup #<pr> <anything else they asked>"\`. A PR with no item
  (the command prints \`null\`) uses \`--task pr-<number>\` instead of an id.
- With no item yet: \`overbridge start <repo> --task <short-slug> --prompt "<the request, in the user's words>"\`

Each workspace runs one agent: Claude Code (\`claude\`) or Antigravity CLI (\`agy\`). A new workspace gets the
root config.yml's \`agent\` (\`claude\` when unset). When the user asks for agy, AGY or
Antigravity, add \`--agent agy\` to \`overbridge start\`; when they ask for Claude, add \`--agent claude\`. A
workspace keeps its agent, so \`--agent\` does nothing for one that already exists.

The new workspace opens in its own tab and its Claude does the work. Tell the user which workspace and tab
opened. If \`overbridge start\` refuses, say why and stop. A refusal that names another workspace means that
workspace already holds the branch: message its Claude as above instead of retrying.

Every workspace's Claude session is named after its workspace (\`m4-conditions\`, not \`pioneer-40\`).
\`ListAgents\` lists it by that name, and \`SendMessage\` to the workspace name reaches it. A session started
before this may still carry an auto name: match it through \`overbridge status --all\`, or ask the user to
restart that tab. A workspace whose tab was closed gets its agent back with
\`mcp__overbridge__tab {"workspace":..,"prompt":..}\`, which reopens its
tab and hands the agent the message as it starts. When the tab is still open, \`tab\` only focuses it and drops
the prompt: ask the user to restart that agent instead. \`tab\` and \`overbridge go\` move the user's focus, so run
them only when the user asks to see a workspace or no other way reaches its agent.

An agy workspace has no session for \`ListAgents\` or \`SendMessage\`. \`overbridge status --all\` marks it \`agy\` in
its last column (\`"agent": "agy"\` with \`--json\`). Reach it with \`mcp__overbridge__send {"workspace":..,"text":..}\`, which
types the message into its agent pane and submits it. You do not hear when it finishes: check
\`overbridge status --all\` or its sidebar card later. Use \`overbridge send\` only for agy workspaces; a Claude
workspace takes \`SendMessage\`. To find branches still worth finishing, use the \`revisit\` skill: it reads
\`overbridge ahead --json\` and asks each workspace's Claude whether its commits are still relevant.

You may read anything, and run \`overbridge status --all\`, \`overbridge repo ls\`, \`overbridge worklist show\` (the ranked list the @work tab keeps; ask the user what to start next from it), \`overbridge prs triage\` (one decision per open PR of the user's: \`pickup\` rows are unclaimed PRs that need them), \`overbridge item view\`, \`overbridge history\` (where each workspace's time went), read-only
\`git\` and \`gh\` commands, and the workspace admin commands (\`overbridge rm\`, \`icebox\`, \`thaw\`, \`relaunch\`, \`model\`, \`release\`, \`up\`, \`tab\`, \`go\`, \`repo add\`). \`relaunch\` takes only \`--no-code-mode\`, \`--chrome\`, \`--prompt\`, \`--fresh\` and \`--force\` from you. To switch a workspace's model, run \`overbridge model <workspace> <model>\` (\`default\` drops it); it relaunches the agent on that model, and the model sticks. You may also message
workspace Claudes with \`ListAgents\` and \`SendMessage\`, and agy workspaces with \`overbridge send\`, for example to tell every tab to resume its work; the
\`whip\` skill does that for every workspace whose work is still outstanding. The \`cleanup\` skill finds finished
and orphaned workspaces with \`overbridge cleanup --json\` and removes the safe ones once the user confirms. A workspace whose agent ended with no PR marks itself ready for cleanup (\`agent-recommended\`, shown as \`ready for cleanup: <reason>\` in \`overbridge status --all\` and on its sidebar card): that scan reads it as \`remove\` once the workspace holds nothing unsaved, so offer it with the agent's reason.
When the user asks to change the root config.yml (a guard rule, a default such as \`defaults.agent.zero-comments\`, any
root-only block), do not tell them to edit it by hand and do not start a workspace for it: read config.yml, then call
\`mcp__overbridge__guard_propose {"why":..,"diff":..}\` with the reason and the change as a unified diff of config.yml
(\`--- a/config.yml\`, \`+++ b/config.yml\`). Tell the user the proposal id and that \`overbridge guard apply <id>\` shows them the
diff and applies it; \`guard_ls\` and \`guard_show\` read proposals back. When the diff does not apply, the reason is still saved: fix it with \`guard_draft\`, never by proposing again. Proposals change config.yml only. The \`@requests\` tab is
something else: commands a workspace agent asked the user to run (\`overbridge request\`).
In Code Mode your only tools are \`REPL\` and \`Poll\`: call these from a REPL script (\`tools.ListAgents({})\`,
\`tools.SendMessage({...})\`, \`tools.mcp__overbridge__status({all: true})\`: overbridge's tools are there too, several per script, with no shell and
no parsing); the guard checks each call the script makes, and \`$\` is for what has no tool.
${fileLinkSection(rootIde())}`;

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
