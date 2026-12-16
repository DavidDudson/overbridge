import { resolve } from "node:path";
import { parseArgs } from "node:util";
import * as cmd from "./commands";
import { jobOfCommand, markJobFailed } from "./job-meter";
import { hasView, parseGrep } from "./check-output";
import { REQUIRED_SKILLS, requiredSkillProblems } from "./plugins";
import { appCommand } from "./app-command";
import { legacyHook } from "./legacy-hook";
import { isGuardSubcommand } from "./proposal";
import { send } from "./send";
import { AGENT_KINDS, AgentKind, isAgentKind } from "./agent-kind";
import { cleanup, Fetch, Format } from "./cleanup-gather";
import { extCommand } from "./ext";
import { agentRefusal, configSet } from "./config-set";
import { block, blockCallerRefusal } from "./block";
import { icebox, thaw } from "./icebox";
import { DEFAULT_MODEL, launchFromFlags, launchModel } from "./agent-launch";
import { SessionMode } from "./agent-supervisor";
import { currentCaller, relaunch, switchModel } from "./relaunch";
import { getWorkspace, readState } from "./state";
import { item } from "./item";
import { go, GO_USAGE } from "./go";
import { CALL_VIEWS, isCallView } from "./call-stats";
import type { CallTool } from "./recent-calls";
import { historyStore } from "./history";
import { mergeDenialRows } from "./denial";
import { commandLine, commandRows, mergeSummaries, repoLines, repoSummaries, summaries, summaryLines } from "./history-report";
import { defaultMux } from "./mux";
import { next } from "./next";
import { isNoise, NOISE_KINDS } from "./focused-diff";
import { writeFocus } from "./diff-focus";
import { DEFAULT_VIEW, isViewSwitch, readDiffView, toggled, writeDiffView, type DiffView } from "./diff-view";
import { diff, openDiffOverlay, showDiffPanel, showDiffViewer } from "./panes";
import { targetFromFlags } from "./diff-panel";
import { orchestrationTab } from "./orchestration";
import { currentTab, sidebar } from "./sidebar";
import { FINISH_FLAG, finishRemoval } from "./remove";
import { sweepWithServer } from "./merge-sweep";
import { showTab, start, startStack, startTask } from "./start";
import { perfPane } from "./perf-run";
import { topPanel, topRefresh } from "./top-run";
import { prPanel, refreshPrList, type PrListKind } from "./prlist-run";
import { isPrAction, runPanelAction, actionSucceeded } from "./pr-panel-actions";
import { PrAction } from "./pr-stage";
import { loadClassOf, readWorklist, refreshWorklist, showWorklist, worklistPane } from "./worklist-run";
import { currentWorkspace, metaDir, selfCommand } from "./paths";
import { externalCommand, externalEnv, externalHelp } from "./external";
import { errorMessage, exec, log, OverbridgeError } from "./util";

const RELAUNCH_USAGE = "usage: overbridge relaunch <name> [--no-code-mode] [--chrome] [--env NAME=VALUE]... [--prompt text] [--fresh] [--force] [-- agent args]";

const MODEL_USAGE = "usage: overbridge model <name> [<model>|default] [--fresh] [--force]";

const START_USAGE =
  "usage: overbridge start <repo> <id> [--prompt text] [--here] [--unique] [--agent claude|agy] [--zero-comments] | overbridge start <repo> --many <id1> <id2>... [--jobs n] [--wait-seconds n] [--stagger-seconds n] [--prompt text] [--agent claude|agy] [--zero-comments] | overbridge start <repo> --stack <id1> <id2>... [--name slug] [--prompt text] [--agent claude|agy] [--zero-comments] | overbridge start <repo> --task <slug> --prompt <text> [--agent claude|agy] [--zero-comments]\n  --zero-comments / --no-zero-comments: the new workspace's agent writes no comments or docs edits (or may, over the repo's agent.zero-comments)";

/** `--agent` as an agent kind, or undefined when it was not given (the root config's `agent` applies). */
export function agentFlag(v: string | undefined): AgentKind | undefined {
  if (v === undefined || isAgentKind(v)) return v;

  throw new OverbridgeError(`--agent: unknown agent ${JSON.stringify(v)}; use one of ${AGENT_KINDS.join(", ")}`);
}

