# overbridge manual

Reference for every command, key, setting and limit. The [documentation site](https://daviddudson.github.io/overbridge/docs/) has the task-oriented pages.

## Workspaces

| Term | Rule |
| --- | --- |
| Bare clone | One per registered repo, `~/workspaces/.bare/<repo>.git`. Each workspace gets a `git worktree` of it |
| Workspace | One per work item, named for it (`ENG-123`, or `gh-app-12` for GitHub issue 12 of `app`). It can hold several repos (`<ws>/{app,infra}`) |
| Claim | A workspace's branch or PR per repo. No other workspace can check it out. A `<type>/<n>-<slug>` branch also claims issue `n`, so `feat/383-a` and `fix/383-b` cannot be in two workspaces |
| Stack | With [gh-stack](https://github.github.com/gh-stack/), one claim covers the stack. `gh stack up/down/add` move within it, and `overbridge pr` moves the claim to the current layer. `overbridge checkout <repo> #<pr>` on a stacked PR runs `gh stack checkout` |
| Trusted folders | overbridge marks each folder it creates as trusted in `~/.claude.json` (`$CLAUDE_CONFIG_DIR/.claude.json` when set). `overbridge rm` removes the entry |
| Scratch folder | `<root>/.overbridge/tmp/<ws>`, the agent's `TMPDIR`. Only that workspace may use it. Deleted with the workspace |

Every workspace gets a generated `.claude/settings.json` with an `overbridge guard` PreToolUse hook. It blocks:

- file access in other workspaces and writes outside its own;
- raw `git switch`, `git checkout <branch>`, `gh pr checkout` and `git worktree` (`git worktree list` and `git checkout --ours|--theirs <file>` are allowed);
- every `gh stack` subcommand except `init`, `add`, `up`, `down`, `top`, `bottom`, `push`, `submit`, `rebase`, `sync` and `view`;
- workspace admin commands;
- `git rebase` and `git pull --rebase` aimed at a shared checkout (a bare clone, an `@explore` checkout or another workspace's folder). `fetch` and `git merge --ff-only` are allowed.

The guard decides within 20 s: a call still undecided is blocked unless the tool only reads. A guard that Claude kills at its 30 s timeout lets the call through.

## Starting workspaces

| Command | Does |
| --- | --- |
| `overbridge init` | create the workspaces root |
| `overbridge up` | start each workspace's agent on the [server](../site/content/docs/concepts/server.md) and open the window. `up <name>` adds one workspace. `--fresh` is refused |
| `overbridge start app 12` | workspace `gh-app-12` on the issue's branch, with an agent running `/loop-item`. A workspace that already exists gets its agent started if none runs |
| `overbridge start app ENG-123` | a Jira item: workspace `ENG-123` |
| `overbridge start app --task file-x --prompt 'file a ticket for X'` | no item yet: workspace `file-x` on branch `task/file-x` |
| `overbridge start app --fix-main` | `app`'s main is failing: one agent in `fix-main-app` fixes it and opens a PR |
| `overbridge start app --many 12 13 14` | one workspace per item in parallel (`--jobs n`), paced by machine pressure and the check queue. Tunables: [`life.start-many`](config-sections-reference.md#life) |
| `overbridge start app --stack 12 13 14` | items in dependency order, bottom first: workspace `gh-app-12-stack` (or `--name <slug>`) with a gh stack of one layer per item, claim and HEAD on layer 1 |
| `overbridge start app 12` inside `file-x` | re-binds `file-x` to the item it filed or explored, with no new workspace |
| `overbridge start app 12 --here` | re-bind the current workspace from any claim, if nothing is uncommitted or unpushed |
| `overbridge new <name> -r app -r infra` | make a workspace by hand |
| `overbridge add <repo>... [--ws name]` | add a worktree of each repo to a workspace |
| `overbridge whoami` | the workspace the process is bound to; fails outside one |

The workspace skills follow the table in the `workspace` skill's `items.md` to decide whether a related item needs its own workspace. All layers of a stack share one.

## Finishing and removal

| Way | When | Refuses or keeps the workspace if |
| --- | --- | --- |
| **Clean up** (More menu, press twice within 5 s) | at least one open PR, every other claimed branch has a merged PR, nothing uncommitted or unpushed | a repo has unsaved work; a claim has a closed (unmerged) PR or a branch with no PR |
| Cleanup on a `task/` workspace | every claimed branch is a `task/` branch with no PR and no commits past the default branch, nothing uncommitted (allowed mid-session) | |
| Cleanup on a marked workspace | a live `overbridge cleanup mark` and nothing unsaved; no PR needed | |
| Ending the session (`/exit`, Ctrl-D) | no open PR needed | unsaved work: the card reads `ended · unsaved work` and it goes once that work is pushed or discarded |
| Merged PR | a single-claim workspace (a stack is one claim) once its PR merged, checked every `life.sweep-interval` (1m) | uncommitted changes, a stash on its branch, or a HEAD that is not the merged PR's head commit (card `merged · unsaved work`); more than one claim; a PR closed without merging |

- `/clear`, `/resume`, a server restart and a machine restart do not end a session.
- Removal ends the agent, stops the workspace's apps and processes, and runs `overbridge rm`. The agent does not delay it. If removal fails, the workspace returns with the error on its card.
- The orchestrator is never removed.
- Each merged-PR pass logs to `overbridge logs tail server`.

**When an agent stops.** It asks with `AskUserQuestion` when it needs you, which marks the card waiting (󰋗); a plain-text question or offer at the end of a turn is sent back once. A stopped agent is finished (󰄬) only with no uncommitted, stashed or unpushed work and its PRs open or merged (or no commits to raise one for). Otherwise the card shows 󰹇 `stopped · work left`.

## Watch

The watch looks after the open PRs of finished workspaces: each claimed branch's PR and every stack layer. Only PRs on your open PR list are watched; to wait on anyone else's PR use [`wait --until`](#pausing-and-relaunching).

- A watched card moves under **Watching**. After `watch.idle-minutes` (10) at rest, the workspace is removed unless you have it open or a trigger is waiting. The PR stays watched.
- Only agents that stop after the watch first runs are watched.
- A PR that merges or closes stops being watched.
- `watch.enabled: false` turns the watch off.

### Triggers

The watch ticks every minute. A trigger sends the agent a task that ends "Then push and stop.":

| Trigger | Task |
| --- | --- |
| a bot matching `watch.bots` (CodeRabbit, Copilot and Claude by default) reviewed or commented after the agent's last turn began. A person's account never counts | `/pickup` |
| GitHub reports a merge conflict | `/merge-main` |
| CI failed on a head commit not yet fired for (a rerun that fails again fires once more if a tick saw it running) | fix the failing checks |

- A removed workspace is recreated under the same name and Claude continues the conversation. An ended agent restarts. An idle agent is woken through its inbox.
- A task for a stack layer that is not checked out says to move there first.
- The task carries a digest of the [PR context bundle](#pr-context-bundle-overbridge-pr-context) when a current one is held.
- A failed delivery is retried after 30 minutes.

### Nudges

When the owning agent is at rest, the watch also sends one inbox message listing what the PR needs: conflict, failing checks, unresolved bot threads, behind the base branch, or a reviewer's block. A stack gets one message, bottom to top.

- The same set of needs is not resent within `watch.nudge-cooldown-minutes` (30). After `watch.nudge-max` sends (3) the PR shows ⚠ and `watch ls` lists it as STUCK. A changed set resets the count.
- Never nudged: a busy or asking agent, a workspace a trigger just woke, a paused or `watch rm` PR, a review environment, or a paused or iceboxed workspace (unless `watch.nudge-thaw: true`; a hand-iceboxed one stays).
- A nudge never restarts an agent or recreates a workspace. `watch.nudge: false` turns nudges off.

### Saving CI

- A draft last pushed more than `watch.draft-hold-hours` ago (24; 0 off) gets no conflict or CI trigger and no conflict, CI or behind nudge. Bot feedback still fires. A push, marking it ready, **Wake the workspace** or your own request ends the hold.
- `watch.session` sets what a reopened agent starts on, `fresh`, `resume` or `auto`, for each of `conflict`, `ci`, `review` and `wait` (default `auto` for all four). `auto` starts fresh only when the last conversation has been idle for `watch.auto-idle-minutes` (default 60) and holds `watch.auto-context-tokens` (default 100000), where resuming would re-read it all uncached; it reads Claude transcripts, and resumes where it finds none. With several causes, any that resumes wins. With `watch.auto-sync` (default off) the watch first merges and pushes a conflicting branch itself when no agent is running and nothing is left to resolve.
- With `watch.skip-main-red` (default on), a PR whose failing checks are all red on the default branch gets no CI trigger or nudge about them. One workspace per repo is routed to fix the default branch (`pr status` shows it as `mainFix`), and the others are told to leave it alone. Checks match by name.
- With `watch.conditional-poll` (default on), GitHub's notification feed is asked before the PR list is probed. A real probe still runs every `watch.reconcile-minutes` (5) and a full read every 10 minutes. Refreshing your PR list reads in full.

### Watch commands

| Command | Does |
| --- | --- |
| `overbridge watch ls` | list watched PRs |
| `overbridge watch wake <owner/repo#n>` | send the workspace its task now; refused while a tick runs, the agent is busy or the watch is off |
| `overbridge watch toggle <owner/repo#n>` | pause or resume. On a PR opted out by `watch rm`, lets the watch retake it |
| `overbridge watch rm <owner/repo#n>` | stop watching for good |

In the window, **Pause watch** and **Wake the workspace** are in the More menu (`Ctrl-Space .`). `watch wake` and `watch toggle` are yours; the guard keeps them from agents. `worklist refresh`, `prs refresh` and `reviews refresh` go through the server when it serves them; `worklist refresh --force` skips its cache. A work row's checks and reviews can lag by 5 minutes.

### Webhooks

Unless `watch.webhooks.enabled` is false, the server also listens on `127.0.0.1:<port>/webhook` (loopback only). GitHub cannot reach it until you set up delivery: see [webhooks](https://daviddudson.github.io/overbridge/docs/guides/webhooks/). Webhooks add speed, not coverage.

| Rule | Value |
| --- | --- |
| Signature | every delivery needs a valid `X-Hub-Signature-256` |
| Secret | from the variable named by `secret-env` or the output of `secret-command` (no shell, 10 s limit, cached 5 minutes); else a random one in `<root>/.overbridge/webhook-secret` (0600). A failing `secret-command` answers 503 |
| Replays | a `X-GitHub-Delivery` id is ignored for an hour |
| Body | over `max-body-kb` answers 413; `ping` answers 200 |
| Events | `pull_request`, `pull_request_review`, `pull_request_review_comment`, `issue_comment`, `check_suite`, `check_run`, `push` |
| Effect | drops the cached reads of the named PRs and asks for a watch tick. A draft hold and `skip-main-red` still apply |

## Pausing and relaunching

### Icebox and pause

A paused workspace resumes by itself: it waits on a blocker, a wait condition, a check, the inbox, the machine or a Claude login. An iceboxed one waits for you to thaw it, including one whose trigger can no longer fire. One in local review is neither. The window's Work screen lists both under **Held** (`v` cycles List, Graph, Held); **Thaw** or `z` thaws one.

`overbridge icebox <name>` iceboxes a workspace: it refuses with uncommitted or unpushed work, else stops apps and queued checks, writes a handoff and ends the agent. Claims and worktrees stay.

| Command or key | Does |
| --- | --- |
| `z` on the workspace list | icebox or thaw that workspace |
| `overbridge thaw <name> [--prompt <text>]` | reopen; the agent continues and reads the handoff, then does the prompt instead of the handoff's Next line |
| `icebox <name> --prune` | also delete the repo's `icebox.prune` paths (only ignored, untracked ones; never `.git` or `.claude`) |
| `icebox <name> --drop-worktree` | also remove the worktrees, keeping claimed branches; `thaw` recreates them. Refused when ignored files (such as `.env`) would be lost |
| `overbridge pause <name>` | stop the agent, keeping queued checks and accepting unsaved work, until an inbox event thaws it (`icebox --wait-inbox` until the next major release) |

`start` and `tab` on a paused or iceboxed workspace thaw it with their `--prompt`. With `icebox.idle-days` set, the sidebar suggests iceboxing a workspace whose PRs are all drafts and idle that long. The merged-PR check removes iceboxed workspaces too.

### Iceboxed reasons and waking

When an agent's turn fails because the Claude login expired, its card reads "login expired". While it lasts, overbridge wakes and starts no agent, holds every inbox, and sends one desktop notification. An agent you open still starts, so you can log in there. Run `/login` in any agent: each stopped workspace then gets a `login` inbox event and continues. A login made elsewhere is noticed from `claude auth status` within seconds. Ending the failed session or removing its workspace also clears its record; to clear a stuck hold by hand, delete `login-expired` in the meta folder (`<root>/.overbridge`). A logged-out workspace is grouped as paused, and the window still lists it among what needs you until you log in. overbridge reads no credential and never logs in for you.

An unread inbox event revives its workspace: a dead session reopens for an event less than a day old, and an iceboxed one thaws when its reason allows. `info`, `message` and `agent-done` events never do.

| Reason | Set by | Check results | Tasks (review, CI, conflict, proposal, blocker) |
| --- | --- | --- | --- |
| `frozen` | `icebox` | stays | stays |
| `blocked` | `block` | stays | thaws, lifting the block |
| `paused`, `local review`, `check-wait`, `inbox-wait` | machine pressure, local review, queued checks, `pause` | thaws | thaws |

`blocked`, `paused` and `local review` take only events that arrived after the icebox.

### Wait

`block` stops the agent until the blocker merges; the event that says so starts it again.

| Command | Unblocks when |
| --- | --- |
| `overbridge wait <name> --until <condition>... [--pause]` | the first condition is met or can no longer be: `pr-merged:<pr>`, `pr-broken:<pr>`, `pr-passes:<pr>`, `issue-pr:<issue>`, `issue-merged:<issue>`, `issue-closed:<issue>`, `main-passes:<repo>`, `run-done:<repo>/<workflow.yml>@<branch or tag>` (a run that finishes after you register), `cpu-below:<percent>/<window>`, `after:<30m\|2h\|1d\|ISO time>`. An inbox event says which. Needs the watch on. With `--pause` (`--icebox` until the next major release) it is paused until then; a thaw of a frozen or blocked workspace clears the waits. A workspace with a wait is never removed by itself. From the next major release, waits that can never be met leave it iceboxed instead of waking it |
| `overbridge block <name> --on <workspace>` | the blocker's PRs merge. A blocker removed any other way sends it an inbox event saying so, which thaws it (from the next major release it stays iceboxed). Refused: itself, a missing or departing blocker, a cycle |
| `overbridge block <name> --on-pr <owner/name#n \| PR URL>` | the PR merges, or its CI fails or it conflicts on a head not yet seen. Needs the watch on and the PR open. A PR closed unmerged sends it an inbox event saying so, which thaws it (from the next major release it stays iceboxed). The only way to follow a PR you did not open |

Blocking refuses and writes a handoff as `icebox` does. An agent may block only its own workspace; the orchestrator any. `thaw` clears the block.

### Inbox and tasks

A merge conflict, red CI, review comments, a failed check, a merged or broken blocker, a message, a proposal change or a finished background agent opens a task (or reopens the done one of the same source).

| Command | Does |
| --- | --- |
| `overbridge inbox ls [--unread] [--json]` | list events, most urgent first, without marking them |
| `overbridge inbox wait [--timeout <s>] [--json]` | return unread events, else the first to arrive, and mark them read (default 300 s, max 540) |
| `overbridge send <workspace> <text>` | message a workspace's inbox; refused when paused or iceboxed |
| `overbridge task add <title> [--kind impl\|commit\|ack\|ci\|conflict\|ac] [--after <ids>]` | add a task (`ac` is an acceptance criterion) |
| `overbridge task dep <id> <on>` | make a task wait on another |
| `overbridge task start <id>` | start or reopen |
| `overbridge task resolve <id> done\|obsolete\|skipped\|blocked\|failed [--note <text>]` | end it. All but `done` need a note; `done` is refused while it waits on another |
| `overbridge task ls` / `task status` | list and counts (`--json`) |

### Explore

`overbridge explore sync <repo>` fast-forwards a detached checkout of the repo's default branch at `<root>/@explore/<repo>`, unless a tracked file changed or it has its own commits. `explore sync` and `explore shell` are refused from the next major release.

### Handoffs and relaunch

| Command | Does |
| --- | --- |
| `overbridge handoff new [--reason context\|manual]` | write a skeleton to `<ws>/.overbridge/handoffs/` |
| `overbridge handoff latest [--list]` | print the newest and whether each repo still matches (`match`, `moved-forward`, `drift`) |
| `overbridge handoff picked-up [file]` | mark it picked up |
| `overbridge relaunch <name>` | handoff, then restart the agent on `/read-handoff` |

Relaunch flags. The settings replace earlier ones and persist for `up`, `tab` and `thaw`:

| Flag | Effect |
| --- | --- |
| `--fresh` | new conversation |
| `--prompt <text>` | request to carry out after the handoff |
| `--no-code-mode` | agents start with Code Mode on (`CLAUDE_CODE_EXPERIMENTAL_CODE_MODE=1`); this sets it to 0 |
| `--chrome` | adds Claude Code's `--chrome` |
| `--env NAME=VALUE` | any variable except `OVERBRIDGE_*` |
| `-- <args>` | passed to the agent |
| `--keep-launch` | restart on stored settings; takes no launch setting |
| `--force` | stop a mid-turn agent |

With no flags, the root `agent-launch` applies:

```yaml
agent-launch:
  claude:
    env: { CLAUDE_CODE_EXPERIMENTAL_CODE_MODE: 0 }
    args: [--chrome]
```

- Agents may relaunch: the orchestrator any workspace, a workspace only itself, and only with `--no-code-mode`, `--chrome`, `--prompt`, `--fresh` and `--force`.
- A Claude process that exits is restarted with `--continue` (not after `/exit`).

To have an agent write a handoff at a phase boundary, set a context threshold in the root `config.yml`:

```yaml
work:
  handoff:
    context-pct: 70
```

`overbridge phase` then prints the instruction when it changes the phase or stack layer and the context window is more than that percent full. It says nothing with no reading from the last 10 minutes. Unset is off.

### Models and roles

| Command | Does |
| --- | --- |
| `overbridge model <name> <model>` | relaunch on a model; persists for `up`, `tab`, `thaw`. `default` drops it |
| `--effort <low…max\|default>` | set reasoning effort |
| `--when-idle` | apply after the current turn, with no handoff |
| `overbridge model <name>` | print the starting model |
| `overbridge model <name> --check` | send one short request with that model: `ok`, `unrecognized_model` (exit 1) or `unknown (<why>)` |
| `overbridge model @root <model>` | the orchestrator's model |

`agent-roles` in the root `config.yml` gives each role a `model` and `effort` (`low`, `medium`, `high`, `xhigh`, `max`):

```yaml
agent-roles:
  orchestrator: { model: claude-opus-5-6, effort: high }
  implementer: { model: claude-opus-5-6, effort: high }
  reviewer: { model: claude-opus-5-6, effort: high }
  check-wake: { model: claude-sonnet-5-6, effort: low }
```

| Role | Applies to |
| --- | --- |
| `orchestrator` | the orchestrator |
| `implementer` | every workspace agent |
| `reviewer` | the `default`-model personas of a review panel |
| `check-wake` | a finished check thawing or reopening an agent; unset fields come from `implementer` |
| `planning` | a planning, spike or design run, over `implementer`; `high-usage: { at, effort }` swaps the effort once the 5-hour or weekly limit is `at`% used |

`repos.<name>.agent-roles` sets any role but `orchestrator` for one repo, field by field over the global one. A workspace with several repos launches with the roles of the first repo added to it; a review takes the reviewer role of the repo it reviews.

The GUI's Settings > Agents page edits the same keys, for every repo or one.

A role takes effect when an agent starts or is relaunched. An automatic restart after an unexpected exit keeps the old role. `overbridge model`, `relaunch -- --effort x` or `agent-launch` args replace it. Unset roles change nothing.

## Cleanup scan

`overbridge cleanup [--json] [--no-fetch]` reports every workspace the merged-PR check does not remove, plus orphan folders. It removes nothing. `state.json` keeps the last 20 removals under `cleanups`.

| Verdict | Meaning |
| --- | --- |
| `remove` | every claimed PR merged (or a PR naming the item merged from another branch); or the item is done with no open PR; or a `task/` branch with no PR or commits and a session at rest; or an orphan |
| `review` | as above, but something would be lost: uncommitted changes, commits on no remote and in no merged PR, a stash, extra files, or a mid-turn session |
| `rebind` | named for a done item and holding an open PR for a different one |
| `ask` | no PR, no commits, nothing unsaved, item not done: never started |
| `keep` | work in progress, or a read failed |

| Command | Does |
| --- | --- |
| `overbridge rm <name>` | remove a workspace, or an orphan (refuses unsaved work or extra files without `--force`) |
| `overbridge rm <name> --local` | print what exists only on this machine, with a digest |
| `overbridge rm <name> --backup <digest>` | push that to `backup/<name>/<sha>` branches, then remove. Refused for orchestration, admin, review, paused and iceboxed workspaces |
| `overbridge cleanup mark --reason <why> [--items a,b]` | an agent's "no PR to ship" mark; `release --cleanup --reason <why>` also frees the claim. A later commit, push or PR clears it (`cleanup unmark` removes it). Removal saves the scratch folder's reports (`.md`, `.html`, `.pdf`, `.csv`, `.txt`, `.json`) to `.overbridge/outputs/<ws>`. Tool `cleanup_mark` |
| `overbridge branches prune [--repo <name>] [--dry-run]` | delete local branches that are merged, closed or fully on a remote; keeps claimed, stacked, checked-out, default, open-PR and unpushed ones |
| `branches prune --remote [--delete] [--keep <glob>]... [--grace-days <n>]` | report remote branches of merged PRs (grace 7 days), delete only with `--delete` |

The server runs the local prune every `life.branches.interval` (6h; the first run only reports) and deletes remote branches only for `life.branches.remote.repos`. A read that fails leaves its workspace at `keep`. Limits: [`life.cleanup`, `life.remove` and `life.branches`](config-sections-reference.md#life). The `/cleanup` skill runs the scan and removes what you confirm.

## Commands inside a workspace

```nu
overbridge checkout app feat/login        # add the repo if missing, claim and switch
overbridge checkout infra '#42'           # pick up a PR
overbridge pr                              # record PRs for claimed branches
overbridge release app                     # free a claim
overbridge status --all                    # claims, PRs, stacks, waits; `from <branch>` marks a re-bound workspace
overbridge find login                      # workspaces, claims, inbox events, requests and tasks holding every word
overbridge item brief 12                   # one JSON document for a work item: body, comments, lineage, PRs, claims, proposed branch
overbridge pr checks                       # the PR's checks, from the server's shared read
overbridge pr status                       # one JSON line with the next action
overbridge pr context                      # threads, reviews, failing checks with log tails, conflicts
overbridge gh issues 12 13 14 --repo o/r   # many issues and PRs in one cached call
overbridge gh diff 12 --repo o/r           # one PR's diff
overbridge ci logs app --pr 42             # failing step output (last 40 lines; --tail n, --run id, --job id)
overbridge shell app -- just test          # run in the repo's dev shell
overbridge check app -- just test          # the same, through the check queue
```

`overbridge help` lists every command.

### Work items

| Command | Does |
| --- | --- |
| `overbridge item create --tech-debt` | file an item under `project-management.tech-debt` |
| `overbridge item close <id> --done\|--partial [--gap text\|--gap-file -]` | close, or comment and leave open; files the gap as a new item under the same parent. Safe to rerun. Jira closes to `Done` |
| `overbridge item edit <id>` | `--title`, `--body`, `--body-file`, `--add-label`, `--remove-label`, `--add-assignee`, `--remove-assignee` |
| `overbridge item comment <id> --body\|--body-file` | comment |
| `overbridge item reopen <id> [--status <name>]` | reopen (Jira state `To Do` by default) |

## Layout

```
~/workspaces/               ($OVERBRIDGE_ROOT)
  repos.toml                registry: [repos.<name>] url, default_branch?
  .bare/<repo>.git          bare clones
  .overbridge/state.json    claims, lock-protected
  .overbridge/              check queue, app and agent state (`<meta>`)
  <ws>/                     named for its work item
    CLAUDE.md               generated workspace rules
    .claude/settings.json   OVERBRIDGE_NAME env + guard hook
    <repo>/                 worktree
```

`<meta>` below is `<root>/.overbridge`.

## Automerge

A workspace's PR is merged without an agent when all hold:

- the repo and PR are yours, and the PR targets the default branch;
- it is not a draft, every check passed and GitHub reports `CLEAN`;
- no open review thread, requested change or bot review in progress;
- no open PR stacked on it, and the worktree has nothing the PR lacks.

Admin, review, paused and iceboxed workspaces are skipped. A draft holds the PR. `watch.automerge: false` (or `watch.enabled: false`) turns it off.

### GitHub auto-merge per repo

`agent.auto-merge: true` in the root `config.yml` (under `defaults`, `owners.<owner>` or `repos.<name>`, default off) turns on GitHub's auto-merge for every open PR you authored in a registered repo, claimed or not. It needs the watch on; `watch.automerge` does not affect it. A PR is left alone when any holds:

- it is a draft (it gets auto-merge once ready), from a fork, or not based on the default branch;
- another open PR is stacked on it;
- changes were requested, or auto-merge was turned off on it before, by you or by GitHub (which can turn it off when a PR goes back to draft);
- its worktree has work the PR does not, or only an admin, review or iceboxed workspace has it;
- it could already merge: GitHub refuses auto-merge then, and overbridge does not merge it for this setting.

Where the repo does not allow auto-merge, the automation log says so.

Turning the setting off in config stops new arming only (a workspace override (`overbridge override`) that turns it off also disarms its PRs). A PR already armed keeps auto-merge until you turn it off there (`overbridge prs act no-auto <owner/repo#n>`, or on GitHub).

## Armada

An armada runs an epic or a set of tickets: each item gets a workspace once what it waits on allows. The `armada` skill proposes dependencies and creates it.

| Command | Does |
| --- | --- |
| `overbridge armada create <name> --file <json> [--mode merge\|pr] [--focus <item>] [--priority <1-99>]` | create |
| `armada focus <name> [<item>]` | set the item to finish first; no item clears it |
| `armada priority <name> <1-99>` | order its tickets against other armadas'; lower first, 2 when unset |
| `armada ls`, `status`, `add`, `drop`, `dep`, `retry`, `pause`, `resume`, `rm [--workspaces]`, `tick` | manage. `rm` keeps the workspaces unless `--workspaces` removes those with no unsaved work that you did not icebox |
| `armada loop <repo>#<id>... [--at-once 1-3]` | run unrelated ready tickets, `--at-once` (default 1) at a time |
| `armada blocked --on <item> --why <text>` | from a workspace agent: icebox until it can go on |

- `merge` mode: an item starts once its blockers merge. `pr` mode: once the blocker's PR is up, on top of its branch (`stack.style` `gh-stack` also links them; `none` follows merge rules; stacks stay within `stack.max-depth`).
- An item counts as merged only once its change is on the default branch; a PR merged into a blocker's branch that never lands is reported stalled.
- A focus item holds the others: until it lands, only it and what it waits on, directly or not, start or thaw, even with free slots. Running workspaces carry on. If nothing in that chain can move (stalled, blocked, waiting on you or iceboxed; an open PR awaiting review does not count), other items fill the slots and `armada status` says why. Landing clears the focus.
- The loop is the armada named `loop`. A ticket frees its place when its PR opens or its agent is waiting on you. A new list keeps the tickets that already have a workspace, and `armada pause loop` starts no more.
- The watch runs it (`watch.enabled`). Defaults: [`armada.mode` and `armada.max-parallel`](config-sections-reference.md#armada).

## How many workspaces

For each repo, overbridge learns from the last 7 days of checks an **ideal** (most workspaces with a mean check wait under 10 s) and a **max** (under 30 s). With too little history both are 8. `overbridge history --by capacity` shows them.

A workspace is active while Claude or a subagent works, or a check is queued or running, and for 5 minutes after creation or thaw. Idle, iceboxed, admin and review ones do not count.

- Over the ideal, `start` and `new` warn, and armadas start and thaw nothing.
- Over the max, an agent's `start` or `new` asks you. Yours are never blocked.

Root `config.yml`: `max-workspaces: dynamic` (default), a number, or `off`.

## Claude Code plugin

Every workspace and orchestration Claude loads both plugins from the installed overbridge; you don't install them. `overbridge start` stops if the install has none, and warns if Claude has another `overbridge` marketplace (remove it with `claude plugin marketplace remove overbridge`).

`plugin/` (`overbridge`) skills:

| Skill | Does |
| --- | --- |
| `loop-item` | the one entry point for a work item: scope gate, plan approval, implement, self-review, PR. `--no-pr` or `loop.pr: false` stops before the PR; `--tech-debt "<problem>"` files it first |
| `scope-item`, `plan` | scope verdict; open design questions, designs, contracts and baselines on a plan page |
| `ship-pr` | commit, review panel, push, PR or stack, request Copilot and CodeRabbit reviews (CodeRabbit at most once, on a draft). Does not wait for CI |
| `propose-changes` | submit changes that need [approval](#approvals) |
| `pickup`, `merge-main` | act on review feedback (a PR by URL, number, item id or branch); merge or rebase the default branch |
| `read-handoff` | continue from a handoff |
| `workspace`, `workspace-admin` | work inside and across workspaces |
| `armada`, `whip`, `cleanup` | orchestrator: run sets of items; message workspaces with outstanding work (`--revisit`: ask about branches ahead of main; `--dry-run`); remove finished ones (`--dry-run`) |
| `update-library`, `audit-vulns`, `audit-arch` | dependencies (`audit-vulns` needs a GitHub repo) and architecture |
| `audit-everything` | every audit above and below, plus a security review of the default branch, merged into one ranked report. Files nothing before approval |
| `audit-ci` | read recorded CI runs: a ranked plan to cut wall clock, runner minutes and failures. Reports only |
| `audit-history` | review noise, preventing recurring findings, time and context use, slow tools, unneeded questions |
| `writing`, `distill` | writing rules; shorten agent instruction files |

`plugin-review/` (`overbridge-review`): `mob-review` (by PR URL, number, item id or branch, checking it out first), `update-personas` and the `persona-*` reviewers (readability, structure, failure-paths, tests, ui, ui-input, performance, security, production-protector, ac-check, skills, github-actions, database, rust-best-practice). `mob-review` also runs the built-in `code-review` skill and, unless `review.coderabbit.enabled` is `false`, the CodeRabbit CLI. `ship-pr` runs it before the push (`loop-item` does when `review.ship-pr` is `false`).

Skills read the repo's `overbridge.yml` (`project-management`, `commands`).

### Personas

- Repo-local personas: `review.local-dir` (default `.overbridge/personas`), as `<name>/SKILL.md` or `<name>.md`. A same-named one replaces a built-in.
- `persona-dirs` in the root `config.yml` (absolute, `~/` or root-relative) adds shared `persona-*` folders, read after built-ins and before repo ones.
- `extends: <name>` in the frontmatter makes an addendum read by the `<name>` reviewer; it never runs alone. `review.exclude` takes its name too.
- Guard keys in the frontmatter say when a persona has work: `guard-paths`, `guard-files`, `guard-lines`, `guard-tests`, `guard-exclude`, `guard-min-lines`, `guard-item`, `judge-hunks`, `panel-model` (values are JSON). Without any it always runs. The built-in `tests` persona needs a changed test file and `readability` a changed comment or doc line.

```yaml
# <root>/config.yml
persona-dirs:
  - ~/team-skills
```

### Review commands

| Command | Does |
| --- | --- |
| `overbridge review plan [--base <ref>] [--out <dir>]` | write the diff, files, PR and item text and Copilot comments to a folder; print the base, panel, waves and size (`split` from 400 changed lines) |
| `overbridge review aggregate <dir> [--own\|--theirs]` | merge the persona results, drop duplicates (and style nits on others' code), rank, record a `review` history entry, print next steps |
| `overbridge review status <dir>` | which reviewers have written results |
| `overbridge review outcome <dir> --fixed <ids> --skipped <ids> [--confirmed <ids>] [--contradicted <ids>]` | record what became of findings |
| `overbridge review mark` | mark this tree as reviewed |
| `overbridge review stats [--days n] [--repo r] [--ws w] [--json]` | runs, times, findings, fixed and duplicate rates, cost |
| `overbridge review coderabbit <dir>` | run the CodeRabbit CLI on the planned diff; needs CLI 0.9+ and `coderabbit auth login`. Limited, signed out or failed runs show as skipped or failed, never clean |
| `overbridge review ask [--ws <ws>] [--file <path>] [--line <n>] -- <question>` | yours only: ask a review workspace's agent (the GUI's "Ask about this change"); it answers with `review answer <id> --body <text>` |
| `overbridge review draft` (`--file <path> --line <n> [--left]` or `--finding <id>`) `--body <text>` | your own line comment; `review draft <id> (--body <text> \| --discard)` edits it. From the next major, comment on the Reviews screen instead |
| `overbridge review summary --body <text>` (`--write` asks the agent) | the review's overall comment. From the next major only an agent runs it, when asked; write it on the Reviews screen |
| `overbridge skills lint [dir...]` | check skill files, including a `SKILL.md` body over 25,000 bytes, hidden characters, piped downloads and approval-bypass flags; `skills-lint: allow <rule>` on a line allows an intended command |

### Workflow commands

| Command | Does |
| --- | --- |
| `overbridge ship prepare` | `ship-pr`'s state as JSON: branch, claim, stack, item, ahead, PR, `dirty`, `own`, `approvals`, `preCommit`, `watch` |
| `overbridge sync-main [--merge\|--rebase] [--check\|--auto]` | merge or rebase the default branch (`sync.strategy`; stacks rebase, with a `<branch>-pre-rebase-backup` ref). Refuses a dirty tree, the default branch, a detached HEAD or a stack. Stops at the first conflict; never pushes unless `--auto`. `--check` only reports. Recorded resolutions (`rerere`) are replayed and committed; what is left comes with its conflict hunks and each side's commit subjects. `--auto` merges and pushes only a sync that needs nobody |
| `overbridge stack verify [--fix] [--below a,b]` | check that pushing a stack's lower branches drops no origin commit |
| `overbridge stack policy [--layers <branch>:<lines>:<files>[:independent],... --trunk <branch>]` | the repo's `stack:` rules, and a PR plan (exit 1 when `max-depth` refuses) |
| `overbridge pr request-reviews [repo] [--pr n]` | ask Copilot, and CodeRabbit on an unanswered draft |

Nothing waits on CI: agents push and stop, and the watch brings them back. The guard refuses `gh pr checks --watch`, `gh run watch`, a loop over `gh pr|api|run` and a loop around `overbridge check`.

### Agent gate

A hook paces subagents across all workspaces: a new one waits while `max-running` (6) run or every core is over `max-cpu-percent` busy (85), and is refused after `wait-seconds` (600). Set them under `agent-gate` in the root `config.yml`, or `agent-gate: false`.

### Page and video images

Both write to the scratch folder's `media` with no network. Without `--out`, a run never replaces an earlier image.

| Command | Does |
| --- | --- |
| `overbridge render <page.html> [--size WxH] [--out name]` | render a local page to PNG in `<scratch>/media` with no network. Linux with `bwrap` 0.10+ and `chromium` (or `OVERBRIDGE_BROWSER_BIN`). The input is a file in the workspace or scratch folder; for a Zola site, build with `zola build -u file://$PWD/site/public` |
| `overbridge frames <video> (--at s,... \| --every s) [--crop WxH+X+Y] [--out name]` | frames of a local video as PNGs in `<scratch>/media` with no network, at most 100. Linux with `bwrap` 0.10+ and `ffmpeg` |

### Audited commands

Each acts only for the bound workspace and is recorded in its history.

| Command | Does |
| --- | --- |
| `overbridge override ls <ws>` | one workspace's agent-risk settings, each inherited or overridden |
| `overbridge override set <ws> <key> <value>` | override one for that workspace, live, above every config layer. The user only; audited |
| `overbridge override reset <ws> <key>\|--all` | go back to the inherited value. The user only; audited |
| `overbridge repo unlock [repo]` | remove a stale `index.lock` (over 60 s old, no git process holding the worktree) of this workspace's worktree |
| `overbridge shot gui <scenario> [--size WxH] [--bin path] [--out file.png]` | screenshot `ob-gui` on a stub scenario into the scratch folder (default `shots/<scenario>-<size>.png`; `--bin` defaults to `target/debug/ob-gui`, built first). Linux, with `cage`, `grim`, `wlr-randr` and lavapipe: run it in the dev shell |
| `overbridge shot diff <before.png> <after.png>` | print `identical`, or the changed pixel count and the box around it (`WxH+X+Y`), for two PNGs in the workspace or its scratch folder |
| `overbridge plan page <plan.json> [--check]` | check a plan manifest and write `plan.html`. Refuses open questions, a `ui` change with no design, an `api` or `db` change with no example, a `perf` change with under three baseline runs |
| `overbridge pr receipts <repo> <manifest.json> [--pr n] [--check]` | publish a PR's evidence (screenshot, recording, perf, transcript, diagram; [format](../plugin/skills/ship-pr/receipts.md)). Refuses missing evidence, a `changed` entry with no `before`, or a file that looks like a credential. Needs `pr-artifacts: true`, the [gh-pr-artifact](https://github.com/github/gh-pr-artifact) extension and the Pull Request Artifacts preview |
| `overbridge pr reply <thread-id> (--body t \| --body-file f\|-)`, `pr resolve <thread-id>` | answer or resolve a bot's review thread on a claimed PR. A thread a person wrote in is refused, as is a review environment |
| `overbridge scratch-tree <repo> <rev>`, `scratch-tree ls`, `scratch-tree rm <path>` | throwaway detached worktree in the scratch folder (at most five) |

### Skill extensions

A Markdown file at `<dir>/<skill>/<phase>.md` (or `<dir>/all/<phase>.md` for every skill with that phase) extends a skill; on conflict it wins. Directories, least specific first: each entry of `skill-extensions` in the root `config.yml` (absolute, `~/` or root-relative), then the repo's `.overbridge/ext/`. `overbridge ext list` shows the files, `overbridge ext <skill> <phase>` prints one phase. See [extending overbridge](https://daviddudson.github.io/overbridge/docs/guides/extending/).

| skill | phases |
| --- | --- |
| `ship-pr` | `commit`, `screenshots`, `pr-body`, `post-pr`, `prose` |
| `loop-item` | `read-item`, `plan`, `create-item` (`--tech-debt` only) |
| `scope-item` | `verdict` |
| `pickup` | `fix`, `prose` |
| `update-library`, `audit-vulns` | `create-item`, `prose` |
| `mob-review` | `panel` |
| `read-handoff` | `write`, `resume` |

### Mods

A mod is your own Claude Code plugin (a folder with `.claude-plugin/plugin.json`). Every workspace Claude loads all mods; the orchestrator loads none.

| Command | Does |
| --- | --- |
| `overbridge mods install <git-url\|path> [--name x]` | clone a git URL, or link a folder; removed if `claude plugin validate` fails. Refuses a taken name |
| `overbridge mods update [name]` | `git pull --ff-only` and revalidate; a failing pull is reset |
| `overbridge mods ls` | name, version, source, validity, bundled mods too |
| `overbridge mods rm <name>` | delete a cloned mod, or only the link |

- Folder: `~/.claude/mods` (`$CLAUDE_CONFIG_DIR/mods`), or `mods-dir` (root only).
- An edit to a linked mod applies after `/reload-plugins`; a new mod loads in workspaces started afterwards.
- `mods-off` (root only) lists mods, yours or bundled, by plugin name. No workspace loads them from its next start or resume. Settings, Mods in the window edits it. A mod's drawings show only in the Claude Code view.
- Bundled mods (such as `compact-work`, whose REPL rows say why a script ran and what it did) load from the package; your mod of the same name overrides one. `bundled-mods: false` turns them off.
- A mod's hooks run outside the workspace guard, so `install`, `update` and `rm` refuse to run under Claude.

## Agent

Workspaces run Claude Code (`claude`), the only value of the root `agent` key and of `--agent` on `start` and `new`. Without `--agent`, the root `agent-rules` picks by the item's `priority`, `labels` or `parent`.

The root `pr-label-rules` adds labels to a PR from its work item when `overbridge pr` first records it (`overbridge gh pr create` runs it). Each rule has `add` and at least one of `labels`, `priority`, `parent` and `fields` (a Jira field key, or a GitHub issue field name, `type` or `milestone`). Every matching rule applies. Only an open PR you authored is labelled.

### Approvals

`agent.approvals` sets which changes need your approval before they land. On, the agent submits them with `overbridge propose`; off, it edits directly.

| Key | Covers | Default |
| --- | ------ | ------- |
| `agent-files` | `CLAUDE.md`, `AGENTS.md`, skills, `.claude/`, rules | `false` |
| `readmes` | `README`, `CHANGELOG` | `false` |
| `docs` | prose under `docs/`, doc-site pages, other `.md`, `.mdx`, `.rst`, `.adoc` | `false` |
| `comments` | comments in code files | `true` |

```yaml
defaults:
  agent:
    approvals:
      docs: true
```

- Root `config.yml` only (`defaults`, `owners.<owner>`, `repos.<name>`). A multi-repo workspace takes the strictest. Changes apply from the next launch.
- Where comments need approval, agents add none while working; before shipping, at most three per file are proposed.
- Comment tools: `comment_recommend_table` reads `[{file, line, text, why}]` and `comment_recommend_apply` inserts chosen rows.

### Local review

Where `agent.local-review` asks, the agent marks finished work instead of shipping it. Order: repo, owner, root `defaults`, `watch.local-review`, then your GitHub role (off for ADMIN, on otherwise).

| Command | Does |
| --- | --- |
| `overbridge local-review ready --summary "<line>"` | mark ready |
| `local-review risk --file <path> [--lines a-b] --why "<line>" [--repo r]` | flag a risky chunk |
| `local-review status [--ws w]`, `local-review clear` | why it is or isn't listed; take the mark back |

Review it in Local review (`Alt-L`, `enter`). A waiting agent at rest for `watch.local-review-idle-minutes` (30) is set aside for local review; Enter thaws it.

### Propose changes

`overbridge propose` is the approval gate. In a workspace it takes only the kinds [Approvals](#approvals) turns on, and refuses code (a diff mixing comments into code is code). Outside a workspace's folders (`--dir` names the folder) everything is a proposal.

| Command (tool) | Does |
| -------------- | ---- |
| `propose add --why <reason> --diff <diff> [--applied]` (`propose_add`) | submit one file's change; `--applied`: already in the tree (deny reverts) |
| `propose add-comments <proposals.json>` (`propose_add_comments`) | one proposal per comment |
| `propose reply <thread-id> --body <text> --why <reason>` (`propose_reply`) | reply to a review thread of a claimed PR, posted on approval |
| `propose update <id> --diff <diff>` (`propose_update`) | send the revision you asked for |
| `propose review [--timeout-seconds n]` (`propose_review`) | open the review and wait |
| `propose status` / `propose clear` | result without waiting; forget decided ones |
| `propose withdraw <id>` (`propose_withdraw`) | remove an open proposal |

Decide in Proposals (`Alt-P`), which shows the workspace's changes one at a time in the diff view: `a` approve, once every changed line has been on screen, `d` deny, `c` ask for a change, `e` edit the reply or apply and open the editor; `y` confirms. A hook also reminds the agent, once per file per turn, when an edit needs approval.

## Install

Needs Claude Code, `git` and `gh` on PATH, and a desktop to show the window. SSH and headless use are not supported.

### Release binaries

Each [release](https://github.com/DavidDudson/overbridge/releases) has `overbridge-vX.Y.Z-<target>.tar.gz` with a `.sha256`, for `x86_64-linux`, `aarch64-linux` and `aarch64-darwin`.

1. Unpack it and keep the folder whole: `ob`, `obd`, `ob-hook` and `ob-gui` sit beside `share/overbridge` (plugins and bundled mods).
2. Link `ob` as `overbridge`, and `ob-gui`, from a `PATH` folder.
3. Set `OVERBRIDGE_SELF=overbridge` in your shell profile.

Verify with `gh attestation verify <archive> --repo DavidDudson/overbridge`.

### Upgrade and migrate

```sh
overbridge upgrade [<version>]   # update this install, then run the new binary's migrate
overbridge migrate [--dry-run]   # apply what is pending; --dry-run lists it
```

| Install | `upgrade` |
| --- | --- |
| release archive | downloads, checks the `.sha256` and swaps the files (needs `curl` and `tar`) |
| Homebrew | `brew upgrade overbridge` (latest only) |
| Nix, source build | changes nothing; rebuild, and the next command migrates |

It then updates Claude's plugin marketplace, runs `migrate` and checks the root `config.yml`. Restart running Claude sessions. `migrate` runs each step once (recorded in `<meta>/migrations.json`); a failed one changes nothing, and under Claude only `--dry-run` runs. It also lists the [changelog](https://daviddudson.github.io/overbridge/changelog/) entries that are new since its last run.

After an upgrade that no `upgrade` ran (a flake update, `brew upgrade`, an unpacked archive), the first command you run in a terminal, `overbridge serve` included, applies what is pending and reports it on stderr. Agent hooks, `guard`, commands run under an agent and runs with no terminal never do. A migration with a step for you stays pending, with a note to run `overbridge migrate`. A migration that fails changes nothing, is reported, and is tried again.

### Nix

`packages.<system>.default` installs `ob`, `obd`, `ob-hook`, `ob-gui` and an `overbridge` wrapper.

Use `github:DavidDudson/overbridge/release`, as a `nix profile install` target or a flake input, to take `ob`, `obd`, `ob-hook` and `ob-gui` from the release archives on x86_64 and aarch64 Linux. The branch moves once each stable release finishes; a stable or nightly tag works the same way. `aarch64-darwin` and `main` compile from source. A release ref installs the published binaries even when you edit its Rust code: delete `nix/prebuilt.json` to build your edits.

`homeManagerModules.default` installs it and runs `overbridge migrate` at each activation, so migrations happen at rebuild time:

```nix
{
  imports = [ inputs.overbridge.homeManagerModules.default ];
  programs.overbridge.enable = true;
}
```

| Option | Default | |
| --- | --- | --- |
| `programs.overbridge.enable` | `false` | install overbridge and migrate at activation |
| `programs.overbridge.package` | this flake's `default` package | the package to install |
| `programs.overbridge.root` | `~/workspaces` | the workspaces root to migrate (`OVERBRIDGE_ROOT`) |

A failed migration only warns; the rest of the activation runs.

### Releases

Versions are CalVer `YYYY.M.PATCH`.

| Channel | Released by | Breaking changes | Published as |
| --- | --- | --- | --- |
| main | every merge | off | nothing |
| nightly | daily, when `main` moved | on | GitHub prerelease `vYYYY.M.PATCH-nightly.YYYYMMDD` |
| stable | a merge with a compatible `fix:` or `perf:`, or a manual release run | off | GitHub release, Homebrew formula, docs site |

Breaking changes are off until released as stable; a nightly build or `OVERBRIDGE_NEXT=1` turns them on.

## Platforms

Linux (x86_64, aarch64) and macOS (Apple silicon). On macOS the filesystem ignores case and the guard's path checks do not.

## Environment

Every variable, its default and its effect: [Environment](https://daviddudson.github.io/overbridge/docs/reference/environment/).

Hooks and custom commands also get variables: see [Hooks](#hooks), [Buttons](#buttons), [Key bindings](#key-bindings) and [Extending](#extending).

## Limits

The guard is a guardrail, not a sandbox: it pattern-checks Bash, so an obfuscated command can get past. It ignores data such as heredoc bodies fed to `cat`, `-m` and `--body` values and `echo` strings, and resolves relative paths after a `cd`. `gh` aliases and custom `gh stack alias` names are not recognised.

### Sandbox (observe mode)

An audit of agent access, on by default, that blocks and prompts nothing. It records `would-prompt` and `would-block` accesses in `<meta>/sandbox/<workspace>.jsonl` (target and rule, never arguments). Root only. Keys: [`sandbox`](config-sections-reference.md#sandbox).

```yaml
sandbox:
  mode: observe          # observe (default) or off
  allow-mcp: []          # MCP servers whose tools pass; claude-in-chrome is would-block unless listed
  web-ports: ["47821", "3000-3999"]
  allow-exec: [overbridge, git, rg]
  allow-paths: ["~/.cache/nix"]
  rules:                 # first match wins
    - { id: gh-api, kind: net, match: ["api.github.com"], programs: [gh], action: allow }
```

`kind`: `net`, `localhost`, `fs`, `exec`, `tool`. `action`: `allow`, `prompt`, `block`. `programs` limits a rule to what those programs reach. The commands `find -exec` and `fd -x` run are judged like any other. `overbridge sandbox` prints `summary` (default), `events` (`--limit`, 50) or `suggest` (`--min`, 3); each takes `--ws`, `--kind`, `--hours`, `--json`.

## overbridge.yml

Per-repo rules, at the repo root. A missing file means defaults, and the [root `config.yml`](#root-configyml) can add to or override it. [`overbridge.schema.json`](../overbridge.schema.json) gives editor completion; [`overbridge.example.yml`](../overbridge.example.yml) shows every key.

```yaml
version: 1
project-management:
  name: github        # github | jira
  project: owner/repo # GitHub: owner/repo or project number; Jira: project key
apps: []
commands:             # all optional
  lint: pnpm lint
  typecheck: pnpm typecheck
  test: pnpm test
  build: pnpm build
  format: pnpm format
shell: nix develop --command
review:
  exclude: [performance]
ide: vscode           # vscode | zed | webstorm | none
```

| Command | Does |
| --- | --- |
| `overbridge config check [path]` | validate a repo file with the root config, or the root config alone |
| `overbridge config show [path]` | resolved config as JSON, source files on stderr |
| `overbridge config get <key> [path]` | one value; non-zero exit when unset |
| `overbridge config set <key> <value> [--repo name]` | write to the root `config.yml` (`--repo web`: under `repos.web`) |

`config set` keeps comments and layout; keeps numbers, booleans, `null` and flow collections typed (quote for a string: `'"5"'`); takes `--` before a value starting with `-`; refuses unknown keys, an invalid result, edits inside flow mappings or lists, and running from a Claude session.

Ready-made files for a GitHub and a Jira repo are in [configure a repo](https://daviddudson.github.io/overbridge/docs/guides/configure/).

Other sections with their own generated tables: [`stack`](config-sections-reference.md#stack) (default in the root file, overridable per repo), [`checkq`](config-sections-reference.md#checkq), [`life`](config-sections-reference.md#life), [`lsp`](config-sections-reference.md#lsp), [`state`](config-sections-reference.md#state), [`gui-views`](config-sections-reference.md#gui-views), [`gui-chat`](config-sections-reference.md#gui-chat), [`screensaver`](config-sections-reference.md#screensaver), [`armada`](config-sections-reference.md#armada), [`automation`](config-sections-reference.md#automation).

### Dev shells

`overbridge shell <repo> [--ws name] [--dir path] -- <cmd>` runs a command in the repo's `shell` and exits with its code. With no `shell`, or its program not on PATH, the command runs as is (with a warning in the second case).

`overbridge fmt <repo> [--ws name] [--dir path]` runs the repo's `commands.format` there and exits with its code. Agents format with it, so a sandbox rule needs no entry for the formatter itself.

| `shell` form | Behaviour |
| --- | --- |
| a prefix (`nix develop --command`) | each call runs `<prefix> <cmd>` |
| `{ enter, env, key }` | `env` runs once and its variables are cached under `$XDG_CACHE_HOME/overbridge/shell/` until a `key` file changes |

With one repo in a workspace the agent starts inside its shell; with several it starts plain and uses `overbridge shell` and `overbridge check`. The terminal button opens your `$SHELL` in the first repo's shell.

### Check queue

`overbridge check [repo] [--ws name] [--dir path] [--timeout-seconds n] [--force] [--fresh] [--quiet] [--tail n] [--grep re] -- <cmd>` runs a heavy command (lint, typecheck, test, build) in the repo's dev shell, queued across every workspace; several run at once if CPU and load allow. Default repo: the current directory's, else the workspace's only one.

| Flag | Effect |
| --- | --- |
| `--force` | skip the pass and failure caches |
| `--fresh` | rerun a cached failure |
| `--quiet` | one line on a pass, the last 40 lines of a failure |
| `--tail <n>`, `--grep <regex>` | only those lines; the exit code is unchanged |
| `--timeout-seconds n` | lower the time limit for one run |

| Exit | Meaning |
| --- | --- |
| command's code | ran |
| 75 | could not start within the wait; under an agent it keeps its place and reports later |
| 124 | time limit exceeded |
| 137 | no CPU for `stall-seconds`, or killed by signal |
| 143 | killed from the queue view |

**Rules.**

- One command per check. `;`, `&&`, `||`, `&` and newlines inside `sh -c` are refused; pipes and wrappers are refused by the guard. Use `--dir` instead of `cd`.
- A bare program found in `bin-dirs` (`node_modules/.bin`) runs from there, so no `npx`. `npx`, `bunx`, `pnpx`, `pnpm dlx`, `yarn dlx`, `bun x` and `npm exec` are refused.
- A server or watcher is killed at the limit: run it with `overbridge app`.
- Agents must run `tsc`, `vue-tsc`, `eslint`, `oxlint`, `vitest`, `jest`, `nx`, `playwright`, `ng`, `ngc`, `ng-packagr`, `karma`, `cypress`, `webpack`, `vite`, `esbuild`, `rollup`, `rspack`, `turbo`, `storybook`, `bun test` and the package scripts `build`, `test`, `lint`, `typecheck`, `e2e`, `compile`, `check`, `verify`, `ci`, `tsc` through `overbridge check`. Override with root `guard.require-check` and `guard.require-check-scripts` (an empty list turns it off).

**Reuse.**

- A pass on identical content (HEAD plus all changes, untracked included) is not rerun. A failure with exit 1 or 2 is replayed with its last 40 lines, for `checkq.cache.failure-max-age` (10m; tests 2m). Network errors, time limits and kills are never replayed.
- A command naming a git ref is reused while that ref's commit is unchanged (`check-queue.reuse-ref-checks`).
- Ignored files and the environment are not in the stamp. A command that reads the network needs `--force`.
- `check-inputs` in `overbridge.yml` keys a command's pass on the listed globs only (leading `!{a,b/**}` excludes):

```yaml
check-inputs:
  "bun install": [package.json, bun.lock]
  "just lint": ["src/**", justfile]
check-verify-only:
  - just lint
```

  A `check-inputs` pass is reused only in the worktree it ran in. `check-verify-only` names the commands with no effect there (tests, lint, a format check): their pass, or replayed failure, also counts in every other worktree of the repo with identical inputs. A match that is a submodule or a directory symlink keeps the result in its worktree, so exclude one the command does not read.

**Kinds.** Each check is recorded as `test`, `lint`, `typecheck`, `format`, `build`, `budget`, `deps`, `visual`, `docs`, `codegen`, `git` or `other`, from the program and subcommand it runs. `check-kinds` in `overbridge.yml` names what your own recipes check: a key is the command's leading words (`just check`) or a task name, and the longest match wins.

```yaml
check-kinds:
  "just check": lint
  gui-shots: visual
```

**Scope.** `overbridge check` refuses:

- `nx run-many` without `-p`, over `max-projects`, or with a `*` or `tag:` pattern; `nx affected --all`
- a `test`/`test:unit` target, vitest or jest run with no `--changed`, `--related`, narrow `--include` or spec path
- `--skip-nx-cache`, `NX_SKIP_NX_CACHE`
- `cargo test`, `nextest` or `clippy` with `--workspace` or `--all` (use `-p`)
- a `just` recipe named in `full-suite-recipes`
- under `lint: changed`, a lint of whole projects: `eslint` without file paths, `nx lint`, `nx run <p>:lint`, `-t lint`

A narrow `--include` names a file stem (`**/a.spec.ts`) or a literal folder two levels deep (`libs/app/**`). `check-scope` is root only (`defaults`, `owners`, `repos`):

```yaml
defaults:
  check-scope:
    mode: enforce      # enforce (default) | warn | off
    max-projects: 5
    full-suite-recipes: []
    lint: project      # project (default) | changed; changed is the default from the next major release
```

**Changed-only lint.** With `lint: changed`, `overbridge check <repo> --changed --targets lint` lints only the files the branch changed, each under its nearest flat ESLint config (ESLint 9 or later). Rules that need type information are off, unused disable directives are not reported and nothing is built; CI keeps the typed lint. A config that loads a built file of a library needs that library built first. Without Nx, it replaces `commands.lint` only when that command is a whole-project `eslint` or `nx` lint, and every part of it is one; it also runs when `commands.lint` is unset in a repo with a root ESLint config. A changed source file under no flat config fails the run, so set `lint: project` for a repo without one. A Cargo lint, and an Nx `lint` target that is not ESLint, still run beside it. The replaced command's flags, such as `--max-warnings`, are not applied: CI enforces them.

**Inbox.** From the next major release (`OVERBRIDGE_NEXT=1`), `overbridge check` refuses to start while the workspace has a message to acknowledge, and lists each one. `overbridge inbox ls --json` shows their text without marking them read; `overbridge inbox ack <id>...` or `--all` acknowledges the delivered ones. An unread one reaches the agent on its own, or with `overbridge inbox read`. Check results and finished agents need no acknowledgement, and a check already queued or running is not cancelled.

**Warm cache.** The server builds each new default-branch commit of the repos named here, so a check on a branch that changes no library finds every library build in the shared nx cache:

```yaml
# <root>/config.yml (root only)
warm:
  repos:
    app:
      - pnpm install --frozen-lockfile
      - nx run-many -t build -p 'tag:type:lib'
```

The commands run through `sh -c` in the repo's dev shell, in a worktree of their own, at the lowest CPU priority. A commit is built once, pass or fail (`<meta>/warm/<repo>.log`), when any fetch brings it in. The build stops as soon as a check is queued and starts again once the queue is empty. Nx 22 or newer is needed for worktrees to share hits.

**Queueing.**

- Tickets start by priority class, then age. With nothing running the first starts at once; beside a running check, only while CPU is under `max-cpu-percent` and load under `max-load-percent`. `max-parallel` caps each lane (heavy and light).
- Heavy checks (compilers, bundlers, test runners, `cargo` builds and tests, `just` recipes, `build` and `test` scripts) are capped at `heavy-max-parallel` (1) across the machine and get `heavy-threads` and `heavy-memory-mb`. Light checks do not wait behind a blocked heavy one.
- A command whose last 3+ passing runs took under `skip-queue-seconds` starts at once.
- A check inside a held run (a git hook) runs straight away.
- An agent's check waits at most `check-wake.agent-wait-seconds` (30) then detaches; results arrive in its inbox. An agent resting `check-wake.pause-after-minutes` (10) with only queued checks is paused and thawed with them. `check-wake: false` turns this off.

**Time limits**, root `config.yml` only: a `timeout-rules` entry (first `match` wins, uncapped); else `timeout-seconds` (120), or `heavy-timeout-seconds` (360) for heavy commands; a command that has passed gets at least `timeout-headroom` (2) times its usual time, up to `max-timeout-seconds` (480). `--timeout-seconds` only lowers.

**Modes.**

| Command | Does |
| --- | --- |
| `check [repo] --changed [--base ref] [--targets lint,typecheck,test]` | each changed project's targets as separate checks, a table, and the command that reruns only the failures. Without `nx.json` it runs `commands.lint`, `typecheck` and `test`; in Cargo repos, clippy and tests of changed packages and their dependents |
| `check [repo] --graph-build <target> [-p a,b] [--only] [--affected [--base ref]]` | build Nx projects one check at a time, dependencies first |
| `check [repo] --assertions [--base ref]` | fail tests with no assertion, lowered coverage thresholds and new snapshot files; warn on skipped or weakened tests. Also run first by `--changed` |
| `check [repo] --fails-on-base [--base ref] -- <cmd>` | prove a bug-fix test: `<cmd>` runs the one changed spec, which must pass on the branch and fail on the base code. It reads cargo, vitest, jest, pytest and bun test output, and a base run that breaks for another reason is not proof |
| `check [repo] --pre-commit [--base ref] [--force]` | run the repo's replacement for its pre-commit hook over the branch |

- `check-changed` (in `overbridge.yml`): `split` (`true`), `test-args` (`["--changed", "{base}"]`), `cargo` (per-target command with `{packages}`, or `false`) and `reach` (by glob, the packages a file outside every package reaches; an unmatched one runs the whole suite). Where `commands.<target>` runs a `check-scope.full-suite-recipes` recipe under `enforce`, `--changed` never runs it for a `cargo` target: it covers the reached packages with their dependents, or only those the changed files sit in or map to when that would be all of them, and leaves the rest to CI.
- `check-split` (in `overbridge.yml`, `false`): `cargo test`, `clippy` or `nextest run` naming several packages runs as one check per package, one at a time, so other checks get a turn between them. A command with a name filter, a target selector such as `--test`, a filterset or test-harness arguments stays one check. `--changed` gives each directly changed package its own check and their dependents one. Only one cargo check per worktree runs at a time.
- `check-defer` (in `overbridge.yml`): command prefixes such as `cargo clippy` that `check` refuses while the task list has an implementation task not yet started. `--force` runs one anyway.
- `check-assertions` (root only): `mode` (`warn` default, `fail`, `off`) and `helpers`.
- **Pre-commit.** When `pre-commit.run` is set, or the hook only runs lint-staged (12.5.0+) or is a pre-commit framework hook, agent commits skip it and it runs once before each push. Other hooks always run; your own commits are unaffected. `pre-commit.skip: false` turns it off.

**Priority.** Classes come from the root `priority-classes`, highest first (default `high`, `normal`, `low`). A claim takes the first matching `check-queue.priority-rules` entry (`branch`, `item`, `type`, `label`), else `check-queue.priority`, else the default. `type` and `label` need the server's work list. The `@work` list uses the classes too.

```yaml
priority-classes:
  - { name: feature, icon: "󰑣", nice: 4 }
  - { name: tech-debt, icon: "󰃢", nice: 13, background: true }
defaults:
  check-queue:
    priority-rules:
      - { priority: feature, type: "^Story$" }
      - { priority: tech-debt, branch: "^chore/" }
```

**CPU priority.** Every 20 seconds the server renices processes: interface 1, server 2, orchestrator 3, workspace agents by class (4, 8, 12, ... or the class's `nice`), their subprocesses agent + 2. `background: true` uses Darwin background on macOS. A raised class needs a restart (only root can lower nice). `overbridge priority` shows the last pass, `priority apply` runs one, `cpu-priority: false` stops them.

**Queue view** (**Checks**, `F7`): `j`/`k` select, `K`/`J` move a waiting check, `T` top, `B` bottom, `d` then `y` kill. Rows show `est` and `eta`. Checks also has check runs and bash, repl and tool call views, with `/` to filter problem rows (slow, failed, retried, large output, and on check runs one outcome), `t` for the threshold or outcome and `w` for the window (1h, 24h, 7d, all). A check run ends passed, failed, never ran (exit 75), timed out (124), stalled (137), killed, missing tool (127), reused or replayed; the pass rate counts only passed, failed, timed out, stalled and missing tool.

### Keys and defaults

`overbridge.yml` keys. Root-only keys are marked.

| key | default | meaning |
| --- | --- | --- |
| `version` | `1` | only `1` exists |
| `project-management.name` | none | `github` or `jira`; without it item features are off |
| `project-management.project` | none | GitHub `owner/repo` or Projects v2 number; Jira project key |
| `project-management.url` | none | Jira site, needed for ticket links |
| `project-management.tech-debt` | none | parent item id or `label:<name>` for tech-debt items |
| `project-management.branch` | `{number}-{slug}` (GitHub), `feat/{id}-{slug}` (Jira) | placeholders `{id}`, `{number}`, `{slug}`, `{type}`; must use `{id}` or `{number}`. A GitHub number must start the name or follow `/` or `#` and be followed by `-` or the end |
| `project-management.workspace` | `gh-{repo}-{number}`, `{id}` | workspace name; placeholders `{id}`, `{number}`, `{repo}`, `{title}` (Jira defaults to `{title}` from the next major) |
| `project-management.branch-types` | none | `{type}` per Jira issue type or GitHub label; else `default`, else `feat` |
| `project-management.issue-type` | `Task` | Jira type for new items |
| `project-management.worklist-project` | none | GitHub Projects v2 board (`owner/number`) that the Work screen lists. Needs `gh auth refresh -s project` |
| `project-management.worklist-statuses` | all but Done | board statuses to list |
| `project-management.pr-scope` | `repo` | where `item brief` looks for open PRs naming the item. `owner` also searches the owner's other repos, where a GitHub issue must be named as `owner/repo#N` or by its URL |
| `project-management.sync.assign` | `false` | GitHub only: obd assigns the open issue a workspace claims to you, once per claim; writes are in the automation log |
| `project-management.sync.status` | — | GitHub only: `project` (`<owner>/<number>`) and the Status option per stage, `in-progress`, `in-review`, `done`, `todo`. obd writes only when the stage changes, from the claim and its PR state, so a Status set by hand stands until then. A release with no PR sets `todo` and removes the assignee obd added. A workspace removed while its PR is open gets no `done` write from obd: enable the board's "Item closed" workflow for that. Needs the `project` scope (`gh auth refresh -s project`) |
| `project-management.worklist-join` | `true` | join a GitHub issue or PR naming a Jira key into that ticket's row |
| `project-management.worklist-jql` | `(sprint in openSprints() OR statusCategory = "In Progress")` | Jira filter; `""` lists all open tickets |
| `project-management.worklist-scope` | `assigned` | GitHub: `assigned`, `unassigned` or `all`. The GUI Work list hides blocked tickets until **Show blocked** is on; the graph always draws them |
| `providers` | detected | `providers.<id>.enabled` overrides what detection finds; `overbridge providers ls` shows why. A repo file cannot switch off a review, CI or ticket provider |
| `board.columns` | none | map Projects v2 `Status` names to `todo`, `in-progress`, `blocked`, `done`. Needs `read:project` |
| `loop.approve` | `ask` | `auto` treats plan and scope as approved (`SPLIT` and `CLARIFY` still stop) |
| `loop.pr` | `true` | `false` stops after self-review, work committed (`--no-pr`, `--pr`) |
| `loop.plan` | `true` | run the `plan` skill before plan mode |
| `sync.strategy` | `merge` | `merge` or `rebase`; stacks always rebase |
| `apps` | `[]` | see [Apps](#apps) |
| `browser.mode` | `manual` | `off` refuses `browser open` and the window's browser; `auto` also opens the window's browser side when an app becomes ready |
| `browser.profile` | `workspace` | `workspace` or `repo` profile |
| `browser.idle-close-minutes` | `10` | close the window's hidden browser; `0` keeps it |
| `commands.lint`, `typecheck`, `test`, `build`, `format` | none | the skills' change checks |
| `shell` | none | see [Dev shells](#dev-shells) |
| `check-inputs` | none | see [Check queue](#check-queue) |
| `check-verify-only` | none | see [Check queue](#check-queue) |
| `check-split` | `false` | see [Check queue](#check-queue) |
| `check-kinds` | none | see [Check queue](#check-queue) |
| `check-changed` | see above | see [Check queue](#check-queue) |
| `check-queue.max-load-percent` | `300` | start another only under this 1-minute load per core |
| `check-queue.max-cpu-percent` | `75` | start another only under this CPU use; over 100 off |
| `check-queue.max-parallel` | none | per-lane cap |
| `check-queue.timeout-seconds` | `120` | time limit (root only) |
| `check-queue.heavy-timeout-seconds` | `360` | heavy limit (root only) |
| `check-queue.timeout-rules` | none | `{ match, seconds }` list (root only) |
| `check-queue.timeout-headroom` | `2` | multiple of median run time; `0` off (root only) |
| `check-queue.max-timeout-seconds` | `480` | cap for the two above (root only) |
| `check-queue.stall-seconds` | `60` | kill after no CPU for this long |
| `check-queue.wait-seconds` | `900` | give up (75); under an agent cut to fit the Bash limit, never under 30 s |
| `check-queue.reuse-ref-checks` | `true` | reuse ref-naming commands |
| `check-queue.job-budget` | core count | cargo jobs shared by heavy `cargo` and `just` checks; Linux; `0` off (root only) |
| `check-queue.sccache` | `false` | compile queued checks through `sccache`; Linux (root only) |
| `check-queue.skip-queue-seconds` | `10` | quick-check threshold; `0` queues all |
| `check-queue.heavy-skip-queue-seconds` | `10` | same for heavy checks (root only) |
| `check-queue.bin-dirs` | `[node_modules/.bin]` | where bare programs are found |
| `check-queue.threads` | `2` | workers per check (`NX_PARALLEL`, `GOMAXPROCS`, vitest and more); shared Nx cache; `0` off (root only) |
| `check-queue.heavy-max-parallel` | `1` | concurrent heavy checks; `0` leaves only `max-parallel` (root only) |
| `check-queue.heavy-threads` | `1` | workers per heavy check (root only) |
| `check-queue.heavy-memory-mb` | `4096` | `--max-old-space-size` for heavy checks (root only) |
| `check-queue.heavy-memory-floor-mb` | `0` | hold heavy checks under this much free memory; Linux (root only) |
| `check-queue.priority` | default class | class when no rule matches |
| `check-queue.priority-rules` | none | `{ priority, branch?, item?, type?, label? }`, first match |
| `pre-commit.skip` | `true` | replace the pre-commit hook in agent commits |
| `pre-commit.run` | detected | the replacement; `{base}` is the comparison ref |
| `pr-artifacts` | `false` | allow `pr receipts` to publish |
| `icebox.idle-days` | none | card hint on a draft-only workspace idle longer than this; the largest of its repos' values |
| `icebox.prune` | `[]` | paths `icebox --prune` deletes |
| `review.personas` | auto | reviewers to run |
| `review.exclude` | `[]` | skip after selection |
| `review.local-dir` | `.overbridge/personas` | repo personas |
| `review.max-parallel` | agent gate | reviewers started at once (1–20) |
| `review.record` | `true` | record panels in history |
| `review.coderabbit.enabled` | `auto` | `true` fails a missing CLI, `false` drops it |
| `review.coderabbit.flags` | `[]` | extra `coderabbit review` args (no `--api-key`) |
| `review.coderabbit.timeout-seconds` | `300` | local CLI limit |
| `review.coderabbit.pending-seconds` | `300` | how long a PR's CodeRabbit check reads as reviewing |
| `review.ship-pr` | `true` | `ship-pr` runs `mob-review` before pushing |
| `agent.approvals` | comments only | root only; [Approvals](#approvals) |
| `agent.local-review` | unset | root only; [Local review](#local-review) |
| `agent.commit-subject` | unset | commit subject and PR title template: `{summary}`, and optionally `{type}`, `{scope}`, `{id}`; no `$`, backtick, quote or `\` |
| `agent.attribution` | `true` | `false` leaves attribution lines out of commits and PR bodies |
| `agent.close-fully` | unset | never partially close an item; default on when you are ADMIN |
| `ci.gates` | `[]` | root only: check-name regexes that wait on a person |
| `branch.unique` | `collision` | stamp a branch name: `collision`, `always` or `never` |
| `ide` | `$OVERBRIDGE_IDE`, `$IDE_EDITOR`, `$EDITOR` | `vscode`, `zed`, `webstorm`, `none` |
| `ide.link` | per editor | link template with `{path}`, `{line}`, `{relpath}`, `{owner}`, `{repo}`, `{sha}`; needs `{path}` or `{relpath}` |
| `ide.github` | `true` | add a GitHub permalink |
| `reclaim` | on | root only; see [the server](#the-server): `enabled`, `cpu-percent` 80, `memory-percent` 80, `samples` 3, `grace-seconds` 5, and `machine` (`enabled`, `dry-run`, `cpu-limit` 90, `memory-percent` 92, `memory-critical` 97, `swap-rate` 500, `psi-memory` 25, `psi-cpu` 0, `samples` 3, `clear-samples` 4, `cooldown-seconds` 60, `sleep-max-seconds` 600, `pause` true, `pause-die-seconds` 3600, `min-share` 3, `protect`; `machine: false`) |

In the GUI, **Change levels** (in **Levels and matches**) edits which Jira and GitHub issue types count as each level and which labels mean P0 to P3. A listed name wins over the built-in rule; an empty field keeps it. A priority label applies only where the ticket has no priority of its own, on Jira and GitHub alike. It is saved per machine in `level-mapping.json` under the meta folder.

GitHub items are read with `gh`, Jira with [jira-cli](https://github.com/ankitpokhrel/jira-cli), so no token goes in config. A branch names its item when it contains the id.

### File links

Agents write file references as `[file:line](<editor link>) [↗](<GitHub permalink>)`, using the `ide` of the workspace's first repo that sets one, else root `defaults`, else `$OVERBRIDGE_IDE`, else `$IDE_EDITOR` (an editor name, or `code`). Default editor links: `zed://file{path}:{line}`, `vscode://file{path}:{line}`, `webstorm://open?file={path}&line={line}`. `{ name: zed, github: false }` drops the arrow; `ide: none` leaves only the permalink; `{ name: none, github: false }` turns links off.

### Editor and IDE

Simple edits open in a terminal editor: the root `config.yml`'s `editor` (a command, such as `nvim`), else `hx` when installed, else `$VISUAL`, else `$EDITOR`. From the next major release `$VISUAL` and `$EDITOR` come before `hx`. Only `config.yml` can set `editor`.

The workspace's IDE button runs the configured `ide`, else `$OVERBRIDGE_IDE`, else `$IDE_EDITOR` (a command, such as `code -w`), else `$EDITOR`. From the next major release it no longer falls back to `$EDITOR`.

### Root config.yml

`<OVERBRIDGE_ROOT>/config.yml` holds settings outside the repos ([`config.schema.json`](../config.schema.json)). Layers, later wins: built-in defaults, `defaults`, `owners.<owner>`, the repo's `overbridge.yml`, `repos.<name>`. Mappings merge; lists replace; `~` removes a key.

```yaml
version: 1
defaults:
  ide: zed
owners:
  my-org:
    commands: { lint: pnpm lint }
repos:
  app:
    commands: { test: pnpm test --run }
  infra:
    project-management: ~
```

`owners.<owner>` matches the GitHub owner of the repo's URL. `owners` and `repos` apply only inside a workspace. `start` reads `overbridge.yml` from the default branch.

| Root key | Sets |
| --- | --- |
| `defaults`, `owners`, `repos` | layers over repo files |
| `agent`, `agent-rules`, `agent-roles`, `agent-launch`, `agent-gate` | agents |
| `pr-label-rules` | [PR labels](#agent) |
| `max-workspaces` | [capacity](#how-many-workspaces) |
| `working-hours` | `{ days, start, end }`: hours the weekly usage projection counts |
| `mods-dir`, `bundled-mods`, `mods-off` | [mods](#mods) |
| `schedules` | cron expression, repo and task of each scheduled run, and the `time-zone` they are read in |
| `tmux-conf` | accepted, no effect |
| `skill-extensions`, `persona-dirs` | skills and personas |
| `watch` | [watch](#watch) and [automerge](#automerge): `enabled`, `idle-minutes`, `bots`, `nudge`, `nudge-cooldown-minutes`, `nudge-max`, `nudge-thaw`, `draft-hold-hours`, `skip-main-red`, `auto-sync`, `session`, `auto-idle-minutes`, `auto-context-tokens`, `automerge`, `landed-refresh` (refresh a PR chip as soon as it merges), `conditional-poll`, `reconcile-minutes`, `local-review`, `local-review-idle-minutes`, `webhooks` |
| `review-env` | [review environments](#review-environments) |
| `request` | [requests](#requests) |
| `question-timeout` | [questions](#questions) |
| `guard` | [guard additions](#guard-additions) |
| `hooks`, `buttons`, `decorators`, `bindings`, `mcp-servers` | your commands and servers |
| `check-queue`, `check-scope`, `check-assertions`, `check-wake`, `priority-classes`, `cpu-priority` | [checks](#check-queue) |
| `agent.approvals`, `agent.local-review`, `ci.gates` | approvals and CI |
| `github-orgs` | owners your PR list and the reviews list read |
| `sandbox`, `reclaim`, `reap` | [sandbox](#sandbox-observe-mode), [server](#the-server) |
| `native-tools`, `gh-bulk` | [tools](#native-tools-ob-mcp), [bulk reads](#bulk-github-reads-overbridge-gh) |
| `timeouts` | `refresh-seconds` (180) and `git-seconds` (30) for server children |
| `prices`, `runner-rates`, `perf`, `pty`, `automation`, `logs` (ignored) | [history](#history), [PTY](#pty-host), logs |
| `release` | how each repo releases (top level or `repos.<name>`; never a repo file): `start`, `workflow`, `tag-pattern`, `ask-before-production`, `released-when`, `production-environment`, `staging-environment`, `stale-after`; without `start`, no release information ([generated reference](config-sections-reference.md#release)) |
| `stack`, `armada`, `life`, `lsp`, `state`, `gui-views`, `gui-chat`, `screensaver` | [generated reference](config-sections-reference.md) |

Keys that could loosen safety are read only from the root file.

### Hooks

Shell commands at worktree lifecycle points, under `hooks` in `defaults`, `owners` or `repos`. Root only. `hooks.enabled.<name>: false` switches one off without removing its command. The Settings window's Hooks page writes only that switch: commands stay hand-written in `config.yml`, and `app-settings.json` refuses them.

| Hook | Runs |
| --- | --- |
| `post-add` | after a worktree is added (`new`, `add`, `start`, `checkout` of a new repo, `thaw`) |
| `post-checkout` | after `checkout` claims and switches, or `thaw` |
| `post-pr` | after `overbridge pr` records an open PR |
| `pre-remove` | before `rm`, once per repo |
| `sync-conflict` | when a `sync-main` merge stops on conflicts that no recorded resolution settles. Resolve and `git add` what a command can, such as taking the default branch's copy of a generated file and regenerating it. Also runs unattended under `watch.auto-sync` |

```yaml
defaults:
  hooks:
    post-add: cp ~/.config/env/"$OVERBRIDGE_REPO".env .env
repos:
  app:
    hooks:
      post-add: [pnpm install]
```

Each runs with `sh -c` in the worktree, stdout to stderr, stopping at the first failure. Variables: `OVERBRIDGE_HOOK`, `OVERBRIDGE_NAME`, `OVERBRIDGE_REPO`, `OVERBRIDGE_BRANCH`, `OVERBRIDGE_PR`, `OVERBRIDGE_ITEM`, `OVERBRIDGE_ROOT`, `OVERBRIDGE_SELF`. A failing `post-*` hook warns; a failing `pre-remove` stops `rm` unless `--force`.

### Buttons

`buttons` adds buttons above the agent, per workspace repo (`defaults`, `owners`, `repos`). Root only.

```yaml
defaults:
  buttons:
    - id: chromatic
      label: 🎨 Chromatic
      status: my-tool chromatic-status
      url: https://example.com/{repo}/{branch}
    - id: docs
      label: 📚 Docs
      run: pnpm docs:open
      side: left
```

| Field | Meaning |
| --- | --- |
| `id`, `label` | required, `id` unique |
| `url` or `run` | open a URL (`{ws}`, `{repo}`, `{branch}`, `{pr}`, `{item}`) or run a detached command; not both |
| `status` | command run on refresh; prints text, or `{ "text", "color" }` (`red`, `green`, `yellow`, `blue`, `purple`, `cyan`, `grey`). The button is hidden until it prints |
| `side` | `right` (default) or `left`: after or before the lineage chips in the header row |

`button-layout` (same layers, root only) orders and hides buttons by `id`, and Settings > Top buttons edits it. A button it does not name keeps its place after those it does.

```yaml
defaults:
  button-layout:
    - id: docs
    - id: chromatic
      off: true
```

Commands get `OVERBRIDGE_NAME`, `OVERBRIDGE_REPO`, `OVERBRIDGE_BRANCH`, `OVERBRIDGE_PR`, `OVERBRIDGE_ITEM` and `OVERBRIDGE_PR_JSON` (a file with the PR as `gh pr view --json` reports it, plus `unresolved` and `humanUnresolved`). A `status` result is kept up to 5 minutes while the PR is unchanged; `r` reruns. Buttons have no keys.

### Decorators

Root `decorators` add your facts to workspace cards and, with `lists`, the Work and PRs lists. Each is a command reading rows as JSON on stdin and printing what it adds. The server runs the card decorators, with or without the window open; they run with the server's environment. With `OVERBRIDGE_NO_SERVER` they do not run. See [extending overbridge](https://daviddudson.github.io/overbridge/docs/guides/extending/).

| Field | Default | Meaning |
| --- | --- | --- |
| `id` | required | letters, digits, `.` `_` `-` |
| `run` | required | `sh -c`, in the root |
| `timeout-seconds` | 10 (max 120) | |
| `refresh-seconds` | 60 | rerun at most this often while input is unchanged |
| `groups` | | order of group names |
| `lists` | `[workspaces]` | also `tickets`, `prs` |

| List | stdin | Output keyed by |
| --- | --- | --- |
| `workspaces` | `{ "workspaces": [ { name, item, title, agent, lane, repos: [ { repo, branch, pr } ] } ] }` | workspace name: `{ badges, sort, group }` |
| `tickets` | `{ "tickets": [ { key, id, title, status, ready, repo, url, type, labels, epic, epicTitle } ] }` | `key`: `{ badges, fields }` |
| `prs` | `{ viewer, "prs": [ { table (mine\|reviews), repo, number, url, title, author, draft, head, decision, reviews: [ { author, state, submittedAt, commit } ] } ] }` | `url`: `{ badges, fields }` |

- `badges`: `[{ text, color }]`, at most four per card, text cut to 32 columns. `sort`: a number, lowest first (`s` steps to it). `group`: cut to 24 columns (`b` switches to groups). `fields`: up to three `{ column: text }`, shown as columns before the title.
- A failed or invalid run keeps the last output; a list decorator also shows `decorator <id>: <why>` as a note under the list. `OVERBRIDGE_DECORATOR_LIST` names the list.

| Command | Does |
| --- | --- |
| `overbridge decorators` | last run, rows and errors |
| `overbridge decorators refresh [id]` | run on the next poll |
| `overbridge decorators run <id> [--list tickets\|prs]` | run now |

### Key bindings

Root `bindings` put a command or a text to an agent on a key in the window: `tickets` keys act on the Work screen's row, `prs` keys on the PR row, `gui` chords anywhere.

```yaml
bindings:
  tickets:                 # tickets | prs | gui
    T: { label: ticket sync, send: /ticket-sync, to: "@root" }
  prs:
    C: { label: copy link, run: 'printf %s "$OVERBRIDGE_PR_URL" | pbcopy' }
```

| Field | Meaning |
| --- | --- |
| key | one printable non-space character the screen does not use; `config check` on the root file refuses a taken one |
| `label` | required, shown in legends and `?` help |
| `run` | `sh -c` in the root, stopped after 30 s |
| `send` | text for an inbox (`to: "@root"`, else the row's workspace); not starting with `!`. A slash command arrives as text, not run |
| `prompt` | ask for input first: `$OVERBRIDGE_INPUT`, and appended to `send`. Empty does nothing |

| Screen | `run` variables (plus `OVERBRIDGE_ROOT`, `OVERBRIDGE_SELF`) |
| --- | --- |
| gui | `OVERBRIDGE_NAME` (the focused workspace) |
| tickets | `OVERBRIDGE_ITEM`, `OVERBRIDGE_ITEM_URL`, `OVERBRIDGE_REPO`, `OVERBRIDGE_NAME` |
| prs | `OVERBRIDGE_PR`, `OVERBRIDGE_PR_URL`, `OVERBRIDGE_REPO`, `OVERBRIDGE_NAME` |

#### Desktop window chords

The shortcuts sheet (`?`) lists the `tickets` and `prs` keys.

`bindings.gui` adds chords to the desktop window. They work wherever the keyboard is, terminals included.

```yaml
bindings:
  gui:
    alt-g: { label: note, run: 'my-notes open "$OVERBRIDGE_NAME"' }
    alt-u: { label: ticket sync, send: /ticket-sync, to: "@root" }
    alt-j: { label: next waiting, press: alt-w }
```

| Field | Meaning |
| --- | --- |
| key | `ctrl-`, `alt-`, `shift-`, `super-` in that order, with at least one of ctrl, alt or super, then a lower-case key (`alt-g`, `ctrl-alt-f10`) |
| `run`, `send` | as above, for the focused workspace |
| `press` | a second chord for one of the window's own, such as `alt-w` |

`config check` on the root file refuses a chord the window already takes; if `[keys] leader` is another chord, the leader wins. There is no `prompt`. The window reads the chords when it starts, when Work opens and after a chord runs.

One binding runs per list at a time. `?` lists them.

### Project MCP servers

`mcp-servers` (root `defaults`, `owners`, `repos`) pre-approves servers from the first repo's `.mcp.json`; Claude asks about any other. An approved name runs whatever the checked-out branch gives it.

```yaml
repos:
  web-app:
    mcp-servers: [playwright, nx]
```

### Guard additions

A root `guard` block applies to every workspace.

| Key | Meaning |
| --- | --- |
| `read-paths` | absolute or `~/` paths under the root any workspace may read (a Bash command may name them) |
| `read-root-config` | default `true`: agents may Read, Grep and Glob the root `config.yml`; keep secrets out of it |
| `deny` | `{ pattern, reason }` regexes on Bash commands |
| `lone-poll` | `off` (default), `record` or `refuse`: a model `Poll` with no `REPL` call in the same reply. `record` only counts it, and each `Poll` it cannot place (`history --by denials`, source `would-deny`) |
| `require-check`, `require-check-scripts` | [check queue](#check-queue) enforcement |
| `browser-mcp` | default `false`: an agent may drive its browser panel with `chrome-devtools` tools; it cannot open or close it. The window then shares its browser with the agent |

#### Private information

From the next major (`OVERBRIDGE_NEXT=1`), nothing private to you or your organisation may go to a public GitHub repo. A repo that cannot be read counts as public.

Checked: overbridge's own item, PR, reply, review and receipt writes; an agent's `gh` writes, GitHub MCP writes and text typed into a browser; and an agent's push (commit and tag messages, ref names, added lines and paths). An agent's `git push --no-verify` and `core.hooksPath` changes are refused. Text that cannot be read, and files that are not text, are refused too.

Private words are the names and owners of registered private repos, your Jira hosts and issue keys, your user name and home and workspaces paths, and what you list:

```yaml
# <root>/config.yml (root only)
private:
  terms: [Initech]        # whole words, ignoring case
  patterns: ['\bacme-\d+\b']
  allow: [tool]           # words that are fine, or the id of a finding
```

A refusal names the field, the text and a finding id. To let one through, add its id to `private.allow`. An agent cannot edit that file.

```yaml
guard:
  read-paths: [~/workspaces/.seeds]
  deny:
    - pattern: '\bnpm\s+publish\b'
      reason: publishing is for the user
```

If the root `config.yml` can't be read, the guard blocks every tool call.

### Questions

A question an agent asks waits for your answer. `question-timeout` (root `config.yml`: `never` by default, `60s`, `5m`, `10m`) sets Claude Code's `askUserQuestionTimeout` for every session overbridge starts, over your own Claude settings.

A question that timed out, or was asked in plain text, marks the workspace unanswered: the guard refuses commit, push, PR create, ready and merge, and the local-review mark. An answered question or a prompt you type clears it.

### Requests

A workspace agent asks you to run a command the guard blocks; you decide.

| Command | Who | Does |
| --- | --- | --- |
| `overbridge request --why <text> [--reaches <text>] [--undo <text>] -- <cmd>` | agent | ask and wait; `request wait <id>` keeps waiting |
| `overbridge request ls [--all]`, `show <id>` | you | list, inspect |
| `overbridge request approve <id> [--workspace]`, `deny <id>` | you | decide, from a terminal outside Claude |
| `overbridge request grants`, `revoke <workspace>` | you | standing grants |

Agent exit status: the command's, or 75 pending, 76 expired, 77 refused or denied. **Requests** (`Alt-R`): `j`/`k`, `a` approve once, `w` approve for the workspace, `d` deny (each confirms with `y`).

**What runs.** The argv with no shell, in a folder inside the workspace, with a scrubbed environment (`request.env` adds variables) and git hooks, pagers and credential helpers off. Output is capped (`request.output-bytes`, 64 KiB) and redacted. A git request is refused if the repo config sets filters, `textconv`, merge drivers or credential helpers.

**Never requestable** (not even via `request.allow`):

- shells, interpreters, editors, pagers and program-launching wrappers;
- task and build runners (use `overbridge check`);
- `sudo`, `doas`, `su`, `pkexec` (shown so you can run them);
- `nix build`, `profile`, `flake`, `run`, `shell`, `develop`, `eval`, `home-manager`, `nixos-rebuild`, `tmux`, `systemctl`, recursive `rm`, `chmod`, `chown`, `find -exec`/`-delete`, `dd`, `mkfs`, `kill`, `crontab`, `ssh`, `rsync`, `nc`, containers, `gpg`, `op`;
- `git` with `-c`, `-C`, `--git-dir`, force, delete, mirror or prune pushes, and subcommands outside a short list; `gh auth`, `secret`, `alias`, `extension`, `repo delete`;
- paths to secrets, shell start-up files, `config.yml`, `overbridge.yml`, `repos.toml`, the meta folder, `.git/config` and hooks, another workspace, `.claude` or `.agents`;
- programs inside the workspaces, or relative program paths.

**Limits** (`request` block, root only):

| Setting | Default |
| --- | --- |
| `enabled` | `false` in the block refuses every request command |
| `allow` | exact argv lists that run with no click on an untainted turn |
| `timeout-seconds` | 120 |
| `expiry-seconds` | 600 (max 3600) |
| `max-pending`, `max-per-hour` | 3, 20 per workspace |
| `grant-hours` | 12 |
| `prompts` | `false`: `true` sends a workspace agent's permission prompts to this inbox, marked `PERM` (`a` allows the one call, `d` declines) |
| `prompt-timeout-seconds` | 300 (max 3600); unanswered prompts are declined |

A denied argv is refused for an hour. Finished requests are removed after a day. A turn that began with a watch task or another session's message, read GitHub, the web or an MCP tool, or has no hook record, is **tainted**: approve once only, never by grant or `allow`. Steps are logged to `<meta>/requests/audit.jsonl`.

The orchestrator may `rm` a workspace without a prompt (never with `--force`) only with a live cleanup mark, nothing unsaved, and it is not admin, review or being removed.

### Admin workspace and rule-change proposals

| Command | Who | Does |
| --- | --- | --- |
| `guard_propose` tool (`why`, `diff` or `patch`) | workspace or orchestrator | propose a `config.yml` change |
| `guard_draft` tool (`id`, diff) | admin or proposing workspace | attach the diff |
| `overbridge guard ls`, `show <id>` | anyone | list and view (`guard_ls`, `guard_show`) |
| `overbridge guard apply <id>` or `reject <id>` | you, outside Claude | decide |
| Proposals pane in the GUI (Alt-P) | you | see each open proposal's reason and diff; apply or reject it |
| `overbridge admin start [name] [-r repo]...` | you | open `admin-<name>` for home, dotfiles and overbridge's own rules |

A patch may change `config.yml` only (64 KiB max); `apply` shows it, asks, and backs up the old file. A read-only `config.yml` takes no proposal: the reply gives the diff to port to the source that generates it. A diff that does not apply saves nothing, and an open proposal that stops applying is rejected as "no longer applicable", with a note to its workspace. At most 20 proposals are open. An admin workspace asks before every edit, commit, push and PR, cannot approve requests or proposals, and is never reaped, watched or cleaned up.

### Extension keys

`x-<name>` keys pass validation at the top of `overbridge.yml`, and under `defaults`, `owners` or `repos` (not top level) in the root file. overbridge never reads them; `overbridge config get x-acme.squad` does.

### Apps

```yaml
apps:
  - id: web
    label: web                  # defaults to id
    dir: apps/web               # default "."
    prepare: pnpm build:libs    # runs to completion before start
    start: pnpm dev --port {port}
    stop: ~                     # default: signal the process group
    ports: [3000, 3001]         # pool: at most this many workspaces at once
    ready: { http: "http://localhost:{port}" }   # or { tcp: "{port}" }
    open: true                  # open the browser once ready
    when: feature-branch        # always (default) | feature-branch
```

| Command | Does |
| --- | --- |
| `overbridge app` | list apps and status |
| `overbridge app <id> start [--no-wait]` | start and wait until ready |
| `overbridge app <id> stop`, `restart` | |
| `overbridge app <id> status` | `stopped`, `starting`, `running`, `exited` |
| `overbridge app <id> log` | log path |

`--repo <name>` picks between same ids. Apps run detached, outliving the shell. State and logs are in `<ws>/.overbridge/apps/<repo>/`.

### Browser

`overbridge browser open [<url>]`, `close`, `status`: a sandboxed Chromium in app mode with its own profile (window class `overbridge-browser-<workspace>`). `--headless` hides it, `--repo` picks the repo, `OVERBRIDGE_BROWSER_BIN` the binary.

### History

`overbridge history` reports where time went, from `<meta>/history/<workspace>.jsonl` (4 MB cap). Prompts and command text are never stored; check command lines are, with secrets blanked on a best-effort basis (a bare positional secret is kept). `--by asks` questions and answers are kept in `<meta>/asks/` (0600, secrets blanked) unless `OVERBRIDGE_NO_HUMAN_TEXT` is set.

Flags: `--ws`, `--hours`, `--group ws|workflow|job|check`, `--workflow`, `--job` (all three with `--by ci`), `--armada` (with `--by cost`), `--tool bash|repl|poll|all`, `--slower-than`, `--larger-than`, `--failed`, `--retried`, `--idle`, `--json`, `--by`:

| `--by` | Shows |
| --- | --- |
| `ci` | runs, billed minutes, vCPU-minutes and estimated USD (GitHub list price, `runner-rates`) of the CI runs of this machine's workspaces, by `--group`; not-priced jobs are counted |
| `cost` | per workspace and in total: CI estimate plus token cost, and CI job runtime plus agent time (waiting on you left out); a part nobody recorded reads "not recorded" and marks the total partial; `--armada <name>` keeps one armada's workspaces. A recorded part with no price reads "not priced". Totals cover only the records still kept (a history file past 4 MiB and the CI ledger past 32 MiB drop their oldest), and a total that lost records inside the window that way is marked partial (a cut made by an earlier version is not known). `--armada` counts the items the armada record holds now, so a refilled loop leaves out landed ones without marking the total |
| `total`, `repo`, `commands`, `calls`, `prs`, `skills` | time by total, repo check runs, command, call, PR and skill |
| `queue`, `blocked`, `cache`, `capacity` | queue pressure, waits, Nx cache, workspace capacity |
| `flaky` | commands that failed and passed on the same tree, and the time spent rerunning after a failure |
| `patterns`, `output`, `retries`, `repl`, `chains`, `failures`, `scripts` | how agents used tools |
| `usage`, `machine`, `jobs`, `hooks`, `gh`, `lsp`, `context` | resource, server and context cost |
| `denials`, `errors`, `reviews`, `asks`, `gates` | refused calls, internal errors, reviews, questions asked, gates |
| `recommended` | how often an answered question took the option marked "(Recommended)", by skill and header |

- **Blocked** is a permission prompt or question; **idle** is a finished turn awaiting you; over 30 minutes is **away**.
- **CI cost** is estimated at GitHub's list price: each job rounds up to a whole minute, standard runners have built-in rates, and root `runner-rates` (`{<label>: {usd-per-minute, vcpus, public-vcpus}}`) replaces or adds them. An unknown or larger-runner label is not priced; self-hosted is 0. Public repos pay nothing for standard runners, but their figure is still the list price.
- **Cost** needs root `prices`: `{<model or prefix>: {input, output, cache-write-5m, cache-write-1h, cache-read}}` in USD per million tokens (`input` and `output` required). Unpriced turns show `n/a`.
- `--idle` lists claims with no turn in `perf.idle-days` (7) days.
- `perf.usage-interval-seconds` (60) sets the resource sample interval, `perf.live-export` the export.
- `overbridge history --by type` groups check time, queue wait, failures, tokens and cost by work type: the linked item's title prefix (`feat(x):`), else a label `perf.work-types` maps (`{ debt: [tech-debt] }`, none built in), else the PR title's prefix, else `unknown`.

**Perf** (`F9` or `Alt-M`): the dashboard's CI and token totals card opens Cost totals, one row per workspace in the window. `v` switches views (dashboard, sessions, usage, machine, commands, denials, errors, procs, queue and call views); `j`/`k`, `g`/`G` move; `w` window, `b` grouping, `r` reload. `overbridge usage [--json]` prints process usage by workspace; in **procs**, red rows are a stray session or a gone workspace, `t` toggles trees.

#### Stats export

`ob stats export [--ws name] [--hours n] [--out path|-] [--offline] [--full-commands]` writes JSON lines (default `<meta>/export/overbridge-stats.jsonl`). The server keeps it current unless `perf: {live-export: false}`. Format: [stats export](stats-export.md).

#### PTY host

`obd` hosts terminal sessions that survive the GUI closing. `pty: {scrollback-kib: 1024}` (max 8192) sets replay length.

### Artifacts

| Command | Does |
| --- | --- |
| `overbridge artifacts ls [--ws name\|--all] [--kind k] [--json]` | evidence, plans, designs, handoffs, reviews, checks, test plans, PR bodies, scratch |
| `overbridge artifacts view <id> [--raw]` | render one (`<ws>:<id>` for another's). `ls` and `view` are refused from the next major release |
| `overbridge artifacts add --kind pr-body\|test-plan\|plan\|scratch [--title t] [file\|-]` | register content |

### Workspace steps

Each workspace's steps follow its item's kind: spike, performance, bug or feature, from labels and the title's type. A performance item owes before and after benchmarks. Add words with [`state.kinds`](config-sections-reference.md#state).

### Step outcomes

Check results, receipts, review findings, proposals and PR states are kept in `<meta>/outcomes/<workspace>.json` after removal (200 records, 200 MiB; files 5 MiB each, 20 MiB per workspace).

### Repos screen

GUI F5: main CI of claimed repos. `overbridge ci main [repo] [--logs]` (tool `main_ci`) reports it for every registered GitHub repo.

A red repo has a **Fix main** button. It starts one agent for that repo in a `fix-main-<repo>` workspace, prompted with the failed run and the merge that broke the branch, to open a pull request; merging follows the repo's setting. While the workspace exists the row reads "Agent fixing main", with **Stop** (ends the agent, keeps the workspace and its uncommitted work) and **Open the workspace**.

### Finished screen

GUI F8, or the button at the sidebar foot: removed workspaces under Today, This week and Earlier, each with its ticket, priority, repo, how it ended and its age. `/` searches ticket, title, repo, state, PR titles and follow-ups. The picked one shows who merged or closed its PR, its size, what it cost (agent time, waiting on you, tool calls, context used, checks), its CI cost (a list-price estimate), token cost, total cost and total time, then its steps, outputs and links. A fact that was never captured reads "not recorded". In a repo with a `release` config, the list and the summary also say where the merged change is on the way to release, with the steps still to run and a button to the repo's page.

### Audit screen

The GUI's Audit screen (F10) lists the automation log of every workspace, removed ones included, newest first: what ran,
what set it off, how it ended and why. Scans that found nothing are one entry with a count. Filter by workspace, action,
outcome and time. A workspace or PR that still exists is a link. "Load older" reads the next page.

### Armada screen

GUI F11, or a click on an armada in the workspace list: each armada's remaining work, progress and dependency order. Pause or resume it, retry a stalled item, right-click an armada to pause, disband or remove it, and open an item's workspace or PR. The dependency diagram and the item list are panels: drag the divider to resize them (a double-click evens them), press a title to fold one, or maximise one; the layout is kept. `s` or Summary totals the armada's steps, PRs, checks, tokens and time, and the CI cost (a list-price estimate), token cost, total cost and total time, with a row per ticket; a closed armada stays listed and shows it.

### Welcome

A new install (no repo registered yet) opens the welcome in the GUI, which explains the main features, offers a risk profile (Careful, Standard or Hands-off), then a review and approval page and an Automation page: how new PRs open, merging ready PRs in your own repos and GitHub auto-merge, with what merges without you. **Next** on the profile saves it as the default settings for every repo, and **Finish** saves what you picked on the Automation page, both leaving out values `config.yml` sets. **Skip** changes no setting. Open it again from the command palette (`Tab: @welcome`), or from the More menu of an open workspace.

### Changelog screen

Click the version in the GUI's status bar. "What's new" lists the [user-facing entries](https://daviddudson.github.io/overbridge/changelog/) built into the window; "Release notes" lists the technical notes of the last releases, which the server reads from GitHub and keeps for offline use. A dot marks what you have not seen.

### Workspace list

Card icons: 󰎔 empty, 󰒲 idle, 󰓦 busy, 󰄬 done, 󰔟 done with background shells, 󰋗 needs you, 󰅙 ended, `·` unknown.

**Progress bar** stages: plan, implement, local check, check fixes, mob review, review fixes (local); PR, CI, CI fixes (remote); AI review, AI fixes, human review, human fixes (people); sync main, mergeable, merged (land).

| Cell | Meaning |
| --- | --- |
| green `■` | done |
| green `▪` | gate found nothing |
| yellow | running or being fixed |
| red | failed |
| grey `□` / `▪` | not reached / skipped |

The bar turns cyan when mergeable, purple when merged. The least advanced claimed PR decides. Stack lines mark each layer ◑ remote, ◕ people, ● land. Agents record pre-PR stages with `overbridge phase <plan|implement|mob-review> [--stack n/m]`.

**State groups** head the cards:

| Block | Groups, in order |
| --- | --- |
| Needs you | comment proposals, needs input, plan to approve, requests, stuck, review ready, CI failing, conflict, changes requested |
| Active | working, waiting on checks, waiting on CI, waiting on others |
| Quiet | idle, done |

`overbridge go <n>|<name>|next|prev` moves the open window (`go root` is the orchestrator). `overbridge ahead [--json]` lists branches holding commits main lacks. `overbridge whip plan [--json] [--draft-hold-hours N]` prints what `/whip` would send.

**Orchestrator.** It runs Claude in the root. It reads, runs read-only `git` and `gh`, and starts or removes workspaces; edits, commits, pushes and PR changes are blocked (plan files excepted). Tasks you give it go to a new workspace; a PR pickup goes to the workspace that holds the branch.

**Usage and context.** Claude's statusline feeds the 5-hour and weekly limits at the foot (`–` when unknown or 6 h old), a busy card's context gauge (`↻` after compaction) and the last-turn receipt.

### Window keys

`?` lists every key, the current screen's first, and `Ctrl-K` (also `Cmd-K` on macOS) opens global search. [GUI keys](https://daviddudson.github.io/overbridge/docs/reference/gui-keys/) has the full table. `Ctrl-Space` is the leader for the header buttons and the More menu; `[keys] leader` in `repos.toml` changes it (`off` binds none).

### Pull requests

**Reviews** (`F3`) lists in its sidebar the PRs waiting for your review, and **PRs** (`F12`) lists your open PRs full width, each with its CI, as cards in folding sections. A card's menu holds its PR actions and its workspace's. PR actions for a workspace are also in its More menu.

In a window with room for both, the diff of a PR that has a review workspace sits beside a **Claude** panel: that workspace's own session. Click it to type. It attaches to a session that already runs, else it offers **Start agent**. The session starts like any review agent's, so it loads nothing from the pull request's checkout.

On a PR's diff there, click a line, or drag or shift-click a range, to write a comment. It is saved in your pending review on GitHub, shows inline as **pending**, and can be edited or discarded. Only you see it until you submit: with **Finish** on a held review, or with the **Submit** buttons under the diff.

`overbridge prs act <action> <owner/repo#n>` does the same. On a stack, ready and auto-off act on every layer, bottom first; merge and auto-merge on the bottom only. `github-orgs: [owner]` in the root config limits both lists.

`overbridge prs triage [--json] [--cached]` gives each open PR one decision, recorded in `<meta>/pr-triage.json` with duplicate workspaces:

| decision | meaning |
| --- | --- |
| `silenced` | you silenced it |
| `claimed` | a workspace holds it |
| `watched` | the watch reopens on a trigger |
| `waiting` | CI, a reviewer or the merge queue is next |
| `pickup` | needs you, nothing holds it |
| `unregistered` | like `pickup`, repo not added |

**Silencing.** `x` on Reviews or Work (`overbridge silence toggle <url>`; `silence` lists) dims an item and drops it from counts. A team-only review request starts silenced; a comment mentioning you lifts it (not on Jira).

### Review environments

With `review-env.enabled`, each PR whose review is asked of you gets a `review-<repo>-<n>` workspace. Its agent runs on the server, prepares feedback and holds it for you. A PR another workspace holds gets none. Each watch tick opens at most one. `review-env.max-active` caps the open ones; `include-teams` adds team requests.

### Screensaver

After 5 idle minutes the window shows each workspace as a craft flying to the planet for its stage, and any input brings the window back. The [`screensaver`](config-sections-reference.md#screensaver) section of the root `config.yml` turns it off (`enabled`), sets the wait (`idle`), hides the names on craft (`labels`) and pins a repo's alien race (`races`). **Start screensaver** in the command palette shows it at once.

### Window settings

```toml
# repos.toml
[gui]
theme = "daylight"        # darcula (default), daylight, contrast or a theme file
[keys]
leader = "ctrl-space"     # "off" binds none; keep it off alt-space
```

The window has a minimum of 800×500. Layout is saved in `<meta>/gui-layout.json`. Widths, pane cap and cursor: [`gui-views`](config-sections-reference.md#gui-views). The [GUI guide](https://daviddudson.github.io/overbridge/docs/guides/gui/) covers the screens.

#### Agent state

Hooks record one state per workspace in `<meta>/agent/<ws>.json`:

| state | meaning |
| --- | --- |
| `empty` | just started or cleared |
| `idle` | resumed or compacted |
| `busy` | working |
| `waiting` | permission request or dialog |
| `done` | turn finished (reads `bg` while shells run, `busy` while subagents do) |
| `end` | session ended |

A `busy` state silent for 10 minutes, or any over a day old, shows as unknown. An agent that stops right after automatic compaction is told to continue. Plan-mode plans go to `.overbridge-plans/`.

### Header buttons

The header above the agent has one row per PR, then launchers. **Ready**/**Draft** flips the PR or stack; **Merge** (press twice within 5 s) appears when green and not a draft, and refuses stacked PRs (use `gh stack merge`). `overbridge top refresh` rebuilds the cache (every minute).

**Diff.** `Alt-D` shows it. **Turns** (`Alt-N`) lists one row per turn (prompt, time, tools, checks, diff size). [GUI keys](https://daviddudson.github.io/overbridge/docs/reference/gui-keys/) lists the keys of both.

**`overbridge diff`** prints the changes since the default branch, focused: `--full`, `--side-by-side`, `--turn`, `--relaxed`, `--keep <kinds>`, `--hide-imports`, `--stats`. Context: `diff.context` (1) and `diff.relaxed-context` (3) in the root config; `diff.generated` adds globs. `diff.matters` (root only) says which change blocks always matter: `paths` adds globs, and `off` switches off the built-in rules (`new-item`, `signature`, `tests-weakened`, `contract`, `paths`; agent instruction files always matter). An agent judges the other blocks before a ship (`diff blocks`, then `diff judge --verdicts <json>`); a verdict holds until its block changes. The focused view hides formatting, imports, comments, moved code, lockfiles, generated files, docs (never agent instruction files), pure renames, repeated renames and identical edits, and new test files. `overbridge diff focus <file>` points the window's diff at a file, `diff panel toggle --edit <id> --path <file>` (or `--turn-at <ms>`) opens one edit or turn, `diff panel close` closes it.

### Native tools (`ob mcp`)

Agents call overbridge as `mcp__overbridge__<tool>`, not through Bash. `overbridge native-tools ls` lists them, `native-tools json` and `md` print the table, `native-tools coverage [--hours n]` shows what Bash calls they could replace. `check` and `shell` stay Bash. The guard refuses a Bash call that has a tool:

```yaml
# <root>/config.yml (root only)
native-tools:
  mode: ban        # off | nudge | ban (default)
  allow: [item view]
```

**Language servers** are off by default. With `lsp.enabled: true`, a workspace opts in with `overbridge lsp enable` (`disable`; `--ws`). `lsp status`, `definition|references|hover <file> <line> <col>`, `symbols <file> [--query]`, `diagnostics <file> [--wait ms]`, `rename-preview <file> <line> <col> <name>` (1-based; never applied). Settings: [`lsp`](config-sections-reference.md#lsp).

### Binaries

| Binary | Role |
| --- | --- |
| `ob` | the CLI and `ob mcp` tool server |
| `obd` | the daemon; without it there is no server |
| `ob-hook` | guard, agent gate and recording hooks; without it workspaces get no hooks |

### Engine logs and internal errors (`overbridge logs`)

`overbridge logs ls`, `logs tail [component] [--lines n] [--level l]`, `logs path [component]` read `<meta>/logs/` (1 MiB files, 8 per component). Errors also show in the Perf **errors** view and `history --by errors`.

### Automation log (`overbridge automation`)

What overbridge (or an agent's schedule) did on its own.

```sh
overbridge automation [--since 1d] [--until 1h] [--ws w] [--action a] [--outcome failed] [--limit 50] [--cursor c] [--json]
```

Retention: [`automation`](config-sections-reference.md#automation).

### Bulk GitHub reads (`overbridge gh`)

Many issues or PRs in one cached GraphQL call. `gh issues <n>...` (mixed; `--body`, `--comments` for the newest 30 conversation comments), `gh diff <n>` (one PR's diff, cached by its head commit), `pr-state [<n>...]`, `linked <n>...`, `prs --head|--search|--base`, `search <query>`, `list [--label --assignee --state]`. Flags: `--repo`, `--json`, `--fields`, `--body`, `--fresh` (read live). Each line says `(live)` or `(cached <age>)`, except `gh diff`, which prints the bare diff; with no server it reads once, uncached.

`overbridge gh api <endpoint>` takes `gh api`'s flags and prints what it prints. REST `GET`s and GraphQL queries are served from the same cache (`--fresh` reads live, stderr says when an answer was cached). Writes, `--input` and `@file` values, downloads and calls with `GH_HOST` or `GH_TOKEN` set run `gh` directly, and a write drops the cached reads. The `gh_api` tool only reads.

`overbridge gh pr create|edit|ready|merge [--in <repo>]` takes `gh pr`'s arguments and runs it in the repo's worktree (`--in` picks one when the workspace holds several). Each call is metered and drops the cached reads for the PR, and a created PR is recorded against the workspace. The guard rules for `gh pr` apply. The tools are `gh_pr_create`, `gh_pr_edit`, `gh_pr_ready` and `gh_pr_merge`.

From the next major (`OVERBRIDGE_NEXT=1`) the guard refuses `gh issue view|list|create|edit|comment|close|reopen|status`, `gh pr view|diff <n>` and raw run or job log reads.

A loop or chain of per-item `gh` reads runs with advice naming the bulk command, and so does, once, a second similar read within `window-seconds`.

```yaml
gh-bulk:                         # root only; false turns cache and nudge off
  enabled: true
  meta-ttl-seconds: 600          # open item title, labels, state
  meta-stale-seconds: 3600       # served stale while one refetch runs
  state-ttl-seconds: 20          # PR state while checks run
  state-settled-ttl-seconds: 120
  search-ttl-seconds: 120
  missing-ttl-seconds: 60
  immutable-ttl-seconds: 0       # merged and closed: kept until evicted
  low-remaining: 300             # below this, only misses are read
  max-entries: 5000
  nudge: true
  window-seconds: 120
```

A write (`gh pr` edit or comment, `git push`, `overbridge pr`) drops the affected entries.

### PR context bundle (`overbridge pr context`)

`overbridge pr context [repo] [--pr n] [--full] [--fresh] [--json]`: unresolved threads with hunks, reviews, failing checks with log tails, and conflict facts. Served for 2 minutes, then while the PR is unchanged; `--fresh` reads again. A failed read serves the held bundle marked `stale`.

#### `overbridge pr status`

`overbridge pr status [repo] [--pr n] [--fresh]` (tool `pr_status`) prints one JSON line: `base` (behind, ahead, conflicts, pushed), `checks`, `threads`, `reviews`, `watch` and `next` (`action`, `command`, `why`): merge main, push, rerun an infra failure (2 reruns), read logs, `/pickup`, wait, refresh, verify or ready. Failures print `{ok:false, step, error, done, next}` with exit 0.

### Read advice

Advisory context from the hook, never blocking: partial reads with `cat`, `head`, `tail` or `sed -n`; a missing file's likely path; 30+ Bash calls in one REPL script. Each has an [off switch](#environment).

### The server

`overbridge serve` runs `obd`, one per root. Clients start it on demand; it exits after 10 idle minutes and listens on `<meta>/server.sock` (0600). Without it, callers do the work themselves.

| Command | Does |
| --- | --- |
| `overbridge server status [--json]` | uptime, rate limit, cache hits, errors |
| `overbridge server stop [--force]`, `restart` | |

- A newer client restarts it; an upgrade that deletes its files makes it exit.
- A GitHub rate limit pauses every `gh` read until the reset; the window shows cached data. A hung server is replaced after 30 s.
- **Reap** (every minute): kills processes of removed workspaces; a folder they recreated is moved to `<meta>/reaped` for seven days. `overbridge reap --dry-run`; `reap: false` off. `reap.log` records kills.
- **Reclaim** (every 20 s): a workspace over `reclaim.cpu-percent` or `memory-percent` for `samples` passes has its heavy build or test trees killed, and its agent is told to use CI or ask. `overbridge reclaim`, `reclaim apply --dry-run`, `reclaim: false`.
- **Machine pressure** (`reclaim.machine`): when the whole machine is hot (CPU, memory, swap or Linux PSI), one step per `cooldown-seconds`: renice, pause (icebox a workspace with nothing unsaved, idle ones first; `pause: false` skips it), SIGSTOP, then kill, lowest priority class and biggest tree first. A workspace still idle-paused after `pause-die-seconds` (0 never) is removed. Agents, overbridge, the server, the top class and `protect` entries are never touched. Sleepers resume one at a time when calm; `overbridge reclaim resume` does it by hand; `dry-run` logs to `<meta>/pressure.log`.

## Review findings

Every finding (with its recommendation text) is kept in `<meta>/findings/<ws>.jsonl`. Sources: `panel`, `coderabbit-cli`, `coderabbit`, `copilot`, `other-bot`, `human`. A finding keeps the commit it was found in (`sha`), and an actioned one the commit that fixed it (`fixSha`), where known. MCP tools only: `findings_add`, `findings_ingest`, `findings_triage` (category, and `fix`, `reply`, `decline` or `ask`), `findings_dispose` (`actioned`, or `not-actioned` with a reason and note), `findings_taxonomy`, `findings_link`, `findings_ls`, `findings_stats` (also in `review stats` and Perf's `findings` view).

## Extending

| Way | How |
| --- | --- |
| Commands | `overbridge <name>` runs `overbridge-<name>` from PATH, with `OVERBRIDGE_ROOT`, `OVERBRIDGE_SELF` and, in a workspace, `OVERBRIDGE_NAME`. Workspace agents may run any of them |
| Settings | [extension keys](#extension-keys) |
| Skills, mods | [skill extensions](#skill-extensions), [mods](#mods) |
| Repos you can't commit to | the [root `config.yml`](#root-configyml) |

## Licence

overbridge is licensed under the [GNU General Public License v3.0 or later](../LICENSE) (`GPL-3.0-or-later`).

Code contributed before the relicense was released under the MIT licence, kept in [LICENSE-MIT](../LICENSE-MIT); the combined work is distributed under the GPL.