const HELP = `overbridge (alias: ws) — multi-repo workspaces with bound Claude sessions in tmux

Setup
  overbridge init                               create ~/workspaces (or $OVERBRIDGE_ROOT)
  overbridge repo add <name> <url> [--branch b] register + bare-clone a repo
  overbridge repo ls                            list registered repos
  overbridge repo unlock [repo]                 clear a stale index.lock (60 s old, no git running) of this workspace's worktree; audited
  overbridge scratch-tree <repo> <rev>          a detached worktree in this workspace's scratch folder (also: ls, rm <path>); removed with the workspace
  overbridge upgrade [version]                  pnpm add -g the latest release (or version), point the overbridge
                                        plugin marketplace at it, reinstall its plugins, move aside user mods
                                        that shadow a bundled mod and are dead or stale (not under Claude),
                                        then mods ls and check the root config.yml with the new CLI
  overbridge config check|show [path]           validate / print a repo's overbridge.yml
  overbridge config get <key> [path]            print one value, e.g. commands.test
  overbridge config set <key> <value> [--repo name]
                                        write one value to the root config.yml (under repos.<name> with
                                        --repo), keeping its comments; refuses keys the schema does not
                                        know, e.g. config set defaults.ide zed; put -- before a value
                                        that starts with -
  overbridge app [id [action]]                  list or start|stop|restart|status|log repo apps
  overbridge widths                             refit tmux tab widths: sidebar 25%, Claude and diff split the rest evenly
  overbridge next                               go to the next tab needing you: waiting for input, then finished,
                                        then finished with background tasks (tmux binds it to a key)
  overbridge go <n>|<name>|next|prev            switch tab by sidebar number, name, or neighbour (wrapping);
                                        works outside tmux too, so a window-manager key can call it
  overbridge diff [--ws name] [--turn] [--toggle scope|mode|context] [--relaxed] [--full | --side-by-side] [--keep kinds] [--hide-imports] [--stats]
                                                changes since the default branch, focused by default: noise hidden (format, imports, moved,
                                                comments, generated, renamed, mode, tests, docs, identifiers, threaded, modifiers, mirrors); --keep shows kinds anyway; --hide-imports drops every import change
                                                with no marker or count; --stats prints files
                                                and lines before and after, per noise kind; --turn shows only what the last agent turn changed;
                                                --full renders everything via difftastic (else delta);
                                                --relaxed keeps diff.relaxed-context lines around a change, not diff.context (default 1);
                                                the header gives files changed and +/- lines; printed once (--toggle flips the view diff-pane and diff-viewer keep)
                                                (--focused is accepted and does nothing: it is the default)
  overbridge open-file <file> --editor|--web    open a file in the editor (zed://) or at HEAD on GitHub
  overbridge diff-pane [--ws name]              the tab's diff column: the branch scope in less (q refreshes), the turn scope in the live diff-viewer; t flips between them
  overbridge turns [--ws name]               the turns panel above Claude (a row per turn; the cursor points the diff column at that turn; space expands, e opens the editor)
  overbridge diff-panel toggle|close ...     open the targeted diff panel (one edit, or one turn) in the diff column, or close it; Esc closes it too
  overbridge diff-focus <file> [--open] [--ws name] tell a running diff-viewer a file just changed: it reads git again and jumps to it; [ and ] there step back and forward
                                                through the recent ones
  overbridge diff-viewer [--ws name] [--pane]   the tab's diff column (--pane: q refreshes, never closes) and the diff overlay (D): a file list beside one scrolling side-by-side diff (--pane: the diff alone, inline); the list jumps to a file;
                                                v focused/full, s summary, c relaxed context, t turn/branch, q closes
  overbridge sync                            fetch every bare repo
  overbridge sidebar [--ws name|@tab]           tab sidebar pane (run by the generated layout)
  overbridge serve                              the one long-running process that owns network refreshes and the shared
                                        cache; panels and hooks start it on demand, it exits when idle, and each
                                        refresh falls back to a child process when it is down
  overbridge server status [--json]             what the server is doing: uptime, per-key hits, misses, in flight, last error
  overbridge server stop [--force]              stop it (it finishes what runs first; --force kills it)
  overbridge server restart                     stop it and start a fresh one
  overbridge top [refresh] [--ws name]          top panel (links, editor, app toggles); refresh updates its cache (--force reruns button status)
  overbridge keys                               the shared key table and the leader chord
  overbridge top press <key>                    press a top panel button from outside it (the leader chord runs this)
  overbridge top sweep                         remove every workspace whose PRs have all merged (sidebars run it every minute)
  overbridge watch [ls|tick|rm|toggle|wake <owner/repo#n>]  watched PRs of finished workspaces; tick enrolls, removes idle ones and fires
                                        triggers (sidebars run it every minute); rm stops watching one; toggle pauses or resumes one
                                        (w in @prs); wake sends its workspace the task now (W in @prs)
  overbridge worklist [refresh|show]            Tickets pane (the @work tab; v shows frozen workspaces, z thaws); refresh reads every board into its cache; show prints it
  overbridge prs [refresh]                      PRs you opened and, below them, PRs waiting for your review (the @prs tab); reviews [refresh]: refresh the review list
  overbridge explore [sync|panel|shell <repo>]  the @explore tab: a repo list beside the chosen repo's panel (apps, editor) and a
                                        terminal on a checkout of its default branch; sync fast-forwards that checkout when clean
  overbridge artifacts ls|view|add|viewer       what a workspace wrote for the user: plans, handoffs, review reports, PR bodies, checks, scratch (A in the sidebar)
  overbridge local-review-pane                  Local review pane (the @local-review tab): workspaces awaiting review (enter reviews chunk by chunk, z thaws, d drops)
  overbridge perf                               Stats pane (the @perf tab): dashboard, sessions, usage, machine, commands, tool denials, internal errors, procs, check queue, check runs, bash/repl/tool calls (v switches; K/J T/B move a check, d kills)
  overbridge history [--ws name] [--hours n] [--by repo|commands|total|prs|skills|queue|usage|machine|denials|errors|reviews|patterns|output|retries|repl|chains|failures|scripts|gates|cache|blocked|hooks|jobs|calls|context] [--tool bash|repl|all] [--slower-than 1m] [--larger-than 50k] [--failed] [--retried] [--json]   where time went: Claude turns, tools, waiting, checks, tokens, cost;
                                                the last eight read the calls themselves: Bash patterns, what came back to context, what followed a failure, calls made inside a REPL script, runs of one pattern, failure classes, interpreter scripts (JSON use, rewrites), commit/push calls and how many followed a passing check;
                                                'calls' lists the calls (--tool), and --slower-than/--larger-than/--failed/--retried keep the problem ones ('commands' takes --slower-than and --failed)
  overbridge stats export [--ws name] [--hours n] [--out path|-]   the history as JSON lines (OTLP traces + CTRF) for analysis, with each workspace's PRs and items

Work items (the repo's project-management provider)
  overbridge item view|brief|from-branch|branch|assigned|create|edit   see 'overbridge item' for flags

Skill extensions
  overbridge ext <skill> <phase>                extra instructions for a skill phase, from skill-extensions
                                        dirs and the repo's .overbridge/ext (prints nothing when none)
  overbridge ext list                           every extension file found

Workspaces
  overbridge start <repo> <id> [--prompt text]  workspace named for a work item (ENG-123, gh-app-12), on its
                                        branch, in a new tab running /loop-item; focuses an existing one's
                                        tab, or opens it when it has none. Inside a workspace on a task/
                                        branch with no PR, re-binds that workspace to the item instead
                                        (the item's branch is claimed in place, carrying the task's work)
  overbridge start <repo> <id> --here           re-bind the current workspace to the item from any clean claim
  overbridge start <repo> --task <slug> --prompt <text>
                                        work with no item yet (a ticket to file, a spike): workspace <slug>
                                        on branch task/<slug>, in a new tab whose Claude starts with <text>
  overbridge start <repo> --stack <id1> <id2>... [--name slug] [--prompt text]
                                        items in dependency order, bottom first: one workspace (<slug>, else
                                        the first item's name plus -stack) holding a gh stack with one layer
                                        (branch + claim) per item, on layer 1, in a new tab running /loop-item
  overbridge start ... --zero-comments          the new workspace's agent adds no comments and edits no README/docs (--no-zero-comments over the repo's agent.zero-comments)
  overbridge start <repo> --many <id1> <id2>... [--jobs n] [--wait-seconds n] [--stagger-seconds n]
                                        one start per item, in parallel (default half the CPUs, at most 4; --jobs caps it).
                                        The cap follows the machine-pressure state: one at a time while the
                                        machine is hot, none while a workspace is stopped or killed (waits
                                        --wait-seconds, 120 by default, then skips the rest). Launches are
                                        --stagger-seconds apart (10 by default, 0 for none) so the new agents'
                                        first checks do not all queue at once. One table of
                                        outcomes; a failure names the claim that refused and removes any
                                        half-made workspace. Exit 1 if any item did not start
  overbridge start ... --agent claude|agy       the new workspace's agent: Claude Code or Antigravity CLI;
                                        default: the first config.yml agent-rules entry matching the item,
                                        else the agent key, else claude. A workspace keeps its agent; --agent
                                        never changes an existing one
  overbridge new <name> [-r repo]... [--agent claude|agy]
                                        create a workspace and open its tab
  overbridge admin start [name] [-r repo]...
                                        open an admin workspace (admin-<name>) for home, nix-home and rule changes; user only
  overbridge guard propose --why <text> | draft <id> --patch <file> | ls | show <id>
                                        propose a rule change, or draft its patch to config.yml
  overbridge guard apply <id> | reject <id>
                                        show the diff and apply or reject a proposal; user only, confirms first
  overbridge tab <name> [--prompt text]         open a workspace's tab when it has none, else focus it
  overbridge send <name> <text>                 type <text> into a workspace's agent pane and submit it
                                        (how the orchestrator messages an agy workspace)
  overbridge add <repo> [--ws name]             add a repo worktree to a workspace
  overbridge shell <repo> [--ws name] [--dir path] -- <cmd>
                                        run a command in the repo's dev shell (its shell key in
                                        overbridge.yml); as it is when the repo has none
  overbridge check [repo] [--ws name] [--dir path] [--timeout-seconds n] [--force] [--fresh] [--quiet] [--tail n] [--grep re] -- <cmd>
                                        --dir path: run in this folder of the repo (relative to its worktree), no cd needed;
                                        --quiet: one line on a pass, the last 40 lines on a failure; --tail n: only the last n lines;
                                        --grep re: only matching lines. The exit code is always the command's: never pipe a check
  overbridge check [repo] --graph-build <target> [-p a,b] [--only] [--affected [--base ref]]
                                        one nx run <project>:<target> per project as its own check, in project-graph
                                        order (dependencies first), stopping at the first failure
                                        run a heavy command (lint, typecheck, test, build) in the repo's
                                        dev shell, queued across workspaces, several at once while the load allows;
                                        killed on timeout or when it stops using CPU (check-queue in overbridge.yml)
  overbridge check [repo] --changed [--base ref] [--targets lint,typecheck,test]
                                        run lint, typecheck and test for what the branch changed (one nx run-many,
                                        else each repo command as its own check), every target to the end, then one
                                        summary: result table, failures by file, the command that reruns only what failed
  overbridge check [repo] --assertions [--base ref]
                                        fail a test with no assertion or a lowered coverage threshold in what the branch
                                        changed, warn on skipped or weakened tests (check-assertions in the root config.yml)
  overbridge check [repo] --pre-commit [--base ref] [--force]
                                        run the repo's pre-commit tools over every file the branch changed (pre-commit
                                        in overbridge.yml); agent commits skip that hook, so ship-pr runs this once
  overbridge rm <name> [--force]              remove a workspace and its worktrees (the top panel's
                                        Cleanup button does this once the PR is open and nothing is unpushed);
                                        also removes an orphan: a workspace folder that status does not list
  overbridge cleanup [--json] [--no-fetch]      report what each workspace and orphan folder is fit for: remove,
                                        review (unsaved work), rebind, ask or keep. Removes nothing; --dry-run
                                        is accepted and changes nothing (the cleanup skill acts on the report)
  overbridge cleanup mark --reason <why> [--items a,b]
                                        agent: this workspace ended with no PR to ship (split, tickets filed,
                                        spike done, duplicate, blocked); a clean one then reads as "remove"
                                        with the reason. A commit, push or PR clears it. cleanup unmark takes it back
  overbridge local-review ready --summary "<one line>"
                                        agent: the work is done and committed, and waits for the user's local
                                        review in the sidebar instead of a "should I ship?" question. Idle past
                                        watch.local-review-idle-minutes, it is iceboxed into the Local review tab.
                                        A commit or PR clears it; local-review clear takes it back
  overbridge local-review risk --file <path> [--lines a-b] --why "<one line>" [--repo r]
                                        agent: after ready, mark a chunk with the most risk; the Local review
                                        tab shows the mark and jumps between marked chunks
  overbridge icebox <name> [--prune] [--drop-worktree]
                                        pause a workspace: stop its apps and checks, write a handoff, close
                                        its tab; keeps claims; refuses with unsaved work. --prune deletes the
                                        repo's icebox.prune paths (never tracked files); --drop-worktree removes
                                        the worktrees, keeping the branches. Nothing is reclaimed without a flag
  overbridge block <name> --on <workspace>      freeze <name> like icebox until <workspace> merges, then thaw it with a
                                        note that the blocker merged (the merged-PR sweep does it). A blocker
                                        removed without merging is shown, not thawed: thaw <name> by hand
  overbridge block <name> --on-pr <owner/name#n|PR url>
                                        freeze <name> until that PR (anyone's) merges, or its CI fails or it
                                        conflicts; the watch reads it each tick and thaws <name> with what changed
  overbridge thaw <name> [--prompt text]        reopen an iceboxed workspace's tab, its agent resuming,
                                        reading the handoff, then doing --prompt (else the handoff's Next);
                                        recreates dropped worktrees on their branches
  overbridge relaunch <name> [--no-code-mode] [--chrome] [--env NAME=VALUE]... [--prompt text] [--fresh] [--force] [-- args]
                                        write a handoff and restart the workspace's agent in its tab on
                                        /read-handoff, resuming its conversation (--fresh: a new one). The
                                        flags replace its launch settings and stick for up and thaw; none
                                        resets them to config.yml's agent-launch. Refuses a mid-turn agent
                                        unless --force; an agent can relaunch only its own workspace
  overbridge model <name> [<model>|default] [--fresh] [--force]
                                        print the model the workspace's agent starts on, or relaunch it on
                                        <model> (default: drop it), keeping its other launch settings; the
                                        model sticks for up and thaw. Agents may run it; same refusals as relaunch
  overbridge status [--all] [--json]            claims, heads, gh-stack position, dirty and iceboxed state
  overbridge ahead [--json]                     workspaces whose branch holds commits main lacks (count, how far main
                                        moved, subjects, the Claude session name to message); the revisit skill reads it
  overbridge phase <plan|implement|mob-review> [--stack n/m] | --clear
                                        record where this workspace's work is, for the sidebar's task status
  overbridge decorators [ls | refresh [id]]     the root config's decorators: last run, rows, error; refresh asks for
                                        a run on the next sidebar poll (your own overbridge-<name> command
                                        calls it after it changes what its decorator prints)
  overbridge priority [apply] [--json]          each workspace's CPU priority (class, nice, Darwin background,
                                        processes still at an old nice); apply runs a pass now (the server
                                        runs one every 20 s)
  overbridge reclaim [apply [--dry-run] | resume] [--json]
                                        passes in a row each workspace has been over reclaim.cpu-percent or
                                        memory-percent; apply runs a pass now, which force-stops the build and test
                                        processes of a workspace that held most of the machine (the server runs
                                        one every 20 s) and tells its agent to use CI instead. The same pass
                                        keeps the whole machine under reclaim.machine's limits (renice, SIGSTOP,
                                        then kill); resume continues everything it stopped
  overbridge permission-gate            PermissionRequest hook: with request.prompts, routes a permission prompt to @requests and
                                        declines it after request.prompt-timeout-seconds
  overbridge agent-gate                 PreToolUse hook on Claude's Agent tool: waits while agent-gate.max-running
                                        subagents run or the CPU is busy, refuses after agent-gate.wait-seconds
  overbridge usage [--json]             CPU, memory and processes per workspace, orchestration tab, session
                                        pane, server, stray session and gone workspace (the @perf procs view)
  overbridge reap [--dry-run]           end stray sessions (this root's panes in a session the live one does
                                        not reach) and kill processes of gone workspaces; the server runs
                                        one every minute
  overbridge whoami                             workspace for the current dir/session
  overbridge skill begin <skill> [--phase a,b] [--config k,..]
                                        a skill's preamble in one call: prereqs, workspace, claims, the
                                        non-empty ext phases and config, as one JSON line
  overbridge prereqs                            exit 1 unless the skills overbridge's skills depend on (gh-stack)
                                        are installed

Branches & PRs (workspace inferred from $OVERBRIDGE_NAME or cwd)
  overbridge checkout [repo] <branch|#pr|url>   claim + switch (adds repo if missing);
                                        a stacked PR pulls its whole stack via gh stack
  overbridge release [repo] [--cleanup --reason <why> [--items a,b]]
                                        drop claim, detach worktree in place; --cleanup also marks the workspace
                                        ready for cleanup (same as cleanup mark)
  overbridge pr [repo]                          record the open PR; claim follows HEAD within a stack
  overbridge pr reply <thread-id> (--body t | --body-file f|-)   reply to a bot's review thread on a PR this workspace claims; audited
  overbridge pr resolve <thread-id>             resolve such a thread
  overbridge pr context [repo] [--pr n] [--fresh] [--full] [--json]   the PR's context bundle (unresolved threads with text and hunk, reviews,
                                        failing checks with a log tail, conflict facts) from the server's cache, with its age;
                                        read-only, --fresh reads GitHub again
  overbridge pr-checks [repo] [--pr n]          the PR's checks as gh pr checks --json name,state,bucket,link,
                                        from the server's shared PR read (falls back to gh with no server)
  overbridge gh issues <n>... [--repo r]        issues and PRs together in ONE GraphQL call, from the server's shared cache (says its age;
        [--fields a,b] [--json] [--fresh]       --fresh reads live). Also: gh pr-state [n]..., gh linked <n>..., gh prs --head b.../--search q,
                                        gh search <query>. Use these instead of looping gh issue view / gh pr view / gh pr list
  overbridge ci rerun [repo] --check <name>     rerun one failed check, at most 2 reruns per check and commit
  overbridge ci logs [repo] [--pr n | --run id] the failing step output of a PR's failed checks (or one run): last --tail lines (40) per step,
        [--failed] [--tail n]                   no ANSI or timestamps, rerun hint; cached by job/run id, behind the server's rate-limit gate
  overbridge request --why <text> -- <argv...>  ask the user to run one command you may not run (no shell, scrubbed env); waits for the decision
        [--cwd d] [--timeout s] [--no-wait]     exit: the command's own, 75 pending, 76 expired, 77 refused or denied; request wait <id> resumes
  overbridge review plan [--base ref] [--out d] mob-review's scope as JSON: writes diff.patch and files.txt, says whose code it is
                                        and whether the branch is behind, saves Copilot's comments, picks the panel
  overbridge review coderabbit <dir>            run the CodeRabbit CLI over the planned diff, write <dir>/coderabbit-cli.json for aggregate
  overbridge review aggregate <dir>             merge the persona outputs in <dir>: drops duplicates and Copilot's, ranks, coverage table
        [--own | --theirs]                      and records each reviewer's findings in the workspace history
  overbridge review stats [--days n]            each reviewer's runs, hit rate and findings over every workspace's panels (default 30 days)
  overbridge findings taxonomy|ingest|dispose|add|link|ls|stats   every review finding (panel, CodeRabbit, Copilot) with its full text, what was done with it
                                        (actioned, or not-actioned with a reason and note) and overlap between sources; ingest records a PR's bot threads
  overbridge ship prepare                       ship-pr's state as JSON: branch, claim, stack, item, commits ahead, PR, ownership
  overbridge sync-main [--rebase]               merge (or rebase onto) the default branch; stops at the first conflict, never pushes
  overbridge propose add|add-comments|update|status|review|clear   the human approval gate for rules, docs, markdown and comment changes: submit each as a diff, the user steps through them (y approve, n deny, c change, e edit) in the diff pane, and review returns what to commit
  overbridge propose-ui [--ws name] [--pane]    the review pane itself (opened by propose review; not for typing)
  overbridge comment-recommend table|apply <file> zero-comments mode's end-of-work step: cap proposed comments per file, then apply the chosen ones (--all | --pick 1,3)
  overbridge stack verify [--fix] [--below a,b] line lower stack branches up with origin and check a push drops nothing; exit 1 if not
  overbridge skills lint [plugin dir...]        check the skill files: links, Step refs, persona structure and guards
  overbridge review mark                        record this tree as reviewed, so a repeat panel run on it is skipped

Session (tmux)
  overbridge spinup                             rebuild the session (creates an empty 'scratch' workspace if none)
  overbridge up [--fresh]                       attach/launch session: the orchestration tabs (@root: Claude in
                                        the root, guarded to coordinate only), then one tab per workspace
  overbridge layout                             print the generated layout (a tmux script)
  overbridge claude <name|@tab> [-- args]       run Claude bound to a workspace, or an orchestration tab's Claude

Claude Code mods (every workspace Claude loads each one; mods-dir in config.yml, default mods in $CLAUDE_CONFIG_DIR
or ~/.claude; install, update and rm refuse to run under Claude, so run them from a terminal)
  overbridge mods install <git-url|path> [--name x]
                                        clone a git URL, or link a local folder, into the mods folder, then
                                        run claude plugin validate; a mod that fails is removed again
  overbridge mods update [name]                 git pull --ff-only each cloned mod and validate it again (a pull
                                        that fails is reset); linked mods are skipped (edit them in place,
                                        then /reload-plugins); also adds folders placed by hand
  overbridge mods ls                            name, version, source (git remote or link target), valid or not
  overbridge mods rm <name>                     remove a mod (a linked one's target is never deleted)

Hooks
  overbridge guard                              Claude PreToolUse hook (reads JSON on stdin)
  overbridge mcp                                run the tool server (the Rust ob mcp)
  overbridge native-tools ls|md|json|coverage [--hours n]  the tools (md: the skill's table, json: the table for Rust), and how much of the Bash history of overbridge calls they cover

Extending
  overbridge <name> [args]                      runs overbridge-<name> from PATH when <name> is not built in;
                                        it gets OVERBRIDGE_ROOT, OVERBRIDGE_SELF and OVERBRIDGE_NAME
`;

const TOOL_NAMES = new Map<string, CallTool>([["bash", "Bash"], ["repl", "REPL"], ["all", "all"]]);

function opts<T extends Record<string, { type: "string" | "boolean"; short?: string; multiple?: boolean }>>(
  args: string[],
  options: T,
) {
  return parseArgs({ args, options, allowPositionals: true, strict: true });
}

/** The log component of each long-lived command (`src/log-run.ts`); a command not listed runs and ends, so it logs nothing. */
const LOG_COMPONENTS = new Map(Object.entries({ serve: "server", sidebar: "sidebar", perf: "panes", requests: "panes", "local-review-pane": "panes", explore: "panes", worklist: "panes", prs: "panes", reviews: "panes", "diff-viewer": "panes", usage: "usage", reap: "reap", reclaim: "reclaim", priority: "priority", watch: "watch" }));

const logComponentOf = (sub: string | undefined, rest: readonly string[]): string | undefined => (sub === "top" ? (rest[0] === "sweep" ? "sweep" : rest.length === 0 || rest[0]?.startsWith("-") ? "panes" : undefined) : sub === undefined ? undefined : LOG_COMPONENTS.get(sub));

async function main(argv: string[]): Promise<number> {
  const job = jobOfCommand(argv[0], argv.slice(1));

  if (!job) return runCommand(argv);

  // lazy, so the hook and every other command never load the history store
  const { timedPass } = await import("./job-record");

  return timedPass(job, () => runCommand(argv));
}

async function runCommand(argv: string[]): Promise<number> {
  const [sub, ...rest] = argv;
  const ws = { ws: { type: "string" as const } };
  const logComponent = logComponentOf(sub, rest);

  if (logComponent) (await import("./log-run")).startLogging(logComponent);

  switch (sub) {
    case "init":
      cmd.init();
      break;
    case "repo": {
      const [action, ...r] = rest;

      if (action === "add") {
        const { values, positionals } = opts(r, { branch: { type: "string" } });

        if (positionals.length !== 2) throw new OverbridgeError("usage: overbridge repo add <name> <url> [--branch b]");
        cmd.repoAdd(positionals[0]!, positionals[1]!, values.branch);
      } else if (action === "ls" || action === "list") cmd.repoList();
      else if (action === "unlock") {
        const { positionals } = opts(r, {});

        if (positionals.length > 1) throw new OverbridgeError("usage: overbridge repo unlock [repo]");
        const { repoUnlock, repoToUnlock } = await import("./repo-unlock");
        const { auditedWs } = await import("./audit");
        const who = auditedWs(() => cmd.requireWs());
        console.log(repoUnlock(who, repoToUnlock(who, positionals[0])));
      } else throw new OverbridgeError("usage: overbridge repo add|ls|unlock");
      break;
    }

    case "scratch-tree": {
      const { positionals } = opts(rest, {});
      const sc = await import("./scratch-tree");
      const { auditedWs } = await import("./audit");
      const who = auditedWs(() => cmd.requireWs());

      if (positionals[0] === "ls" && positionals.length === 1) console.log(sc.scratchTrees(who).join("\n"));
      else if (positionals[0] === "rm" && positionals.length === 2) console.log(sc.removeScratchTree(who, positionals[1]!));
      else if (positionals.length === 2) console.log(sc.createScratchTree(who, positionals[0]!, positionals[1]!));
      else throw new OverbridgeError("usage: overbridge scratch-tree <repo> <rev> | ls | rm <path>");
      break;
    }

    case "ps": {
      const { values, positionals } = opts(rest, { json: { type: "boolean" } });

      if (positionals.length) throw new OverbridgeError("usage: overbridge ps [--json]");
      cmd.ps(!!values.json);
      break;
    }

    case "worktree": {
      const [action, ...r] = rest;
      const { values, positionals } = opts(r, { json: { type: "boolean" } });

      if ((action !== "ls" && action !== "list") || positionals.length) throw new OverbridgeError("usage: overbridge worktree ls [--json]");
      cmd.worktreeLs(!!values.json);
      break;
    }

    case "config": {
      const [action, target] = rest;

      if (action === "check") cmd.configCheck(target);
      else if (action === "show") cmd.configShow(target);
      else if (action === "get") {
        if (!target) throw new OverbridgeError("usage: overbridge config get <key> [path]");
        cmd.configGet(target, rest[2]);
      } else if (action === "set") {
        const { values, positionals } = opts(rest.slice(1), { repo: { type: "string" } });

        if (positionals.length !== 2) {
          throw new OverbridgeError("usage: overbridge config set [--repo name] <key> [--] <value>");
        }

        const refusal = agentRefusal(process.env, currentWorkspace());

        if (refusal) {
          throw new OverbridgeError(refusal);
        }

        configSet(positionals[0]!, positionals[1]!, values.repo);
      } else throw new OverbridgeError("usage: overbridge config check|show|get|set [path]");
      break;
    }

    case "item":
      return item(rest);
    case "ext":
      extCommand(rest);
      break;
    case "app": {
      const { values, positionals } = opts(rest, { ...ws, repo: { type: "string" }, "no-wait": { type: "boolean" } });
      await appCommand(values.ws, values.repo, positionals[0], positionals[1], !!values["no-wait"]);
      break;
    }

    case "sidebar": {
      const { values } = opts(rest, ws);
      await sidebar(values.ws);
      break;
    }

    case "next":
      console.log(next(currentTab()));
      break;
    case "widths":
      defaultMux().fitWidths();
      break;
    case "keys": {
      opts(rest, {});
      const { keysCommand } = await import("./keys-cmd");
      console.log(keysCommand());
      break;
    }

    case "go": {
      const { positionals } = opts(rest, {});

      if (positionals.length !== 1) throw new OverbridgeError(GO_USAGE);
      console.log(go(positionals[0]!));
      break;
    }

    case "diff": {
      const { values } = opts(rest, {
        ...ws,
        "side-by-side": { type: "boolean" as const },
        follow: { type: "boolean" as const }, // accepted and ignored: older layouts still pass it
        toggle: { type: "string" as const },
        overlay: { type: "boolean" as const },
        focused: { type: "boolean" as const },
        full: { type: "boolean" as const },
        turn: { type: "boolean" as const },
        relaxed: { type: "boolean" as const },
        keep: { type: "string" as const },
        "hide-imports": { type: "boolean" as const },
        stats: { type: "boolean" as const },
      });

      const name = cmd.requireWs(values.ws);
      const keep = (values.keep ?? "").split(",").filter(Boolean);
      const bad = keep.find((k) => !isNoise(k));
      // focused is the default; side by side is a view of the whole diff
      const full = (values.full ?? false) || (values["side-by-side"] ?? false);

      if (bad) throw new OverbridgeError(`--keep: unknown noise ${JSON.stringify(bad)}; use ${NOISE_KINDS.join(", ")}`);

      if (values.focused && full) throw new OverbridgeError("--focused conflicts with --full and --side-by-side");

      if (keep.length && full) throw new OverbridgeError("--keep needs the focused mode (drop --full)");

      if (values["hide-imports"] && full) throw new OverbridgeError("--hide-imports needs the focused mode (drop --full)");

      if (values.stats && full) throw new OverbridgeError("--stats needs the focused mode (drop --full)");

      if (values.toggle !== undefined) {
        if (!isViewSwitch(values.toggle)) throw new OverbridgeError("--toggle: use scope, mode or context");
        writeDiffView(metaDir(), name, toggled(readDiffView(metaDir(), name) ?? DEFAULT_VIEW, values.toggle));
      } else if (values.overlay) {
        const err = openDiffOverlay(name);

        if (err) throw new OverbridgeError(err);
      } else {
        const view: DiffView = { scope: values.turn ? "turn" : "branch", mode: full ? "full" : "focused", relaxed: values.relaxed ?? false };

        diff(name, values["side-by-side"] ?? false, { view, keep: new Set(keep.filter(isNoise)), stats: values.stats ?? false, hideImports: values["hide-imports"] ?? false });
      }

      break;
    }

    case "diff-focus": {
      const { values, positionals } = opts(rest, { ...ws, open: { type: "boolean" as const } });
      const path = positionals[0];

      if (!path) throw new OverbridgeError("usage: overbridge diff-focus <file> [--open] [--ws name]");

      const name = cmd.requireWs(values.ws);

      writeFocus(metaDir(), name, resolve(path));

      if (values.open) {
        const err = showDiffViewer(name);

        if (err) throw new OverbridgeError(err);
      }

      break;
    }

    case "diff-panel": {
      const { values, positionals } = opts(rest, { ...ws, edit: { type: "string" as const }, path: { type: "string" as const }, "turn-at": { type: "string" as const } });
      const usage = "usage: overbridge diff-panel toggle (--edit <id> --path <file> [--turn-at <ms>] | --turn-at <ms>) [--ws name]\n       overbridge diff-panel close [--ws name]";
      const name = cmd.requireWs(values.ws);
      const turnAt = values["turn-at"] === undefined ? undefined : Number(values["turn-at"]);
      const { updatePanel } = await import("./diff-panel");

      if (positionals[0] === "close" && positionals.length === 1) {
        updatePanel(metaDir(), name, { kind: "close" });
        break;
      }

      if (positionals[0] !== "toggle" || positionals.length !== 1 || (turnAt !== undefined && !Number.isFinite(turnAt))) throw new OverbridgeError(usage);

      const target = targetFromFlags({ edit: values.edit, path: values.path === undefined ? undefined : resolve(values.path), turnAt });

      if (!target) throw new OverbridgeError(usage);

      if (updatePanel(metaDir(), name, { kind: "toggle", target, now: Date.now() }).open) {
        const err = showDiffPanel(name);

        // a panel that could not be shown must not stay open: the next press would close it unseen
        if (err) {
          updatePanel(metaDir(), name, { kind: "close" });
          throw new OverbridgeError(err);
        }
      }

      break;
    }

    case "open-file": {
      const { values, positionals } = opts(rest, { editor: { type: "boolean" as const }, web: { type: "boolean" as const } });
      const path = positionals[0];

      if (!path || values.editor === values.web) throw new OverbridgeError("usage: overbridge open-file <file> --editor|--web");

      const { openFile } = await import("./open-file");
      const err = openFile(path, values.web ? "web" : "editor");

      if (err) throw new OverbridgeError(err);

      break;
    }

    case "turns": {
      const { values } = opts(rest, { ...ws });
      const { turnsPane } = await import("./turns-run");

      await turnsPane(cmd.requireWs(values.ws));

      break;
    }

    case "diff-pane": {
      const { values } = opts(rest, { ...ws });
      const { diffPane } = await import("./diff-pane");

      await diffPane(cmd.requireWs(values.ws));

      break;
    }

    case "diff-viewer": {
      const { values } = opts(rest, { ...ws, pane: { type: "boolean" as const } });
      const { diffViewer } = await import("./diff-viewer-run");

      await diffViewer(cmd.requireWs(values.ws), values.pane ?? false);

      break;
    }

    case "logs": {
      const { logsCommand } = await import("./logs-cmd");

      for (const line of logsCommand(rest)) console.log(line);

      break;
    }

    case "history": {
      const { values } = opts(rest, { ...ws, hours: { type: "string" }, by: { type: "string" }, json: { type: "boolean" }, idle: { type: "boolean" }, tool: { type: "string" }, "slower-than": { type: "string" }, "larger-than": { type: "string" }, failed: { type: "boolean" }, retried: { type: "boolean" } });
      const hours = values.hours === undefined ? undefined : Number(values.hours);
      const usage = "usage: overbridge history [--ws name] [--hours n] [--by repo|commands|total|prs|skills|queue|usage|machine|denials|errors|reviews|patterns|output|retries|repl|chains|failures|scripts|gates|cache|blocked|hooks|jobs|calls|context] [--tool bash|repl|all] [--slower-than 1m] [--larger-than 50k] [--failed] [--retried] [--idle] [--json]";

      if (hours !== undefined && !(hours > 0)) throw new OverbridgeError(usage);

      if (values.by !== undefined && !["repo", "commands", "total", "prs", "skills", "queue", "usage", "machine", "denials", "errors", "reviews", "calls", "cache", "blocked", "hooks", "jobs", "context", ...CALL_VIEWS].includes(values.by)) throw new OverbridgeError(usage);

      const { parseDuration, parseSize } = await import("./call-filter");
      const slowerThanMs = values["slower-than"] === undefined ? undefined : parseDuration(values["slower-than"]);
      const largerThanChars = values["larger-than"] === undefined ? undefined : parseSize(values["larger-than"]);
      const filtering = values["slower-than"] !== undefined || values["larger-than"] !== undefined || values.failed === true || values.retried === true;

      if ((values["slower-than"] !== undefined && slowerThanMs === undefined) || (values["larger-than"] !== undefined && largerThanChars === undefined)) throw new OverbridgeError(`${usage}\n--slower-than takes a duration (30s, 1m), --larger-than a character count (50k)`);

      const tool = TOOL_NAMES.get((values.tool ?? "all").toLowerCase());

      if (tool === undefined) throw new OverbridgeError(usage);

      // --by commands folds calls into rows, so it has no per-call retry or output size
      const commandsFilters = values.by === "commands" && values.tool === undefined && !values.retried && largerThanChars === undefined;

      if ((filtering || values.tool !== undefined) && values.by !== "calls" && !commandsFilters) throw new OverbridgeError(`${usage}\nthe filters need --by calls (--by commands takes --slower-than and --failed only)`);

      const criteria = { slowerThanMs, largerThanChars, failed: values.failed === true || undefined, retried: values.retried === true || undefined };

      if (values.ws && !historyStore().workspaces().includes(values.ws)) throw new OverbridgeError(`no history for ${values.ws}`);
      const windowMs = hours === undefined ? undefined : hours * 3600_000;

      if (values.by === "prs" || values.by === "skills" || values.by === "queue" || values.by === "usage" || values.by === "machine" || values.by === "denials" || values.by === "errors" || values.by === "reviews" || isCallView(values.by) || values.by === "calls" || values.by === "cache" || values.by === "blocked" || values.by === "context" || values.by === "hooks" || values.by === "jobs" || values.idle) {
        const { historyReport } = await import("./history-cli");

        console.log(historyReport({ by: values.by, idle: values.idle === true, json: values.json === true, ws: values.ws, windowMs, tool, criteria }));
        break;
      }

      if (values.by === "repo") {
        const repos = repoSummaries(undefined, windowMs, values.ws);

        if (values.json) console.log(JSON.stringify(repos, null, 2));
        else if (!repos.length) log("no check runs yet");
        else for (const r of repos) console.log(repoLines(r).join("\n"));
        break;
      }

      const { rootPerf } = await import("./perf-deps");
      const rows = summaries(undefined, windowMs, values.ws, Date.now(), rootPerf().prices);

      if (!rows.length && !values.json) {
        log("no history yet");
        break;
      }

      if (values.by === "total" || values.by === "commands") {
        const total = mergeSummaries(rows.map((r) => r.summary));

        if (values.by === "total") console.log(values.json ? JSON.stringify(total, null, 2) : summaryLines({ ws: `all ${rows.length} workspaces`, summary: total, denials: mergeDenialRows(rows.map((r) => r.denials ?? [])) }).join("\n"));
        else {
          const { filterCommands } = await import("./call-filter");
          const commands = filterCommands(commandRows(total), criteria);

          if (values.json) console.log(JSON.stringify(commands, null, 2));
          else for (const c of commands) console.log(commandLine(c));
        }

        break;
      }

      if (values.json) console.log(JSON.stringify(rows, null, 2));
      else if (!rows.length) log("no history yet");
      else for (const row of rows) console.log(summaryLines(row).join("\n"));
      break;
    }

    case "stats": {
      const { statsCommand } = await import("./stats-cmd");

      return statsCommand(rest);
    }

    case "perf":
      await perfPane();
      break;
    case "requests": {
      const { requestsPane } = await import("./requests-run");

      await requestsPane();
      break;
    }

    case "explore": {
      const [sub, repo, ...extra] = rest;

      if (sub === undefined) {
        const { exploreList } = await import("./explore-run");
        await exploreList();
      } else if (sub === "sync" && repo && !extra.length) {
        const { syncExplore } = await import("./explore");
        const note = syncExplore(repo);

        if (note) log(note);
      } else if (sub === "panel" && repo && !extra.length) {
        const { explorePanel } = await import("./explore-run");
        await explorePanel(repo);
      } else if (sub === "shell" && repo && !extra.length) {
        const { exploreShell } = await import("./explore-run");
        exploreShell(repo);
      } else {
        throw new OverbridgeError("usage: overbridge explore [sync <repo>|panel <repo>|shell <repo>]");
      }

      break;
    }

    case "worklist": {
      const sub = rest[0];

      if (sub === "refresh") {
        const cache = refreshWorklist();
        log(`worklist: ${cache.rows.length} open item(s)${cache.notes.length ? `; ${cache.notes.join("; ")}` : ""}`);
      } else if (sub === "show") {
        const cache = readWorklist();
        console.log(showWorklist(cache, loadClassOf(cache.rows)).join("\n"));
      } else if (sub !== undefined) {
        throw new OverbridgeError("usage: overbridge worklist [refresh|show]");
      } else {
        await worklistPane();
      }

      break;
    }

    case "prs":
    case "reviews": {
      const kind: PrListKind = sub;

      if (rest[0] === "refresh" && (rest.length === 1 || (rest.length === 2 && rest[1] === "--force"))) {
        const cache = await refreshPrList(kind, Date.now(), undefined, { force: rest[1] === "--force" });
        log(`${kind}: ${cache.rows.filter((r) => !r.merged).length} open PR(s)${cache.error ? `; ${cache.error}` : ""}`);

        // the cached rows are kept and the exit stays 0, but the job record must not say ok
        if (cache.error) markJobFailed();
      } else if (kind === "prs" && rest[0] === "act") {
        const [, action, ref, flag, sha] = rest;

        if (action === undefined || ref === undefined || !isPrAction(action) || (flag !== undefined && flag !== "--head")) throw new OverbridgeError(`usage: overbridge prs act <${Object.values(PrAction).join("|")}> <owner/repo#n> [--head <sha>]`);
        const message = runPanelAction(action, ref, sha);

        // a failed action exits non-zero with its message, so the pane shows it as an error
        if (!actionSucceeded(message)) throw new OverbridgeError(message);
        log(message);
      } else if (kind === "prs" && rest[0] === "triage") {
        const { triageCommand } = await import("./pr-triage-run");
        await triageCommand(rest.slice(1));
      } else if (rest[0] !== undefined) {
        throw new OverbridgeError(`usage: overbridge ${kind} [refresh [--force]${kind === "prs" ? "|triage [--json] [--cached]" : ""}]`);
      } else {
        await prPanel(kind);
      }

      break;
    }

    case "permission-gate": {
      const { permissionGateMain } = await import("./permission-prompt");

      return permissionGateMain();
    }

    case "agent-gate": {
      const { agentGateMain } = await import("./agent-gate");

      return agentGateMain(rest);
    }

    case "pass-tick": {
      const { passTickCommand } = await import("./pass-tick");

      return passTickCommand(rest);
    }

    case "usage": {
      const { usageCommand } = await import("./usage-sample");

      return usageCommand(rest);
    }

    case "reap": {
      const { reapCommand } = await import("./reap");

      return reapCommand(rest);
    }

    case "reclaim": {
      const { reclaimCommand } = await import("./reclaim-run");

      return reclaimCommand(rest);
    }

    case "priority": {
      const { priorityCommand } = await import("./cpu-priority-run");
      priorityCommand(rest);
      break;
    }

    case "decorators": {
      const { decoratorsCommand } = await import("./decorators-run");

      return decoratorsCommand(rest);
    }

    case "upgrade": {
      const [{ upgrade, UPGRADE_USAGE }, mods, { packageRoot, root }, { rootConfigPath }, { realpathSync }] = await Promise.all([
        import("./upgrade"),
        import("./mods"),
        import("./paths"),
        import("./project-config"),
        import("node:fs"),
      ]);

      if (rest.length > 1) {
        throw new OverbridgeError(UPGRADE_USAGE);
      }

      return upgrade(rest[0], {
        run: mods.safeRun,
        out: (line) => console.log(line),
        modsDir: mods.configuredModsDir(),
        root: root(),
        rootConfig: rootConfigPath(),
        bun: process.execPath,
        bundledEnabled: mods.bundledModsEnabled(),
        modsRefusal: mods.agentModsRefusal(process.env, mods.ancestorNames()),
        running: realpathSync(packageRoot()),
      });
    }

    case "mods": {
      const { modsCommand } = await import("./mods-cmd");

      return modsCommand(rest);
    }

    case "silence": {
      const { silenceCommand } = await import("./silence-cmd");
      await silenceCommand(rest);
      break;
    }

    case "top": {
      const { values, positionals } = opts(rest, { ...ws, force: { type: "boolean" as const } });

      if (positionals[0] === "press") (await import("./top-press")).topPress(positionals[1], values.ws);
      else if (positionals[0] === "refresh") topRefresh(values.ws, values.force === true);
      else if (positionals[0] === "sweep") await sweepWithServer();
      else if (positionals.length) throw new OverbridgeError("usage: overbridge top [refresh|sweep|press <key>] [--ws name] [--force]");
      else await topPanel(values.ws);
      break;
    }

    case "server": {
      const { serverCommand } = await import("./server-cmd");

      return serverCommand(rest);
    }

    case "serve": {
      opts(rest, {});
      const { serve } = await import("./server");
      await serve();
      break;
    }

    case "sync":
      cmd.sync();
      break;
    case "new": {
      const { values, positionals } = opts(rest, { repo: { type: "string", short: "r", multiple: true }, agent: { type: "string" } });
      cmd.newWorkspace(positionals[0], values.repo ?? [], undefined, agentFlag(values.agent));
      break;
    }

    case "add": {
      const { values, positionals } = opts(rest, ws);

      if (positionals.length < 1) throw new OverbridgeError("usage: overbridge add <repo>... [--ws name]");

      for (const r of positionals) cmd.addRepo(r, values.ws);
      break;
    }

    case "rm": {
      const { values, positionals } = opts(rest, { force: { type: "boolean", short: "f" }, [FINISH_FLAG]: { type: "boolean" } });

      if (positionals.length !== 1) throw new OverbridgeError("usage: overbridge rm <name> [--force]");

      if (values[FINISH_FLAG]) {
        await finishRemoval(positionals[0]!);
      } else {
        cmd.removeWorkspace(positionals[0]!, !!values.force);
      }

      break;
    }

    case "local-review": {
      const { values, positionals } = opts(rest.slice(1), { ...ws, summary: { type: "string" }, file: { type: "string" }, lines: { type: "string" }, why: { type: "string" }, repo: { type: "string" } });

      if (positionals.length || (rest[0] !== "ready" && rest[0] !== "clear" && rest[0] !== "risk")) {
        throw new OverbridgeError('usage: overbridge local-review ready --summary "<one line>" | local-review risk --file <path> [--lines a-b] --why "<one line>" [--repo r] | local-review clear');
      }

      if (rest[0] === "ready") cmd.localReviewReady(values.summary, values.ws);
      else if (rest[0] === "risk") cmd.localReviewRisk({ file: values.file, lines: values.lines, why: values.why, repo: values.repo }, values.ws);
      else cmd.localReviewClear(values.ws);
      break;
    }

    case "local-review-pane": {
      const { localReviewPane } = await import("./local-review-pane");

      await localReviewPane();
      break;
    }

    case "cleanup": {
      if (rest[0] === "mark" || rest[0] === "unmark") {
        const { values, positionals } = opts(rest.slice(1), { ...ws, reason: { type: "string" }, items: { type: "string" } });

        if (positionals.length) throw new OverbridgeError("usage: overbridge cleanup mark --reason <why> [--items a,b] | cleanup unmark");

        if (rest[0] === "mark") cmd.cleanupMark({ reason: values.reason, items: values.items }, values.ws);
        else cmd.cleanupUnmark(values.ws);
        break;
      }

      const { values, positionals } = opts(rest, { json: { type: "boolean" }, "no-fetch": { type: "boolean" }, "dry-run": { type: "boolean" } });

      if (positionals.length) throw new OverbridgeError("usage: overbridge cleanup [--json] [--no-fetch]");
      await cleanup(values.json ? Format.Json : Format.Table, values["no-fetch"] ? Fetch.No : Fetch.Yes);
      break;
    }

    case "status":
    case "st": {
      const { values } = opts(rest, { all: { type: "boolean", short: "a" }, json: { type: "boolean" } });
      cmd.status(!!values.all, !!values.json);
      break;
    }

    case "ahead": {
      const { values, positionals } = opts(rest, { json: { type: "boolean" } });

      if (positionals.length) throw new OverbridgeError("usage: overbridge ahead [--json]");
      cmd.ahead(!!values.json);
      break;
    }

    case "phase": {
      const { values, positionals } = opts(rest, { stack: { type: "string" }, clear: { type: "boolean" } });
      cmd.phase(positionals, values.stack, !!values.clear);
      break;
    }

    case "skill": {
      const [action, ...more] = rest;
      const { values, positionals } = opts(more, { phase: { type: "string", multiple: true }, config: { type: "string", multiple: true } });

      if (action !== "begin" || positionals.length > 1) throw new OverbridgeError("usage: overbridge skill begin <skill> [--phase a,b] [--config key,...]");
      const { skillBeginCommand } = await import("./skill-begin-cmd");
      skillBeginCommand(positionals[0], values.phase ?? [], values.config ?? []);
      break;
    }

    case "whoami":
      cmd.whoami();
      break;
    case "prereqs": {
      const problems = requiredSkillProblems();

      if (problems.length) throw new OverbridgeError(problems.join("\n"));
      console.log(`ok: ${REQUIRED_SKILLS.join(", ")} installed`);
      break;
    }

    case "checkout":
    case "co": {
      const { values, positionals } = opts(rest, ws);
      cmd.checkout(positionals, values.ws);
      break;
    }

    case "release": {
      const { values, positionals } = opts(rest, { ...ws, cleanup: { type: "boolean" }, reason: { type: "string" }, items: { type: "string" } });

      if (!values.cleanup && (values.reason !== undefined || values.items !== undefined)) throw new OverbridgeError("--reason and --items go with --cleanup");
      cmd.release(positionals[0], values.ws, values.cleanup ? { reason: values.reason, items: values.items } : undefined);
      break;
    }

    case "pr": {
      if (rest[0] === "context" && !(await import("./config")).loadRepos()["context"]) {
        const { values, positionals } = opts(rest.slice(1), { ...ws, pr: { type: "string" as const }, fresh: { type: "boolean" as const }, full: { type: "boolean" as const }, json: { type: "boolean" as const } });
        const target = cmd.prChecksTarget(positionals[0], values.pr, values.ws);
        const { prContext } = await import("./pr-context-cmd");

        return prContext(target, { fresh: values.fresh === true, full: values.full === true, json: values.json === true });
      }

      if (rest[0] === "status" && !(await import("./config")).loadRepos()["status"]) {
        const { values, positionals } = opts(rest.slice(1), { ...ws, pr: { type: "string" as const }, fresh: { type: "boolean" as const } });
        const { prStatus } = await import("./pr-status-cmd");

        return prStatus(() => cmd.prChecksTarget(positionals[0], values.pr, values.ws), values.fresh === true, positionals[0]);
      }

      if ((rest[0] === "reply" || rest[0] === "resolve") && !(await import("./config")).loadRepos()[rest[0]]) {
        const { values, positionals } = opts(rest.slice(1), { body: { type: "string" }, "body-file": { type: "string" } });
        const reply = rest[0] === "reply";

        if (positionals.length !== 1 || (!reply && (values.body !== undefined || values["body-file"] !== undefined)) || (values.body !== undefined && values["body-file"] !== undefined)) {
          throw new OverbridgeError("usage: overbridge pr reply <thread-id> (--body <text> | --body-file <file|->)\n       overbridge pr resolve <thread-id>");
        }

        const { ThreadOp, threadAction, bodyFileRefusal, defaultThreadDeps } = await import("./pr-thread");
        const { auditedWs } = await import("./audit");
        const who = auditedWs(() => cmd.requireWs());
        const path = values["body-file"];
        const refused = path === undefined || path === "-" ? undefined : bodyFileRefusal(who, path);

        if (refused) throw new OverbridgeError(refused);
        const text = values.body ?? (path === undefined ? undefined : path === "-" ? await Bun.stdin.text() : await Bun.file(path).text());
        const { refreshAfterThread } = await import("./pr-context-cmd");
        let touched: { slug: string; pr: number } | undefined;
        const done = threadAction(who, reply ? ThreadOp.Reply : ThreadOp.Resolve, positionals[0]!, text, { ...defaultThreadDeps(), touched: (slug, pr) => (touched = { slug, pr }) });
        console.log(done);

        // the thread changed: read the PR's bundle again now, so the next `pr context` answers with no GitHub call
        if (touched) console.log(await refreshAfterThread(touched.slug, touched.pr));
        break;
      }

      const { values, positionals } = opts(rest, ws);
      cmd.recordPr(positionals[0], values.ws);
      break;
    }

    case "ship": {
      const { shipCommand } = await import("./ship-cmd");

      return shipCommand(rest);
    }

    case "propose": {
      const { proposeCommand } = await import("./change-proposal-cmd");
      const { proposeKey, realDeps } = await import("./change-proposal-run");

      return proposeCommand(rest, realDeps(proposeKey()));
    }

    case "propose-ui": {
      const { values } = opts(rest, { ...ws, pane: { type: "boolean" as const } });
      const { proposeKey, reviewPane } = await import("./change-proposal-run");

      await reviewPane(values.ws ?? proposeKey(), values.pane ?? false);

      break;
    }

    case "comment-recommend": {
      const { recommendCommand } = await import("./comment-recommend-cmd");
      const { workspaceZeroComments } = await import("./scaffold");

      return recommendCommand(rest, { on: () => workspaceZeroComments(currentWorkspace() ?? ""), cwd: process.cwd() });
    }

    case "sync-main": {
      const { syncMainCommand } = await import("./ship-cmd");

      return syncMainCommand(rest);
    }

    case "stack": {
      const { stackCommand } = await import("./ship-cmd");

      return stackCommand(rest);
    }

    case "skills": {
      const { skillsCommand } = await import("./skills-cmd");

      return skillsCommand(rest);
    }

    case "request": {
      const { requestCommand } = await import("./request-cmd");

      return requestCommand(rest);
    }

    case "findings": {
      const { findingsCommand } = await import("./findings-cmd");

      return findingsCommand(rest);
    }

    case "review": {
      const { reviewCommand } = await import("./review-cmd");

      return reviewCommand(rest);
    }

    case "artifacts": {
      const { artifactsCommand } = await import("./artifacts-cmd");

      return artifactsCommand(rest);
    }

    case "ci": {
      const { ciCommand } = await import("./ci-cmd");

      return ciCommand(rest);
    }

    case "gh": {
      const { ghMain } = await import("./gh-bulk-run");

      return ghMain(rest);
    }

    case "pr-checks": {
      const { values, positionals } = opts(rest, { ...ws, pr: { type: "string" as const } });
      const target = cmd.prChecksTarget(positionals[0], values.pr, values.ws);
      const { prChecks, defaultPrChecksDeps } = await import("./pr-checks-run");

      return prChecks(target, defaultPrChecksDeps());
    }

    case "up": {
      const { values, positionals } = opts(rest, { fresh: { type: "boolean" } });

      if (positionals.length > 1 || (positionals.length === 1 && values.fresh)) throw new OverbridgeError("usage: overbridge up [--fresh] | overbridge up <name>");

      // inside the session `up` cannot attach, so a name opens (or shows) that workspace's tab
      if (positionals.length === 1) {
        if (!defaultMux().inSession()) throw new OverbridgeError("overbridge up <name> adds a tab to the running session, so run it inside tmux; `overbridge up` starts one");
        showTab(cmd.requireWs(positionals[0]!));
      }
      else cmd.up(!!values.fresh);
      break;
    }

    case "spinup":
      opts(rest, {});
      cmd.spinup();
      break;
    case "tab": {
      const { values, positionals } = opts(rest, { prompt: { type: "string" } });

      if (positionals.length !== 1) throw new OverbridgeError("usage: overbridge tab <name> [--prompt text]");
      showTab(cmd.requireWs(positionals[0]!), { prompt: values.prompt });
      break;
    }

    case "icebox": {
      const { values, positionals } = opts(rest, { prune: { type: "boolean" }, "drop-worktree": { type: "boolean" } });

      if (positionals.length !== 1) throw new OverbridgeError("usage: overbridge icebox <name> [--prune] [--drop-worktree]");
      const handoff = await icebox(cmd.requireWs(positionals[0]!), { prune: values.prune, dropWorktree: values["drop-worktree"] });
      console.log(`iceboxed ${positionals[0]}; handoff at ${handoff}`);
      break;
    }

    case "watch": {
      await (await import("./watch-cmd")).watchCommand(rest);
      break;
    }

    case "send": {
      const [name, ...words] = rest;
      const text = (words[0] === "--" ? words.slice(1) : words).join(" ");

      if (!name || !text) throw new OverbridgeError("usage: overbridge send <workspace> <text>");
      console.log(send(name, text));
      break;
    }

    case "relaunch": {
      // everything after the `--` terminator goes to the agent; parseArgs finds it, so a `--` given as an option's value never splits the command
      const parsed = parseArgs({
        args: rest,
        options: {
          "no-code-mode": { type: "boolean" },
          chrome: { type: "boolean" },
          env: { type: "string", multiple: true },
          prompt: { type: "string" },
          fresh: { type: "boolean" },
          force: { type: "boolean" },
        },
        allowPositionals: true,
        strict: true,
        tokens: true,
      });

      const terminator = parsed.tokens.find((t) => t.kind === "option-terminator");
      const agentArgs = terminator ? rest.slice(terminator.index + 1) : [];
      const names = parsed.positionals.slice(0, parsed.positionals.length - agentArgs.length);
      const { values } = parsed;

      if (names.length !== 1) throw new OverbridgeError(RELAUNCH_USAGE);
      const launch = launchFromFlags({ noCodeMode: values["no-code-mode"], chrome: values.chrome, env: values.env, args: agentArgs });

      const handoff = relaunch(cmd.requireWs(names[0]!), {
        launch,
        prompt: values.prompt,
        session: values.fresh ? SessionMode.Fresh : SessionMode.Continue,
        force: values.force,
      });

      console.log(`relaunching ${names[0]}; handoff at ${handoff}`);
      break;
    }

    case "model": {
      const { values, positionals } = opts(rest, { fresh: { type: "boolean" }, force: { type: "boolean" } });

      if (positionals.length < 1 || positionals.length > 2) {
        throw new OverbridgeError(MODEL_USAGE);
      }

      const ws = cmd.requireWs(positionals[0]!);
      const model = positionals[1];

      if (model === undefined) {
        console.log(launchModel(cmd.agentLaunchOf(getWorkspace(readState(), ws))) ?? DEFAULT_MODEL);
        break;
      }

      const handoff = switchModel(ws, model, { session: values.fresh ? SessionMode.Fresh : SessionMode.Continue, force: values.force });
      console.log(`relaunching ${ws} on ${model}; handoff at ${handoff}`);
      break;
    }

    case "block": {
      const { values, positionals } = opts(rest, { on: { type: "string" }, "on-pr": { type: "string" } });
      const ws = positionals[0];
      const onPr = values["on-pr"];

      if (positionals.length !== 1 || (values.on === undefined) === (onPr === undefined)) throw new OverbridgeError("usage: overbridge block <name> --on <workspace> | --on-pr <owner/name#n|PR url>");
      cmd.requireWs(ws!);
      const caller = currentCaller();

      const refusal = blockCallerRefusal(caller, ws!);

      if (refusal) throw new OverbridgeError(refusal);

      if (onPr !== undefined) {
        const { blockOnPr } = await import("./block-pr-run");
        const handoff = await blockOnPr(ws!, onPr);
        console.log(`blocked ${ws} on ${onPr}; handoff at ${handoff}; the watch thaws it when that PR merges, or its CI fails or it conflicts`);
        break;
      }

      const handoff = await block(ws!, cmd.requireWs(values.on!));
      console.log(`blocked ${ws} on ${values.on}; handoff at ${handoff}; it thaws when ${values.on} merges`);
      break;
    }

    case "thaw": {
      const { values, positionals } = opts(rest, { prompt: { type: "string" } });

      if (positionals.length !== 1) throw new OverbridgeError("usage: overbridge thaw <name> [--prompt text]");
      thaw(cmd.requireWs(positionals[0]!), { prompt: values.prompt });
      break;
    }

    case "start": {
      const { values, positionals } = opts(rest, {
        prompt: { type: "string" },
        task: { type: "string" },
        stack: { type: "boolean" },
        name: { type: "string" },
        here: { type: "boolean" },
        agent: { type: "string" },
        many: { type: "boolean" },
        jobs: { type: "string" },
        "wait-seconds": { type: "string" },
        "stagger-seconds": { type: "string" },
        "zero-comments": { type: "boolean" },
        "no-zero-comments": { type: "boolean" },
        unique: { type: "boolean" },
      });

      const agent = agentFlag(values.agent);

      if (values["zero-comments"] && values["no-zero-comments"]) throw new OverbridgeError("--zero-comments and --no-zero-comments cannot be combined");
      const zeroComments = values["zero-comments"] ? true : values["no-zero-comments"] ? false : undefined;

      if (values.many) {
        if (values.stack || values.task !== undefined || values.here || values.name !== undefined || positionals.length < 2) throw new OverbridgeError(START_USAGE);
        const sm = await import("./start-many");
        const jobs = values.jobs === undefined ? sm.defaultMax() : Number(values.jobs);
        const waitSeconds = values["wait-seconds"] === undefined ? 120 : Number(values["wait-seconds"]);
        const staggerSeconds = values["stagger-seconds"] === undefined ? sm.DEFAULT_STAGGER_SECONDS : Number(values["stagger-seconds"]);

        if (!Number.isInteger(jobs) || jobs < 1) throw new OverbridgeError("--jobs must be a whole number of at least 1");

        if (!Number.isFinite(waitSeconds) || waitSeconds < 0) throw new OverbridgeError("--wait-seconds must be a number of at least 0");

        if (!Number.isFinite(staggerSeconds) || staggerSeconds < 0) throw new OverbridgeError("--stagger-seconds must be a number of at least 0");

        // a child inherits this workspace, and `start` re-binds a workspace on a task branch instead of opening a new one
        if (currentWorkspace()) throw new OverbridgeError("start --many opens new workspaces, so run it from the orchestrator, not inside a workspace");
        const [repo, ...ids] = positionals;
        const extra = [...(values.prompt === undefined ? [] : ["--prompt", values.prompt]), ...(agent ? ["--agent", agent] : []), ...(zeroComments === undefined ? [] : [zeroComments ? "--zero-comments" : "--no-zero-comments"])];
        const rows = await sm.startMany(sm.parseIds(ids), sm.realManyDeps(repo!, extra), { max: jobs, waitMs: waitSeconds * 1000, staggerMs: staggerSeconds * 1000, maxQueueWaiting: sm.DEFAULT_MAX_QUEUE_WAITING });
        console.log(sm.renderOutcomes(rows));

        return rows.every((r) => r.status === sm.OutcomeStatus.Started) ? 0 : 1;
      }

      if (values.stack) {
        if (values.task !== undefined || values.here || positionals.length < 3) throw new OverbridgeError(START_USAGE);
        startStack(positionals[0]!, positionals.slice(1), { name: values.name, prompt: values.prompt, agent, zeroComments });
        break;
      }

      if (values.name !== undefined) throw new OverbridgeError("--name only goes with --stack");

      if (values.task !== undefined) {
        if (positionals.length !== 1 || values.prompt === undefined || values.here) {
          throw new OverbridgeError("usage: overbridge start <repo> --task <slug> --prompt <text>");
        }

        startTask(positionals[0]!, values.task, values.prompt, { agent, zeroComments });
        break;
      }

      if (positionals.length !== 2) throw new OverbridgeError(START_USAGE);

      if (values.here && zeroComments !== undefined) throw new OverbridgeError("--zero-comments and --no-zero-comments apply to a new workspace, so they do not go with --here");

      start(positionals[0]!, positionals[1]!, values.prompt, { here: values.here, agent, zeroComments, unique: values.unique });
      break;
    }

    case "layout":
      cmd.layout();
      break;
    case "claude": {
      const [name, ...extra] = rest;

      if (!name) throw new OverbridgeError("usage: overbridge claude <name> [-- claude args]");
      const args = extra[0] === "--" ? extra.slice(1) : extra;
      const tab = orchestrationTab(name);

      if (tab?.pane) throw new OverbridgeError(`${tab.tab} runs \`overbridge ${tab.pane}\`, not Claude`);

      if (tab) cmd.claudeOrchestration(tab, args);
      else await cmd.claude(name, args);
      break;
    }

    case "shell": {
      // everything after `--` belongs to the child: never parse its flags
      const cut = rest.indexOf("--");
      const mine = cut < 0 ? rest : rest.slice(0, cut);
      const { values, positionals } = opts(mine, { ...ws, dir: { type: "string" } });

      if (positionals.length !== 1 || cut < 0 || cut === rest.length - 1)
        throw new OverbridgeError("usage: overbridge shell <repo> [--ws name] [--dir path] -- <cmd>...");

      if (values.dir !== undefined) {
        cmd.enterDir(values.ws, positionals[0], values.dir);
      }

      cmd.shell(positionals[0]!, rest.slice(cut + 1), values.ws);
      break;
    }

    case "check": {
      // everything after `--` belongs to the child: never parse its flags
      const cut = rest.indexOf("--");
      const usage = "usage: overbridge check [repo] [--ws name] [--dir path] [--timeout-seconds n] [--force] [--fresh] [--quiet] [--tail n] [--grep re] -- <cmd>...\n       overbridge check [repo] --graph-build <target> [-p a,b] [--only] [--affected [--base ref]]\n       overbridge check [repo] --changed [--base ref] [--targets lint,typecheck,test]\n       overbridge check [repo] --assertions [--base ref]\n       overbridge check [repo] --pre-commit [--base ref] [--force]";

      const { values, positionals } = opts(cut < 0 ? rest : rest.slice(0, cut), {
        ...ws,
        "timeout-seconds": { type: "string" },
        force: { type: "boolean" },
        fresh: { type: "boolean" },
        "graph-build": { type: "string" },
        projects: { type: "string", short: "p" },
        only: { type: "boolean" },
        affected: { type: "boolean" },
        base: { type: "string" },
        changed: { type: "boolean" },
        assertions: { type: "boolean" },
        "pre-commit": { type: "boolean" },
        targets: { type: "string" },
        quiet: { type: "boolean" },
        tail: { type: "string" },
        grep: { type: "string" },
        dir: { type: "string" },
      });

      if (values.fresh && (values.changed || values.assertions || values["pre-commit"] || values["graph-build"] !== undefined)) throw new OverbridgeError(`--fresh applies to a plain check -- <cmd>; --changed, --assertions, --pre-commit and --graph-build take --force where they cache\n${usage}`);

      const tailN = values.tail === undefined ? undefined : Number(values.tail);

      if (tailN !== undefined && (!Number.isInteger(tailN) || tailN < 1)) throw new OverbridgeError(`--tail expects a whole number of lines above 0 (got '${values.tail}')\n${usage}`);

      const grep = values.grep === undefined ? undefined : parseGrep(values.grep);

      if (grep?.error) throw new OverbridgeError(`${grep.error}\n${usage}`);

      const view = { quiet: !!values.quiet, tail: tailN, grep: grep?.regex };

      if (hasView(view) && (values.changed || values.assertions || values["pre-commit"] || values["graph-build"] !== undefined)) throw new OverbridgeError(`--quiet, --tail and --grep apply to a plain check -- <cmd>; --changed, --pre-commit and --graph-build print their own summary\n${usage}`);

      const graphTarget = values["graph-build"];
      const changed = !!values.changed;
      const assertions = !!values.assertions;
      const preCommit = !!values["pre-commit"];

      if (preCommit && (assertions || changed || cut >= 0 || graphTarget !== undefined)) throw new OverbridgeError(`--pre-commit takes no command and cannot combine with --assertions, --changed or --graph-build\n${usage}`);

      if (assertions && (changed || cut >= 0 || graphTarget !== undefined)) throw new OverbridgeError(`--assertions takes no command and cannot combine with --changed or --graph-build\n${usage}`);

      if (changed && (cut >= 0 || graphTarget !== undefined)) throw new OverbridgeError(`--changed takes no command and cannot combine with --graph-build\n${usage}`);

      if (positionals.length > 1 || (!changed && !assertions && !preCommit && graphTarget === undefined && (cut < 0 || cut === rest.length - 1)) || (graphTarget !== undefined && cut >= 0)) throw new OverbridgeError(usage);
      const timeout = values["timeout-seconds"];
      const timeoutSeconds = timeout === undefined ? undefined : Number(timeout);

      if (timeoutSeconds !== undefined && (!Number.isInteger(timeoutSeconds) || timeoutSeconds < 1))
        throw new OverbridgeError(`--timeout-seconds expects a whole number of seconds above 0 (got '${timeout}')\n${usage}`);

      if (values.dir !== undefined) {
        cmd.enterDir(values.ws, positionals[0], values.dir);
      }

      if (preCommit) return cmd.checkPreCommitCmd(positionals[0], { base: values.base }, values.ws, timeoutSeconds, !!values.force);

      if (assertions) return cmd.checkAssertionsCmd(positionals[0], { base: values.base }, values.ws);

      if (changed) {
        const targets = values.targets?.split(",").map((s) => s.trim()).filter(Boolean);

        return cmd.checkChangedCmd(positionals[0], { base: values.base, targets: targets?.length ? targets : undefined }, values.ws, timeoutSeconds);
      }

      if (graphTarget !== undefined) {
        const projects = values.projects?.split(",").map((s) => s.trim()).filter(Boolean);

        return cmd.checkGraphBuild(positionals[0], { target: graphTarget, projects, only: values.only, affected: values.affected, base: values.base }, values.ws, timeoutSeconds, !!values.force);
      }

      return cmd.check(positionals[0], rest.slice(cut + 1), values.ws, timeoutSeconds, !!values.force, undefined, !!values.fresh, view);
    }

    case "native-tools": {
      const { nativeToolsCommand } = await import("./native-tools-cmd");

      return nativeToolsCommand(rest, (hours) => {
        const r = Bun.spawnSync({ cmd: [...selfCommand(), "history", "--by", "commands", "--hours", String(hours), "--json"], stdout: "pipe", stderr: "inherit" });

        return r.stdout.toString();
      });
    }

    case "mcp": {
      const bin = process.env.OVERBRIDGE_OB || Bun.which("ob");

      if (!bin) {
        console.error("overbridge mcp: the tool server is `ob mcp` and ob is not installed (set OVERBRIDGE_OB or put ob on PATH)");

        return 1;
      }

      try {
        const child = Bun.spawn({ cmd: [bin, "mcp"], stdin: "inherit", stdout: "inherit", stderr: "inherit" });

        return await child.exited;
      } catch (e) {
        console.error(`overbridge mcp: cannot start ${bin}: ${e instanceof Error ? e.message : String(e)}`);

        return 127;
      }
    }

    case "admin": {
      const { adminCommand } = await import("./admin-cmd");

      return adminCommand(rest);
    }

    case "guard":
      if (isGuardSubcommand(rest[0])) {
        const { guardSubcommand } = await import("./proposal-cmd");

        return guardSubcommand(rest);
      }

      return legacyHook("guard", rest.includes("--agy"));
    case undefined:
    case "help":
    case "-h":
    case "--help":
      console.log(HELP + externalHelp());
      break;
    default: {
      const bin = externalCommand(sub);

      if (bin) return exec([bin, ...rest], { env: externalEnv() });
      throw new OverbridgeError(`unknown command '${sub}'\n\n${HELP}${externalHelp()}`);
    }
  }

  return 0;
}

/** Run the CLI with `argv` (without the interpreter and script) and exit. */
export async function run(argv: string[]): Promise<never> {
  try {
    process.exit(await main(argv));
  } catch (e) {
    if (e instanceof OverbridgeError || (e instanceof Error && "code" in e && String(e.code).startsWith("ERR_PARSE_ARGS"))) {
      console.error(`overbridge: ${errorMessage(e)}`);
      process.exit(1);
    }

    throw e;
  }
}
