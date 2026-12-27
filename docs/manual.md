# overbridge manual

Multi-repo tmux workspaces for parallel Claude Code sessions.

- **Bare clones, not re-clones.** Each registered repo has one bare clone,
  `~/workspaces/.bare/<repo>.git`; every workspace gets a `git worktree` of it.
- **One workspace per work item.** Named for the item (`ENG-123` for Jira, `gh-app-12` for GitHub issue 12 of
  `app`), created by `overbridge start`, wiped when its PR is open and nothing is left locally.
  Related work stays together: `overbridge start` inside a `task/` workspace (ticket writer, spike)
  continues it into the item it filed or explored, and `--here` re-binds any clean workspace.
  All layers of a stack share one workspace, and the skills (`loop-item`, `update-library`,
  `ship-pr`) follow the table in the `workspace` skill's `items.md` instead of opening a workspace per related item.
- **Several repos per workspace.** `~/workspaces/ENG-123/{app,infra}` etc.
- **Claims.** Each workspace tracks its branch/PR per repo; a claimed branch or PR
  cannot be checked out by another. A `<type>/<n>-<slug>` branch
  also claims issue `<n>`, so `feat/383-a` and `fix/383-b` cannot be worked in two workspaces.
- **Stacked PRs.** With [gh-stack](https://github.github.com/gh-stack/), a claim covers
  the stack (read live from the catalog gh-stack keeps in the bare repo).
  `overbridge checkout <repo> #<pr>` on a stacked PR runs `gh stack checkout`; `gh stack up/down/add`
  move within the claim, and `overbridge pr` moves the claim to the current layer.
- **Bound Claude.** Every workspace gets a generated `.claude/settings.json` with an
  `overbridge guard` PreToolUse hook: no file access in other workspaces, no writes outside
  its own, no raw `git switch`/`checkout <branch>`/`gh pr checkout`/`git worktree`,
  only `gh stack init/add/up/down/top/bottom/push/submit/rebase/sync/view` (an allow list),
  and no workspace admin commands. Each workspace also gets a private scratch folder, `<root>/.overbridge/tmp/<ws>`,
  set as its agent's `TMPDIR` (guard-allowed for that workspace only; deleted with it).
- **Trusted folders.** overbridge marks each workspace folder it creates as trusted in Claude's `~/.claude.json`
  (`$CLAUDE_CONFIG_DIR/.claude.json` when set), so sessions there skip the "trust this folder" prompt.
  `overbridge rm` removes the entry. Hand-made folders under the overbridge root still prompt.
- **tmux tabs.** `overbridge up` opens a session whose first tab is the orchestration tab. It runs
  Claude in the overbridge root without the workspace guard, for work that spans workspaces, such as
  filing issues or starting workspaces. Then one tab per workspace: sidebar on the left,
  top panel across the top, then the agent with the turns panel above it. The diff opens to the agent's right; a terminal
  opens from its top panel button. Each agent resumes with `--continue` when Claude has a
  transcript for its folder.
  `overbridge layout` prints the generated tmux command script.
- **Hotkey help.** The sidebar's bottom border reads `? keys`. Press `?` or click it for a panel above the border
  listing every key, grouped (Navigate, Workspace, List, Other, then each pane's keys, the current tab's pane first).
  Built from the one key table (`crates/ob-life/src/keys.rs`), the sidebar's keys and the panes' own key
  constants, so it follows a rebind. The panel takes at most a third of the pane, scrolls with `j`/`k`, wraps to one key per
  line in a narrow pane, and closes with `?` or Esc; the workspace list shrinks, keeping the selected card in view.
- **tmux.** All multiplexer control goes through one adapter (`crates/ob-mux`). `overbridge up` starts the server with a generated config
  (`.overbridge/tmux.conf`): no prefix key, no status bar, mouse on, extended keys on so Shift+Enter and Ctrl+Enter
  reach Claude, and pane titles left alone. Its bindings are Alt+1…9, Alt+`,`, Alt+`.` and Alt+w, which run
  `overbridge go` and `overbridge next`, plus the leader chord (Ctrl+Space by default, `[keys] leader`, `off` to disable; see Keys).
  So `~/.tmux.conf` is not read. `tmux-conf` in the root `config.yml` names your own file,
  which the generated config sources last, so it can add bindings or change overbridge's settings, except `base-index`:
  the layout addresses tabs by number from 0, so overbridge resets it to 0 after your file. The file is read when
  `overbridge up` starts the tmux server; a server already running on the default socket ignores `-f`, and with it the
  include. Run `tmux source-file <file>` to apply an edit at once. A missing file is no error. Root-only, since a tmux
  line can run commands (`run-shell`):

  ```tmux
  # ~/.config/overbridge/tmux.conf
  bind -n C-M-Left select-pane -L     # Ctrl+Alt+arrows move between the sidebar, the list or Claude, and a terminal
  bind -n C-M-Right select-pane -R
  bind -n C-M-Up select-pane -U
  bind -n C-M-Down select-pane -D
  ```

## Starting workspaces

The [first workspace](https://daviddudson.github.io/overbridge/docs/start/first-workspace/) page walks through a first run.

```nu
overbridge start app 12                 # workspace gh-app-12 on the issue's branch, in a new tab running /loop-item (plan approval, then the work)
overbridge start app ENG-123            # a Jira item: workspace ENG-123
overbridge start app --task file-x --prompt 'file a ticket for X'   # no item yet: workspace file-x on branch task/file-x
overbridge start app --many 12 13 14   # one workspace per item in parallel (--jobs n), capped by machine pressure, launches `--stagger-seconds` (10) apart and holds a launch while more than 6 checks wait in the check queue (at most `--wait-seconds`, 120); one outcome table. The defaults are the root `config.yml`'s `life: {start-many: {...}}` section (reference: `docs/config-sections-reference.md`): `max-jobs` (4), `wait` (2m), `stagger` (10s), `max-queue-waiting` (6), `child-timeout` (10m, one `start` child), `poll` (1s) and `remove-timeout` (15m)
overbridge start app --stack 12 13 14   # items in dependency order, bottom first: workspace gh-app-12-stack (or --name <slug>)
                                        # holding a gh stack with one layer per item, claim and HEAD on layer 1
overbridge start app 12                 # inside file-x once it filed #12: re-binds file-x to the item, no new workspace
overbridge start app 12 --here          # re-bind the current workspace from any claim, if nothing is uncommitted or unpushed
```

`overbridge up --fresh` rebuilds the session, killing running panes. Plain `overbridge up` only
attaches. `overbridge start` adds a background tab to the running session, so you stay on yours; an
item that already has a workspace is focused, not restarted. To make workspaces by hand: `overbridge new <name> -r app -r infra`.

## Finishing and removal

**Cleanup.** The top panel shows a **Cleanup** button when the workspace has at least one open PR, every other claimed branch has a merged PR, and nothing
is uncommitted or unpushed. Press twice within
five seconds. If a repo has uncommitted or unpushed work by then, Cleanup refuses and nothing changes.
Otherwise the tab closes at once, the workspace leaves every sidebar, and you land on the next tab needing
attention, else the adjacent tab. A background process re-checks the PRs, stops the workspace's apps, and
runs `overbridge rm`. On any failure the workspace returns, tab reopened, with the error on its sidebar card. A merged claim does not block it; a closed (unmerged) PR or a branch with no PR does.

A `task/` workspace never needs a PR: the button shows while every claimed branch is a `task/`
branch with no PR and no commits past the default branch, and nothing is uncommitted, even mid-session.
That covers a workspace that only filed a ticket, or an empty spike. The merged-PR check never removes
one by itself; `overbridge cleanup` reports it once its session is at rest.

A workspace marked with `overbridge cleanup mark` needs no PR either: it shows the button and can be removed while the
mark is live (no commit, push or PR since) and nothing is unsaved.

**Ending a session.** When you exit a workspace's Claude on purpose (`/exit` or Ctrl-D), overbridge removes the
workspace as Cleanup does (tab closes, leaves every sidebar, background removal),
with no open PR needed. If a repo has uncommitted or unpushed work, the workspace stays in the list,
marked `ended · unsaved work`, and goes once that work is pushed or discarded. `/clear` and `/resume` don't count as
ending a session. Nor does a tmux quit or machine restart, so those workspaces resume
on the next `overbridge up`. If you're on another tab when it goes, you stay there.

**Removal once the PR merges.** When a single-claim workspace's PR has merged (a stack's layers count as one claim),
overbridge removes it through the same background flow, no key press needed. The server runs the
check (`overbridge top sweep`) every `life.sweep-interval` (1m; the root `config.yml`, reference: `docs/config-sections-reference.md`), and an open sidebar runs it only when the server does not, so no sidebar or workspace tab
need be open. Each pass logs one line to `overbridge logs tail server`: workspaces considered, kept, unsaved, removing and failed reads. A workspace with more than one claim is left to you. The workspace stays if a repo has uncommitted changes,
a stash made on its branch, or a HEAD that is not the merged PR's head commit, and its sidebar card reads "merged ·
unsaved work". HEAD is compared with the PR's head, not the default branch, since a squash merge leaves
the branch's commits off the latter. The agent does not delay removal: it, its
watchers and any turn in progress stop as the tab closes. A claim with no PR, or a PR closed without merging, keeps the workspace.
Orchestration tabs are never removed this way.

**How a workspace finishes.** When a workspace's Claude needs you (a choice, a plan to approve, whether
a PR can ship), it asks with the `AskUserQuestion` tool, which marks the card waiting, with 󰋗. A turn ending on a
plain-text question, or an offer awaiting a go-ahead ("ready to ship once you approve", "let me know if you want me to"), is sent back once to ask through the tool. A stopped agent is finished, with 󰄬,
only when nothing is left: no uncommitted, stashed, or unpushed work, and its PRs are open or merged
or it has no commits to raise one for. Otherwise the card shows 󰹇 `stopped · work left` and needs you.

## Watch

**Watching.** A finished workspace's open PRs are all watched: each claimed branch's PR, and every layer of a stack
(the claim covers the whole stack). `ship-pr` ends its run once the PRs are open and the bot reviews are requested, and
leaves CI to the watch. Nothing waits on CI. Only PRs on the @prs list are taken, and it holds only your own, so
others' PRs are never watched; a PR your work waits on is a blocker instead (**Block**, below). The card moves under a 󰛐 Watching
header at the end of the sidebar list. Once its agent has been at rest for `watch.idle-minutes`, 10 by default, the
workspace is removed, worktree and claim included, unless its tab is in view or a PR trigger is waiting. The PR stays watched. Every minute the server's watch tick
refreshes the @prs list and fires a trigger for each watched PR where:

- a bot account matching `watch.bots` reviewed or commented after the agent's last turn began. The CodeRabbit, Copilot,
  and Claude apps match by default. A person's account never counts, whatever its login.
- GitHub reports a merge conflict.
- CI failed on a head commit the watch has not fired for. When a tick sees CI on that head running or passing again (a
  rerun), the head is forgotten once, so a rerun that fails again fires a second time. A rerun starting and failing
  between two ticks is not seen.

Only agents that stop after the watch first runs are watched, so enabling it leaves existing workspaces alone. A
trigger sends the agent a task: `/pickup` for review feedback, `/merge-main` for a conflict, or a request to
fix the failing checks. Every task ends "Then push and stop.". A task for a stack layer other than the checked-out one
names it and says to move there first (`gh stack up` or `down`, then `overbridge pr`). When the server holds a PR context bundle of the head that fired (`overbridge pr context`), the task
ends with a one-line digest of it, capped at 1,800 characters:

- unresolved thread ids with path:line (a bot's first sentence only, never a human's words)
- failing check names (never log text, which is the contributor's own output)
- the conflicted files
- the bundle's age and its path

With no bundle, one of an older head, or one read before the PR last changed, the plain task is sent. A running agent gets it in its inbox: an idle one is woken, and a busy one reads it
after its next tool call. A workspace with no agent pane running (such as a closed tab) has nothing to finish: its tab or
agent reopens with the task, whatever state the agent last recorded. A removed workspace is recreated under the same name on the PR's branch, and Claude starts with
`--continue`, keeping the earlier conversation. A delivery that fails, such as a branch another workspace holds, is retried after 30 minutes. A PR that leaves the
list, merged or closed, stops being watched. A PR the list never shows, such as one you didn't open, cannot fire. `overbridge watch ls` lists watched PRs; `overbridge watch rm <owner/repo#n>` stops watching one and keeps it from being
watched again. `watch.enabled: false` in the root `config.yml` turns this off.

**Nudges.** A trigger fires once per head commit, so a workspace stopped on a still-red PR would sit there. So each
tick also reads every claimed PR's needs from the same @prs list (no per-PR `gh` call): a merge conflict, failing
checks (named), unresolved bot review threads, behind the base branch, and a reviewer's block (changes requested, open
threads from people). When the owning agent is at rest, the watch puts one message listing them in its inbox:
`/merge-main` for conflicts and for a branch GitHub needs up to date to merge, `/pickup` for bot threads, and the standing steps: check whether a
failure is also red on the default branch (a main-wide break: say so, fix only what is yours, do not all pile on), sync
only if needed, resolve bot comments, run checks through `overbridge check`, push, and report what is left. A stack gets one
message to its workspace, layers listed bottom to top. A nudge never reopens a tab or recreates a workspace.

The need-set is hashed per PR (the head commit is not in it). The same hash is not resent within
`watch.nudge-cooldown-minutes` (30), and after `watch.nudge-max` sends (3) of one unchanged need-set the watch stops: the PR
shows ⚠ in @prs and `watch ls` lists it as STUCK. A changed need-set resets the count. The watch never nudges a busy or
asking agent, a workspace a trigger just woke, a paused PR (`w`) or one stopped with `watch rm`, a review environment, or an
iceboxed workspace; with `watch.nudge-thaw: true` the nudge goes to the iceboxed one's inbox and thaws it, unless it was iceboxed by hand.
`watch.nudge: false` turns nudges off.

**Saving CI.** Every requested fix ends in a push and every push runs CI, so the watch skips two cases:

- A draft last pushed more than `watch.draft-hold-hours` ago (24; 0 turns it off) gets no conflict or CI trigger and no
  conflict, CI or behind nudge. Push time is the head commit's, or its first check run's if later. Bot
  feedback still fires. A push or marking the PR ready ends the hold, and a wake from @prs (`W`) or a request you type
  ignores it.
- With `watch.skip-main-red` (on by default), a CI failure whose failing checks are all red on the default
  branch fires no trigger, since no push to the PR fixes it; the nudge still sends one workspace per repo to fix the
  default branch, and the trigger fires once the default branch is green if the PR still fails. Checks match by name.

**One reader.** `worklist refresh`, `prs refresh` and `reviews refresh` ask the server to refresh and read GitHub themselves
only when it serves no such refresh; a server that is off or does not answer fails the command. `worklist refresh --force` skips
the server's cache. A work row reads its pull request's checks, reviews and threads only while the PR is open, and holds them
for 5 minutes unless the PR is updated, so CI on a row can lag by that long. A merged PR's row shows its number and link.

**Cheaper polling.** The @prs refresh asks GitHub's notification feed first (`GET /notifications` with `If-None-Match` and
`If-Modified-Since`, REST budget; a 304 costs no points) instead of the one-point GraphQL probe. While the feed is quiet (it honours
`X-Poll-Interval`) and a real probe ran within `watch.reconcile-minutes` (5), cached rows stand and nothing is probed. A notification
for a listed PR newer than the last one seen drops the server's bulk and PR-context caches for it and makes the next refresh read in full.
An unreadable feed, a failed call or a rate-limit pause runs the old probe, and `r` in @prs always reads in full. The feed misses
some CI changes, so the periodic probe and 10 minute full read stay. `watch.conditional-poll: false` turns it off.

**Webhooks.** Unless `watch.webhooks.enabled` is false, the server also listens on `127.0.0.1:<port>/webhook` (loopback only; never
binding another address). Each delivery needs a valid `X-Hub-Signature-256` (HMAC-SHA256 of the raw body under the secret) before
anything is parsed; its `X-GitHub-Delivery` id is kept for an hour (1,000 ids, in `<meta>/webhook-deliveries.json`) so replays and
retries do nothing twice. GitHub signs no timestamp, so the id ring is the replay defence; a body over `max-body-kb` gets 413 and
`ping` gets 200. The secret comes from the variable named by `secret-env` or the output of `secret-command` (no shell, 10 s limit,
kept five minutes), never from the config. With neither set, the server writes a random one to `<root>/.overbridge/webhook-secret`
(0600) and uses that; a `secret-command` that fails gets 503. A `pull_request`, `pull_request_review`,
`pull_request_review_comment`, `issue_comment` (on a PR), `check_suite`, `check_run` or `push` delivery for a repo with a listed PR (or
an owner in `github-orgs`) drops the server's `overbridge gh` and `pr context` entries for the PRs it names (the repo's when it
names none), marks the cached @prs list old, appends a hint for the next refresh to read in full, and asks for a watch tick within two
seconds (bursts share one, at least 15 s apart). That tick uses `triggersFor` as usual, so a draft hold and `skip-main-red`
still apply; a webhook never wakes a workspace by itself. Webhooks add speed, not coverage: events are lost while the machine is
off or the tunnel is down, so the periodic probe, notification feed and 10 minute full read stay.
GitHub cannot reach a loopback port, so nothing arrives until you set up delivery. Pick one:
- Tunnel: cloudflared, or smee.io with its client pointed at `http://127.0.0.1:47821/webhook`. Then add a repository or organisation webhook with the tunnel's URL, content type `application/json`, the secret from `<root>/.overbridge/webhook-secret` and the events above. smee.io relays the raw body and headers, so the signature still verifies; anyone who learns the channel URL can send a delivery, but only a valid signature lets it through.
- Development: `gh webhook forward --repo=OWNER/REPO --events=pull_request,pull_request_review,pull_request_review_comment,issue_comment,check_suite,check_run,push --url=http://127.0.0.1:47821/webhook --secret="$(cat <root>/.overbridge/webhook-secret)"` (needs the `gh-webhook` extension).
- A relay you run: any forwarder that keeps the body and the `X-Hub-Signature-256`, `X-GitHub-Delivery` and `X-GitHub-Event` headers works.

Main-wide breaks: when a PR has failing checks, one GraphQL call per repo (not per PR) reads the failing checks of the default
branch's latest run. A PR whose only failures are red there is not nudged (nothing in it can fix them). Of the workspaces
whose PRs share such a failure, one is routed to fix it (the one already routed, else the lowest PR number; `State.mainFix`,
shown by `pr status` as `mainFix`), and the others are told who has it and to leave it alone. The routed one keeps the fix
while the default branch stays red, also from its fix branch, unless it is gone or iceboxed out of a nudge's reach.

The @prs tab marks watched PRs 👁 and paused ones 💤. Its bottom border shows the watched count and when a
sidebar last ran the watch tick. On a selected PR, `W` (`overbridge watch wake <owner/repo#n>`) sends its workspace a task
now: `/merge-main` for a conflict, a request to fix failed CI, or `/pickup` when the PR has neither. It recreates
a removed workspace as a trigger does and marks the triggers it sent as fired. It refuses while a watch tick
runs, while the agent is busy, and when the watch is off. With `watch.enabled: false`, @prs shows no watch marks or keys.
The guard keeps `watch wake` and `watch toggle` for the user, so a workspace agent cannot run them.
The guard also refuses `git rebase` and `git pull --rebase` aimed at a shared checkout (a bare clone under `.bare/`, an `@explore` checkout, another workspace's folder), however the target is named (`cd`, `git -C`, `--git-dir`). They take the same locks as every worktree's fetch, the source of `index.lock` and `packed-refs.lock` errors. Fetch and `git merge --ff-only` are fine; rebase inside a workspace's own worktree.
`w` (`overbridge watch toggle <owner/repo#n>`) pauses a watched PR or resumes a paused one. A paused PR fires no triggers
and its idle workspace stays. For a PR opted out by `watch rm`, `w` lets the watch retake it once its workspace
finishes.

## Pausing and relaunching

**Icebox.** `overbridge icebox <name>` pauses a workspace you will not touch for a while (say, one holding a
draft PR). It refuses if any repo has uncommitted or unpushed work. Otherwise it stops the workspace's apps and
queued checks, writes a handoff to `<ws>/.overbridge/handoffs/` (reason `icebox`), closes its tab and marks it
iceboxed. Claims and worktrees stay, so nothing else can take its branch or PR. No sidebar card;
`status` marks it `iceboxed`, and `up`/`layout` leave it out. `z` in a workspace's sidebar
iceboxes that workspace; a refusal (unsaved work) shows in the sidebar footer. In the Work tab (`@work`), `v`
switches to the iceboxed view, which lists every iceboxed workspace with age and claims, including ticketless task workspaces;
`z` there thaws the selected one, and `v` again returns to work.
`overbridge thaw <name>` reopens the tab, and the agent continues its conversation and reads the handoff. `--prompt <text>`
gives it a request to carry out after the handoff, in place of the handoff's Next line. The orchestrator thaws this way
when asked to pick up a PR whose branch an iceboxed workspace claims, and `overbridge start` or `overbridge tab` passes
its `--prompt` on the same way when the workspace it reaches is iceboxed. The merged-PR check removes an iceboxed
workspace whose PRs all merge, like any other. With `icebox.idle-days` set, the sidebar suggests
iceboxing a workspace whose claimed PRs are all drafts, untouched that long: its card reads
`draft PRs idle <n>d · icebox` unless the agent is waiting on you. Run `overbridge icebox <name>` to act; it only suggests.

Every iceboxed workspace has a reason (`Iceboxed.reason`): `frozen` (`icebox`), `inbox-wait` (`icebox --wait-inbox`, which keeps queued checks and accepts unsaved work), `check-wait`, `local review`, `blocked` (below) or `paused` (set by the machine-pressure loop's pause step, see
Machine pressure). `status` and the iceboxed view
show it.

**Inbox and tasks.** A work-requesting event opens a task, or reopens the done one of the same source (blocked and skipped ones stay): a merge conflict, red CI, review comments, a failed check, a merged or broken blocker, a message, a proposal change or a finished background agent (launched by the main session). Passed checks and notices open none. `overbridge inbox ls [--unread] [--json]` lists events, most urgent first, without marking them. `overbridge inbox wait [--timeout <seconds>] [--json]` returns the unread events, else the first to arrive, and marks them read; the default limit is 300 seconds and the largest 540. `overbridge send <workspace> <text>` puts a message in a workspace's inbox; it refuses an iceboxed one.

**Task list.** Each workspace keeps a task list, which its agent edits:

- `overbridge task add <title> [--kind impl|commit|ack|ci|conflict|ac] [--after <ids>]` adds a task and prints its id. `ac` records an acceptance criterion.
- `task dep <id> <on>` makes one task wait on another.
- `task start <id>` starts or reopens one.
- `task resolve <id> done|obsolete|skipped|blocked|failed [--note <text>]` ends one. Every result but `done` needs a note, and `done` is refused while the task waits on another.
- `task ls` and `task status` print the list and the counts (`--json` for both).

**Waking.** An unread inbox event revives its workspace: a dead session reopens on its conversation for an event less than a day old, and an iceboxed one is thawed when its reason lets the event through. `info`, `message` and `agent-done` events never reopen or thaw a workspace. An iceboxed
workspace takes events of any age; `blocked`, `paused` and `local review` take only those that arrived after it was iceboxed.

| Reason | Check results | Tasks (review, CI, conflict, proposal, blocker) |
| --- | --- | --- |
| `frozen` | stays | stays |
| `blocked` | stays | thaws, lifting the block |
| `paused`, `local review`, `check-wait`, `inbox-wait` | thaws | thaws |

**Block.** `overbridge block <name> --on <workspace>` iceboxes a workspace until another merges.
It is `icebox` (same refusals, handoff and closed tab, claims kept) plus a record of the blocker and its branch and PR.
`status` and the iceboxed view show `blocked on <ws> (<repo>:<branch> #<pr>)`. The merged-PR sweep (`overbridge top sweep`,
run by the server and the sidebars) writes to its inbox once the blocker's PRs merged, or once the sweep's own cleanup removed the
blocker as merged, which thaws it. A blocker removed any other way
(Cleanup, kill, watch, session end) or lost with no record is never taken for a merge: the workspace stays iceboxed and
shows `blocker <ws> removed, not merged`; `thaw <name>` it by hand or block it on something else. Refused: itself, a
missing or departing blocker, and a cycle. An agent may block only its own workspace; the orchestrator any. `thaw`
clears the block.

`overbridge block <name> --on-pr <owner/name#n | PR URL>` waits on a PR instead, whoever opened it. It is the only way to follow a
PR you did not open. The watch must be on (`watch.enabled`) and the PR open; failed CI or a conflict already on its head when the block is set is
recorded as seen. Each watch tick reads every blocking PR, one batched call per repo through the server's item store, and
writes to its inbox, which thaws it, when the PR merges (with a note to merge the default branch), or when its CI fails or it conflicts on a
head the block had not seen (with a note naming the change, so the agent can block again or carry on). A PR closed without
merging leaves the workspace iceboxed and shows `blocker <owner/name#n> closed, not merged`.

**Explore.** The `@explore` orchestration tab (`overbridge explore`) shows a repo as it is on its default
branch, nothing claimed. A picked repo gets a detached checkout of `origin/<default>` at `<root>/@explore/<repo>`,
with the top panel's app and editor buttons over it and a terminal below in the repo's dev shell. The tab is split like the diff
viewer: the repo list stays on the left (`▸` marks the open repo, `●` one with a checkout), and Enter or a click on
another repo swaps the panel beside it.
The checkout moves to the latest default branch on every pick and every 5 minutes while the tab is focused,
only when no tracked file is changed and it has no commits of its own; untracked files don't block it. `overbridge explore sync <repo>` does it by hand. If a sync doesn't move the checkout, the panel says why.
Apps started there take ports from the same pool as the workspaces', and stop when you switch to another repo. Apps
marked `when: feature-branch` are not offered. `q` closes the pane.

`icebox` deletes nothing unless you ask. `icebox <name> --prune` deletes the paths listed in the repo's
`icebox.prune` (`node_modules`, `target`) once the workspace is marked iceboxed, skipping anything git does not ignore,
anything it tracks, and anything that leaves the repo through a symlink. `.git` and `.claude` are never valid paths. `icebox <name> --drop-worktree` removes the worktrees, keeping every claimed branch, so the
workspace folder is empty (its claims keep the name reserved). `thaw` recreates each worktree
on its claimed branch under the same workspace name; it refuses, leaving the workspace iceboxed, when a folder is in
the way or git cannot check the branch out. It refuses up front when a worktree holds ignored files (a `.env`) that
`--prune` would not delete, since git does not count them as unsaved work. Both flags can be combined.

**Handoffs.** `overbridge handoff new [--reason context|manual]` writes a skeleton to `<ws>/.overbridge/handoffs/` with a State table filled from the checkouts, and prints its path. `handoff latest` prints the newest one and whether each repo still matches it (`match`, `moved-forward` or `drift`); `--list` lists the newest five. `handoff picked-up [file]` marks one as picked up.

**Relaunch.** `overbridge relaunch <name>` restarts a workspace's agent in its own tab with new settings. It writes a
handoff (reason `relaunch`), stores the settings and restarts the agent on `/read-handoff`, resuming its last
conversation. `--fresh` starts a new conversation instead, and `--prompt <text>` gives the agent a request to carry out
after the handoff. Claude agents, the orchestrator included, start with Code Mode on (`CLAUDE_CODE_EXPERIMENTAL_CODE_MODE=1`: only `REPL` and `Poll`) unless the launching shell, `agent-launch` or `--no-code-mode` sets it. `--no-code-mode` sets `CLAUDE_CODE_EXPERIMENTAL_CODE_MODE=0`, `--chrome` adds Claude Code's
`--chrome` flag, `--env NAME=VALUE` sets any variable except `OVERBRIDGE_*`, and arguments after `--` go on the agent's
command line. These settings replace earlier ones and persist for `up`, `tab`, and `thaw`. A relaunch with
no flags goes back to the root `config.yml`'s `agent-launch`, which sets env and args per agent kind for every workspace.
`--keep-launch` restarts on the stored settings instead, and takes no launch setting:

```yaml
agent-launch:
  claude:
    env: { CLAUDE_CODE_EXPERIMENTAL_CODE_MODE: 0 }
    args: [--chrome]
```

**Roles.** The root `config.yml`'s `agent-roles` gives each role a `model` and an `effort` (`low`, `medium`, `high`, `xhigh` or `max`), passed as `--model` and `--effort`:

```yaml
agent-roles:
  orchestrator: { model: claude-opus-5-6, effort: high }
  implementer: { model: claude-opus-5-6, effort: high }
  reviewer: { model: claude-opus-5-6, effort: high }
  check-wake: { model: claude-sonnet-5-6, effort: low }
```

Which role applies:

- `orchestrator`: when an orchestration tab starts.
- `implementer`: every workspace agent (`start`, `relaunch`, `up`, `tab`, `thaw`).
- `reviewer`: the `default`-model personas of a review panel (`review plan` prints it as `reviewerRole`).
- `check-wake`: when a finished check thaws an iceboxed workspace or reopens its closed agent; the conversation resumes, and a field it leaves unset comes from `implementer`.

A result delivered to a running agent changes nothing. The agent keeps the role, across restarts, until the next `relaunch`, `thaw` or tab reopen; an agent the server hosts keeps it through a relaunch too, until its tab is reopened. A model or effort from `overbridge model`, `relaunch -- --effort x` or `agent-launch` args replaces the role's. A role takes effect when an agent starts: change it, then relaunch, never mid-session, since thinking blocks carry over only between models of the same family. Unset roles change nothing.

`overbridge claude <name>` supervises the agent. A relaunch signals the supervisor, which stops the agent and every
process under it (SIGTERM, then SIGKILL after 10 seconds) and starts it again. For an agent with no supervisor,
the relaunch closes its tab and opens it again. Set
`OVERBRIDGE_NO_SUPERVISOR=1` before `overbridge up` to run agents without a supervisor; relaunch then always reopens
the tab. Relaunch refuses an agent that is mid-turn unless you pass `--force`.

Agents get less. The orchestrator can relaunch any workspace, and a workspace's agent only its own. Either may pass
only `--no-code-mode`, `--chrome`, `--prompt`, `--fresh`, and `--force`, since `--env` or an argument such as
`--dangerously-skip-permissions` would let an agent loosen its own permissions. The guards block those, and the command
accepts them only from an interactive terminal that is not under a supervisor or marked by Claude Code's `CLAUDECODE`
variable. These checks raise the bar; they do not make bypass impossible.

**Model.** `overbridge model <name> <model>` relaunches a workspace's agent on another model, as
`relaunch` does: a handoff, then a restart that resumes the conversation (`--fresh` for a new one, `--force` to stop a
mid-turn agent). It keeps the workspace's other launch settings and passes `--model <model>` to the agent, so it persists for `up`, `tab`, and `thaw`, whereas `/model` in the tab lasts one session.
A workspace model replaces any `--model` in the root `config.yml`'s `agent-launch`. `default` drops the workspace's
model, and `overbridge model <name>` with no model prints the one its agent starts on. `--effort <level>` (`low` to
`max`, or `default` to drop it) sets the reasoning effort the same way. `--when-idle` applies the change once the
current turn ends, with no handoff. `overbridge model @root` sets the orchestrator's. Agents may run it: the
orchestrator for any workspace, a workspace's agent for its own. A later `relaunch` replaces every setting, model
included. `overbridge model <name> --check` runs the model its claude agent starts on (root `agent-launch` layered under its own, with its launch env)
through the installed `claude` once, with a 20 s limit, and prints `ok`, `unrecognized_model` or `unknown (<why>)`; it exits 1 on
`unrecognized_model`. It is opt-in: one short real request per id.

## Cleanup scan

**Seeing what was removed.** `state.json` keeps the last 20 removals under `cleanups`, each with its outcome and cause.

**What the merged-PR check leaves behind.** `overbridge cleanup` reports every workspace the check does not remove, and
orphans: workspace folders under the root that `overbridge status` does not list. It removes nothing. Verdicts:

- **`remove`**: every claimed PR has merged. Or a PR that names the item merged from another branch, so none was
  recorded. Or the item is done and no PR is open. Or it is a `task/` branch with no PR and no commits whose session is
  at rest. Or it is an orphan.
- **`review`**: one of the above, but something would be lost. A repo has uncommitted changes, commits that are on no
  remote branch and in no merged PR, or a stash made on its branch. Or the folder holds files that are neither worktrees
  nor generated. Or the session is mid-turn.
- **`rebind`**: the workspace is named for a done item and holds an open PR for a different item.
- **`ask`**: no PR, no commits, and nothing unsaved, and the item is not done. It was never started.
- **`keep`**: work in progress, or a read failed.

**Back up, then remove.** `overbridge rm <name> --local` prints what exists only on this machine and a digest. `overbridge rm <name> --backup <digest>` pushes it to `backup/<name>/<sha>` branches, leaving your branches and index alone, then removes the workspace. It removes nothing when the files changed since they were listed or a push is not confirmed on the remote. It refuses orchestration, admin, review and iceboxed workspaces.

**Pruning branches.** `overbridge branches prune [--repo <name>] [--dry-run]` deletes local branches whose tip is the head of a merged or closed PR, or whose commits are all on a remote branch, and prunes stale worktree and remote-tracking entries. It keeps claimed branches, stack layers, checked-out branches, the default branch, branches with an open PR and unpushed work.

`branches prune --remote [--repo <name>] [--delete] [--keep <glob>]... [--grace-days <n>]` reports remote branches of merged PRs, and deletes them only with `--delete`, once the merge is older than the grace (default 7 days). The server runs the local prune every `life.branches.interval` (6h) unless `life.branches.enabled` is false; its first run only reports (`dry-run-first`). It deletes remote branches only for the repos in `life.branches.remote.repos` (none by default).

**Agent-recommended cleanup.** A workspace ending with no PR to ship (filing a ticket was the whole task, the scope check said SPLIT and filed the slices, an audit or spike filed tickets, a duplicate was closed, the work is blocked) runs `overbridge cleanup mark --reason "<why>" [--items a,b]`, or `overbridge release --cleanup --reason "<why>"`, which also frees its claim. The mark records each repo's HEAD. `overbridge cleanup` then reports a clean workspace as `remove` / `agent-recommended` with the reason and the filed items, and one with unsaved work as `review`. A later commit, a push that moves HEAD, or a PR clears the mark with no step from the agent (`cleanup unmark` takes it back). `overbridge status` shows `ready for cleanup: <reason>` and the sidebar card says the same while the agent is at rest. The `mcp__overbridge__cleanup_mark` tool does the same from an agent.

`overbridge cleanup --json` prints the facts behind each verdict, and `--no-fetch` skips fetching the repos first.

The PR reads behind a verdict are kept in `<meta>/cleanup-facts.json`: a merged PR (or a commit's merged PR list) is not read again for 30 days, and any other read is reused for 2 minutes, so a scan right after another costs git reads only (git facts are always live). Reads that are not stored run overlapped, in a bounded pool (`crates/ob-life/src/cleanup_rounds.rs`): a pass over every workspace records the `gh` reads it lacks, they run together, and the scan repeats until a pass lacks none, costing a few round trips, not one per read. A work item's status is one of those reads (stored 2 minutes like an open PR). A read that fails is not retried and leaves its workspace at `keep`.

The limits are the root `config.yml`'s `life: {cleanup: {...}}` section (reference: `docs/config-sections-reference.md`): `gh-timeout` (30s), `git-timeout` (15m, also the fetch), `fact-ttl` (2m), `immutable-max-age` (30d), `concurrency` (24), `max-rounds` (6) and `pr-search-limit` (30). `overbridge rm` reads `life: {remove: {...}}`: `git-timeout` (15m, each worktree removal and hook-less git call) `term-grace` (3s, between SIGTERM and SIGKILL of a leftover process), `tab-gone-timeout` (5s, how long the background worker waits for the removed tab to close) and `tab-gone-poll` (100ms, how often it looks).

`overbridge rm <name> --background-finish` is the detached worker a background removal starts: it rechecks the workspace is still cleanable (a kill skips that), stops its apps, snapshots its links, removes it and writes the cleanup log, and on failure restores the workspace with the error on its card.
`overbridge rm <name>` also removes an orphan: it removes the folder's registered worktrees from their bare repos,
prunes them, and deletes the folder. Without `--force` it refuses when a worktree has uncommitted changes or
unpushed commits, or the folder holds other files. The `cleanup` skill runs the scan from the orchestration tab,
asks which `remove` workspaces to delete, and runs `overbridge rm` for those.

## Commands inside a workspace

Inside a workspace (shell pane or its Claude):

```nu
overbridge checkout app feat/login        # adds repo if missing, claims + switches
overbridge checkout infra '#42'           # pick up a PR
overbridge pr                              # record PRs for claimed branches
overbridge item brief 12                   # one JSON document for a work item: body, newest comments (10), lineage, open PRs and branches naming it, who claims it, its proposed branch. Reads through the bulk store; on failure {ok:false,step,done,next} with the command to run, exit 1. Tool item_brief
overbridge pr checks                       # the PR's checks from the server's shared read, as gh pr checks --json
overbridge pr status                       # one JSON line: behind/conflicts, checks grouped, threads bot/human, reviews in flight, next action (see PR context bundle)
overbridge pr context                      # the PR's threads (text, path, line, hunk), reviews, failing checks with log tail and conflict facts, from the server's cache (see PR context bundle)
overbridge gh issues 12 13 14 --repo o/r   # any number of issues and PRs in one cached GraphQL call; also gh pr-state, gh linked, gh prs, gh search (see Bulk GitHub reads)
overbridge ci logs app --pr 42             # [--failed, the default, is accepted] the failing step output of the PR's failed checks: last 40 lines per step, no ANSI or timestamps, rerun hint. A failed job's log is cached by job id for good; --run <id> reads one run (cached once complete), --job <id> one job; --tail n sets the lines. Goes through the server's rate-limit gate when it runs
overbridge find login                      # workspaces, claims, inbox events, requests and tasks holding every word
overbridge status --all                    # claims, PRs, stacks; `from <branch>` marks a workspace re-bound from another claim
overbridge release app
overbridge shell app -- just test         # run a command in the repo's dev shell
overbridge check app -- just test         # the same, queued: one heavy command at a time across workspaces
```

Run `overbridge help` for every command.

## Layout

```
~/workspaces/               ($OVERBRIDGE_ROOT)
  repos.toml                registry: [repos.<name>] url, default_branch?
  .bare/<repo>.git          bare clones (refspec → refs/remotes/origin/*)
  .overbridge/state.json    claims, lock-protected (.overbridge/state.lock)
  .overbridge/layout.tmux   generated tmux layout script, plus tmux.conf, agent/, top/, apps state
  .overbridge/check-queue/  one ticket per queued or running `overbridge check`
  <ws>/                     named for its work item, e.g. gh-app-12
    CLAUDE.md               generated workspace rules
    .claude/settings.json   OVERBRIDGE_NAME env + guard hook
    <repo>/                 worktree
```

`overbridge add <repo>... [--ws name]` adds a worktree of each repo to a workspace. `overbridge whoami` prints the workspace the process is bound to, and fails outside one.

## Automerge

A workspace's PR is merged as soon as a fresh `@prs` read shows it ready, with no agent involved. All of these must hold:

- The repo and the PR are both yours (the account `gh` is signed in as), and the PR targets its default branch.
- It is not a draft, every check passed and GitHub reports it `CLEAN`.
- No review thread is open, no changes are requested and no bot review is in progress.
- No open PR is stacked on it, and its worktree has nothing the PR lacks.

Admin, review and iceboxed workspaces are skipped. Make the PR a draft to hold it. `watch.automerge: false` or `watch.enabled: false` turns automerge off. Without webhooks, a
finished check is seen only at the next full list read.

## Armada

An armada runs an epic or a set of tickets: a list of items and what each waits on. overbridge starts a workspace for each unblocked item and the next ones as their blockers allow. The `armada` skill gathers the items, proposes missing dependencies and creates it once you agree.

- `overbridge armada create <name> --file <json> [--mode merge|pr]`, `ls`, `status`, `add`, `drop`, `dep`, `retry`, `pause`, `resume`, `rm`, `tick`. A workspace's agent reports a block with `armada blocked --on <item> --why <text>`: the workspace is iceboxed and thawed when it can go on.
- `merge` mode: an item starts once its blockers merge, and every PR targets the default branch.
- `pr` mode: an item starts once its blocker's PR is up, on top of that branch. `stack.style: gh-stack` also links the PRs with `gh stack link`; `branch` only bases them; `none` follows merge rules. A stack is linear and at most `stack.max-depth` deep.
- An item is merged only once its change is on the default branch. A PR merged into its blocker's branch waits for that branch to land, and is stalled and reported when it never will.
- The watch runs it (`watch.enabled`). Root `config.yml` holds `armada.mode` and `armada.max-parallel`.

## How many workspaces

Past some number of active workspaces, checks mostly wait in the queue and no more get done. overbridge learns that number for each repo on this machine from the last 7 days of checks: the ideal is the most workspaces at which a check waited under 10 s on average, and the max the most under 30 s. With too little history both are 8. `overbridge history --by capacity` shows the figures.

A workspace is active while Claude or a subagent of it is working, or a check of it is queued or running; one just created or thawed also counts for 5 minutes until its first turn. An idle or stuck one, waiting on you or with only a background shell, does not count, and neither does an iceboxed, admin or review one.

- Over the ideal, `start` and `new` warn, and armadas start and thaw nothing.
- Over the max, an agent's `start` or `new` asks you for permission. Your own are never blocked.

Root `config.yml`: `max-workspaces: dynamic` (default), a number that sets both, or `off`.

## Claude Code plugin

`plugin/` skills:

- `workspace`
- `ship-pr`: commit, mob-review panel and fixes before push, PR, stacked PRs, splitting a branch into a stack, Copilot and CodeRabbit review requests. It asks CodeRabbit for a first review at most once (on a draft with none), never after a push (incremental review covers that). It does not wait for CI or reviews; overbridge's watch brings the workspace back.
- `workspace-admin`
- `armada` (orchestration tab): run an epic or a set of tickets as dependency-ordered workspaces.
- Dev loop:
  - `loop-item`, the sole work-item entry point: scope gate, plan approval, implement, self-review, then PR. `--no-pr` or `loop.pr: false` stops before the PR.
  - `scope-item`
  - `plan`: asks every open design question, gathers a design (made with Claude Design when there is none), example API and schema shapes and a benchmark baseline, then publishes a one-page plan for approval. `loop-item` runs it before plan mode.
  - `propose-changes` (submits the changes that need [approval](#approvals))
  - `pickup` (also picks up a PR by URL, number, item id or branch)
  - `merge-main`, which also rebases
- Dependencies: `update-library`, `audit-vulns`.
- `audit-arch`: audit a crate or the project for architectural issues; file the worst as tech-debt items.
- `read-handoff`: continue from a handoff file after `/clear`.
- `audit-history`: reads recorded findings and history in four modes (review noise, where time and context went, which repo tools to speed up, which questions to the user were unneeded).
- `whip --revisit` (orchestration tab): ask the Claude of each workspace with a branch ahead of main whether the commits are still relevant; continue if so.
- `whip` (orchestration tab): find every workspace with outstanding work, such as a draft PR, a conflict with main, review feedback, a red build, uncommitted or unpushed work or an item not yet shipped, message its Claude a plain "continue" naming what is left. Skips done workspaces, ends with a sent/skipped table and takes `--dry-run`.
- `cleanup` (orchestration tab): report finished, orphaned and never-started workspaces from `overbridge cleanup`; remove safe ones once you confirm. Takes `--dry-run`.
- `distill`: shorten skill and agent-instruction files without changing their instructions; report bytes saved per file.
- `writing`: how to write tickets, spikes, PR text, code comments, agent files and copy. Skills that publish text follow it.

Skills read the repo's `overbridge.yml` (`project-management`, `commands`) and use `overbridge item` for work items. `loop-item --tech-debt "<problem>"` files items with `overbridge item create --tech-debt`, so set `project-management.tech-debt`.

`overbridge item close <id> --done|--partial [--gap text|--gap-file -]` closes (`--done`) or comments and leaves open (`--partial`) the item, and files the gap as a new item under the same parent. It prints one JSON object with both URLs. Steps already done are skipped (a finished item, a gap item carrying the `[overbridge-gap-of: <id>]` line, an identical comment), so a rerun is safe. A failure prints `{ok:false,step,done,next}` with the rerun command and exits 1. Jira closes by moving the ticket to `Done`; a workflow that names it otherwise fails with jira's message.

`overbridge item edit <id>` takes `--title`, `--body` or `--body-file`, `--add-label`, `--remove-label`, `--add-assignee` and `--remove-assignee` (comma-separated, at least one). `overbridge item comment <id> --body|--body-file` adds a comment, and `overbridge item reopen <id>` reopens a closed item (`--status` names the Jira state, `To Do` by default). On GitHub every item write drops the server's cached reads of the issues it named and the held issue lists.

`audit-vulns` reads Dependabot alerts, so it needs a GitHub repo.

You don't install the plugins: every workspace and orchestration Claude starts with both plugins enabled from the installed overbridge (`extraKnownMarketplaces` and `enabledPlugins`, written to `.claude/settings.json` and passed with `--settings`), so skills match the running version. `overbridge start` stops with a fix if the install has no plugins, and warns if Claude has another `overbridge` marketplace (such as one added by hand). Remove it with `claude plugin marketplace remove overbridge`.

`plugin-review/` is the second plugin, `overbridge-review` (enabled the same way), with the review panel:

- `mob-review` (given a PR URL, number, item id or branch, first claims and checks out the PR)
- `update-personas`
- the `persona-*` reviewers (readability, structure, failure-paths, tests, ui, ui-input, performance, security, production-protector, ac-check, skills, github-actions, database, rust-best-practice)

It reads `review.*` from `overbridge.yml` (see below).

Besides the personas, `mob-review` runs the built-in `code-review` skill and, unless `review.coderabbit.enabled` is `false`, the CodeRabbit CLI. Reviewing by handle claims the PR with `overbridge checkout`. `ship-pr` runs `mob-review` before the push when this plugin is installed (`loop-item` runs it instead when `review.ship-pr` is `false`). Nothing in `overbridge-review` needs `pickup`; `merge-main` and `pickup` from `overbridge` are optional.

Repo-local personas go in `review.local-dir` (default `.overbridge/personas`) as `<name>/SKILL.md` or `<name>.md`, in built-in format. A same-named local persona replaces a built-in. The root `config.yml`'s `persona-dirs` (absolute, `~/`, or root-relative) adds shared personas for all repos: overbridge reads each one's `persona-*` folders after built-ins and before repo personas.

A persona with `extends: <name>` in its frontmatter is an addendum: it never runs alone; the `<name>` reviewer reads its rules too. Its `guard-*` keys, if any, widen when `<name>` runs. Teams can keep house rules in addenda without adding reviewers. `review.exclude` also takes an addendum's name.

```yaml
# <root>/config.yml
persona-dirs:
  - ~/team-skills
```

Each persona's frontmatter says when it has work (`guard-paths`, `guard-files`, `guard-lines`, `guard-tests`, `guard-exclude`, `guard-min-lines`, `guard-item`, `judge-hunks`, `panel-model`, `extends`; values are JSON; see `crates/ob-work/src/review/persona.rs`). A local persona may use the same keys; with none it always runs and judges for itself. To save cost, the built-in `tests` persona runs only when a test file changed (`guard-tests: "only"`) and `readability` only when a changed source line is a comment or doc line (`guard-lines`). Guarded-out personas are not spawned; the coverage table shows `skipped (<reason>)`. Check a guard by comparing `overbridge history --by reviews` (useful findings per minute) before and after.

Skills call commands for the panel's deterministic parts and keep only the judgement:

- `overbridge review plan [--base <ref>] [--out <dir>]` writes `diff.patch`, `files.txt`, the PR description and the work item's text for every reviewer (`context.md`; no item text for Jira) and the PR's Copilot comments (`copilot.jsonl`) to a scratch folder and prints JSON:
  - the base (a named one, the PR's base, the stack layer below, or the default branch)
  - `own`
  - whether the branch is `behind`, and whether a merge would clearly shrink the diff
  - whether this tree was `alreadyReviewed`
  - the panel (`review.personas`, `review.exclude` and guards applied; unmatched names are errors). `judge` personas still decide from the hunks whether they have work.
  - `size`, the changed lines; its `split` is true from 400 lines, where proposing a stack split is worthwhile
- `overbridge review ask [--ws <ws>] [--file <path>] [--line <n>] -- <question>` asks a review workspace's agent about the change. Only you can run it: the window's "Ask about this change" box does. It refuses an iceboxed workspace. The agent answers with `overbridge review answer <id> --body <text>`, and the Reviews screen shows the answer beside the diff. The 20 newest questions of a workspace are kept in `<meta>/review-asks/<ws>.json`.
- `overbridge review draft [--ws <ws>] (--file <path> --line <n> [--left] | --finding <id>) --body <text>` adds your own line comment to the review, and `overbridge review draft <id> (--body <text> | --discard)` edits or discards it. A comment made from a finding is sent instead of that finding. `overbridge review summary [--ws <ws>] --body <text>` sets the overall comment (empty restores the held summary), and `--write` asks the agent to write it from the comments, which it answers with `overbridge review summary --body`. The comments are kept in `<meta>/review-drafts/<ws>.json` until `review post` or `approve` sends them, always, with or without findings; `--rev <n>` refuses comments changed since you read them. A comment written for an older head goes in the review text.
- `overbridge review coderabbit <dir>` runs `coderabbit review --agent` over the diff `review plan` scoped: the branch's commits since the merge base (`--committed --base-commit`), or the working tree if nothing is committed.
  - It needs CodeRabbit CLI 0.9 or later; install with `curl -fsSL https://cli.coderabbit.ai/install.sh | sh` or `brew install coderabbit`, then `coderabbit auth login`. overbridge does not install it; without it, the reviewer shows a skip.
  - It blocks until the review ends or `review.coderabbit.timeout-seconds` (default 300: the panel never waits long on an advisory reviewer), so `mob-review` starts it in the same message as the personas.
  - It writes `<dir>/coderabbit-cli.json` (the raw event stream goes to `coderabbit-cli.ndjson`).
  - Findings map to the panel's schema: `critical` and `major` are `change-requested`, `minor` a `nit`, `trivial` and `info` `future`. The full comment is the finding's `detail`; its fix instructions and suggestions are the `suggestion`.
  - A run with no findings gives the reason in the file's `status`: `skipped` (CLI missing, not signed in, rate limited, or CodeRabbit skipped the review), `timed-out` or `failed` (a non-zero exit or a stream that never completed; findings seen before it are kept). The coverage table and history record show it, never a clean pass.
  - CodeRabbit's rate limits are per developer and hourly (3 to 12 CLI reviews an hour by plan), so rerunning the same code while limited skips again.
- `overbridge review aggregate <dir> [--own|--theirs]` merges the persona JSON in `<dir>`:
  - It drops a `code-review` or `coderabbit-cli` finding a persona (or `code-review`, for CodeRabbit) already made within 3 lines on the same file, anything Copilot said within 3 lines on the same file, and style nits on someone else's code.
  - It ranks the rest and prints the coverage table. Output that is not valid JSON is listed as `unparsed`.
  - It appends a `review` record to the workspace history (see `review.record`): trigger (`review plan --trigger ship-pr|review-pr|manual`), wall time, status, each reviewer's timing, queue wait, effort (`code-review` is a reviewer with its effort), tokens and cost, and its findings by severity and category, each with an id, file, line, a summary cut to 160 characters and an outcome (never diff or code text).
  - It prints a `summary`: counts, the ranked findings, coverage per reviewer and the exact next steps.
  - `review plan` prints `waves`, the reviewers to start together (`review.max-parallel`, else the `agent-gate`).
- `overbridge review outcome <dir> --fixed <ids> --skipped <ids> [--confirmed <ids>] [--contradicted <ids>]` records what became of findings (ids from the summary). The newest outcome wins; the sidebar card shows `last review: N findings, M fixed, age`.
- `overbridge review stats [--days n] [--repo r] [--ws w] [--json]` reads these records from all workspaces: runs, total, median and p95 time, findings per run and by severity, fixed and duplicate rates, skips, cost, a ranking by useful findings per minute and per dollar, and reviewers finding nothing or only duplicates. Older records lacking these fields are backfilled on read (trigger from the Skill calls, queue wait and cost from the subagent records; nothing is rewritten). The Perf tab's Mob review view adds recent runs and findings (`s` sort, `f` repo, `b` workspace, Enter runs). `overbridge history --by reviews` and `stats export` (`review` and `reviewer` lines) carry it too.
- `overbridge review mark` records the worktree's tree as reviewed, so `review plan` reports `alreadyReviewed` for it.
- `overbridge skills lint [plugin dir...]` checks skill files: links and `Step N` references resolve, personas have their sections in order, a valid guard and a row in `panel.md`. `just check` runs it.

Other workflow steps are commands:

- `overbridge ship prepare` prints `ship-pr`'s state as one JSON blob: branch, claim, local gh stack and its base layer, item, commits ahead of the base, PR, `dirty`, and `own` (the viewer is `ADMIN`).
- `overbridge sync-main [--merge | --rebase]` is `merge-main`'s clean path. With neither flag it follows `sync.strategy` in
  `overbridge.yml` (`merge`, the default, or `rebase`; stacks always rebase). A branch that is only behind is not synced:
  the skills sync on a conflict, a change the work needs, or GitHub's `BEHIND` merge state. It refuses a dirty tree, the default branch, a detached HEAD,
  a merge already in progress and a stacked branch; otherwise it fetches the default branch alone and merges (or rebases,
  behind a `<branch>-pre-rebase-backup` ref). It stops at the first conflict, leaves it in place and lists the unmerged files,
  and never pushes. Exit 1 on a refusal or a conflict. `--check` reports `status`, `onlyMine`, `staleBase` and `safeToForce` without merging.
- `overbridge stack verify [--fix] [--below a,b]` lines every branch below the head of a gh stack up with origin (`create`, `fast-forward` with `--fix`, `keep`, or a stop on `diverged`) and checks, by comparing patches, that a push drops no origin commit. Exit 1 when a push would not be safe.
- Nothing waits on CI: an agent pushes, checks the PR is open and everything is pushed, then stops. The watch takes every PR it owns (each layer of a stack, each claimed branch) and brings the workspace back on a CI failure, a conflict, or a review. The `pr_checks` tool reads the checks once.
  - In every workspace and every turn, the guard denies `ci wait` (which does not exist), `gh pr checks --watch`, `gh run watch` and a `for`/`while`/`until` loop over `gh pr|api|run`.
  - The guard also refuses a `for`/`while`/`until` loop around `overbridge check` (each check queues on its own; a loop holds one Bash call for every wait and requeues a given-up check).
  - `skills lint` refuses a skill file that mentions `ci wait`.

`overbridge stack policy` prints the repo's `stack:` rules as JSON; with `--layers <branch>:<lines>:<files>[:independent],...` (and `--trunk <branch>`) it adds the PR plan and build steps, and exits 1 when `max-depth` refuses the plan. `overbridge review status <dir>` says which panel reviewers have written their result into the scratch folder.

### Skill extensions

Teams can extend skills without forking. Each skill names extension points (phases) and follows each phase's text alongside its own steps. It reads all phases in one call at the start, `overbridge skill begin <skill> --phase a,b`. The call also runs the prereqs check, returning the workspace, its claims and `project-management.name` as one JSON line: `{ok, workspace, claim, ext:{phase:text}, config}`. `ext` holds only phases that have text. A failed step gives `{ok:false, step, error, done, next}`, where `next` is the command to run. The call only reads (it never sets the phase), and `--config k1,k2` adds more config keys. `overbridge ext <skill> <phase>` still prints one phase. On conflict, the extension wins.

An extension is a Markdown file of instructions, at `<dir>/<skill>/<phase>.md`. A file at `<dir>/all/<phase>.md` applies to every skill with that phase, such as `prose`. overbridge reads these directories, least specific first:

1. Each directory in `skill-extensions` in the root `config.yml`, in order. A path can be absolute, start with `~/`, or be relative to the root.
2. The repo's own `.overbridge/ext/`.

```yaml
# <root>/config.yml
skill-extensions:
  - ~/team-skills/overbridge-ext
```

| skill | phases |
| --- | --- |
| `ship-pr` | `commit`, `screenshots`, `pr-body`, `post-pr`, `prose` |
| `loop-item` | `read-item`, `plan`, `create-item` (`--tech-debt` only) |
| `scope-item` | `verdict` |
| `pickup` | `fix`, `prose` |
| `update-library` | `create-item`, `prose` |
| `audit-vulns` | `create-item`, `prose` |
| `mob-review` | `panel` |
| `read-handoff` | `write` (handoffs an agent writes, not the ones `icebox` and `relaunch` write), `resume` |

`overbridge ext list` shows every extension file it finds. A phase with no file is left out of `skill begin`'s `ext`, and the skill carries on as written.

### Mods

A mod is your own Claude Code plugin, such as a theme, a status line, a hook, or a slash command: a folder holding `.claude-plugin/plugin.json`. `overbridge mods` keeps mods in one folder; every workspace Claude loads all of them. Orchestration tabs load only the overbridge plugins.

```sh
overbridge mods install <git-url|path> [--name x]   # clone a git URL, or link a local folder
overbridge mods update [name]                       # git pull --ff-only each cloned mod
overbridge mods ls                                  # name, version, source, valid or not (bundled mods too)
overbridge mods rm <name>                           # remove one
```

- **`install`** clones a git URL into the mods folder, or links a local folder there, then runs `claude plugin validate` on it. A failing mod is removed and the validator's output printed. Refuses an installed name, or a plugin name another mod has. `--name` sets the folder name; the default is the last part of the URL or path, without `.git`.
- **`update`** runs `git pull --ff-only` in each cloned mod, or in the one you name, then validates it again. A pull that fails validation, or takes another mod's plugin name, is reset to the previous commit. A failed pull leaves the mod on the passing commit, still loaded. Linked mods are revalidated without a pull: edit them in place.
- **`ls`** prints one line per mod: its folder name, the version from its `plugin.json`, its git remote or link target, and whether it validates.
- **`rm`** deletes a cloned mod's folder. For a linked mod, it deletes only the link, never the folder it points to.

The mods folder is `mods` in Claude's config folder (`~/.claude/mods`, or `$CLAUDE_CONFIG_DIR/mods`). To use another folder, set `mods-dir` in the root `config.yml`: an absolute path, a `~/` path, or a path relative to the root. Only the root `config.yml` can set it.

`install`, `update`, and `rm` write `<mods folder>/.claude-plugin/marketplace.json`, with one entry per mod, named for its `plugin.json`. A workspace Claude registers that folder as the `overbridge-mods` directory marketplace and enables each mod it lists as `<name>@overbridge-mods`, in the same settings that load the overbridge plugins. Claude reads a directory marketplace in place, so an edit to an installed linked mod applies after `/reload-plugins`, with no reinstall. A newly installed mod loads in each workspace Claude started after the install. A folder added to the mods folder by hand loads only after `overbridge mods update` adds it to the marketplace; until then `ls` shows it as `not loaded`.

Mods that ship with overbridge, such as `compact-work`, sit in the package's `mods/` folder. A workspace Claude loads them in place from the installed package, as the `overbridge-bundled-mods` directory marketplace, so upgrades bring new versions with nothing to install. `ls` lists them after your own mods, with `bundled` and their path as the source. Your mod with the same plugin name overrides the bundled one (so a linked checkout loads instead), never both. To turn them all off, set `bundled-mods: false` in the root `config.yml`.

A mod's hooks run in every workspace, outside the workspace guard, so `install`, `update`, and `rm` refuse to run under Claude: when `CLAUDECODE` is set, or a `claude` process is above them. This includes `!` commands typed in Claude, so run them outside Claude, such as the workspace's terminal pane. The guard also blocks them in a workspace Claude. `ls` works from anywhere.

## Agent

Workspaces run Claude Code (`claude`), the only value for the `agent` key in the root `config.yml` and of `--agent` on `overbridge start` and `overbridge new`. When `start` has no `--agent`, `agent-rules` in the root `config.yml` picks a new workspace's agent from its work item (`priority`, `labels` or `parent`).

### Approvals

`agent.approvals` sets which changes a workspace agent needs approved before they land. On, it submits them with `overbridge propose`. Off, it edits directly and `propose add` refuses that kind.

| Key | Covers | Default |
| --- | ------ | ------- |
| `agent-files` | `CLAUDE.md`, `AGENTS.md`, skills, `.claude/`, rules | `false` |
| `readmes` | `README`, `CHANGELOG` | `false` |
| `docs` | prose under `docs/`, doc-site pages, other `.md`, `.mdx`, `.rst`, `.adoc` | `false` |
| `comments` | comments in code files, including ones under `docs/` or `.claude/` | `true` |

```yaml
defaults:
  agent:
    approvals:
      docs: true
```

Set it in the root `config.yml` only (`defaults`, `owners.<owner>` or `repos.<name>`); a repo's `overbridge.yml` cannot. A multi-repo workspace needs approval for whatever any repo requires. Generated `CLAUDE.md` has an "Approvals" section and `overbridge ship prepare` prints `"approvals"`. Changes apply from the next launch.

Where comments need approval, agents add none while working. Before shipping, the `propose-changes` skill's comments mode lists the few worthwhile comments (max three per file) and submits them with `overbridge propose add-comments`. Approved comments are an uncommitted edit. `ship-pr` runs it before the review panel (its step 4a) and commits them as their own commit. `loop-item` (stop-before-PR mode), `pickup` and `merge-main` run it too. The `comment_recommend_table` and `comment_recommend_apply` tools (no CLI subcommand) refuse where comments need no approval.

**Local review.** Where `agent.local-review` asks for one, the agent marks finished work instead of shipping it: `overbridge local-review ready --summary "<one line>"`, then `local-review risk --file <path> [--lines a-b] --why "<one line>" [--repo r]` for each of the riskiest chunks. `local-review status [--ws w]` says whether the Local review tab lists the workspace and, if not, why, and `local-review clear` takes the mark back. A workspace whose agent has been at rest for `watch.local-review-idle-minutes` (root `config.yml`, default 30) while it waits, and whose tab you are not on, is iceboxed; Enter in the Local review tab thaws it.

### Propose changes

`overbridge propose` is the approval gate for changes the user must accept; in a workspace, the kinds [Approvals](#approvals) turns on. In a workspace, code is not proposed: `propose add` classifies the diff (`crates/ob-propose/src/classify.rs`: `rules`, `docs`, `markdown`, `comments`, else `code`) and refuses code. A diff mixing comments into code changes is code.

Any agent can propose anywhere, since the user approves each change. Outside a workspace's folders (a dotfile, another repo, a plain folder; `--dir` names the folder) all changes are proposals (kind `other`). With no workspace, proposals are kept under the orchestration tab's name or `adhoc`, shown in a floating pane or by `overbridge propose-ui --ws <key>`.

| Command (tool) | Does |
| -------------- | ---- |
| `propose add --why <reason> --diff <unified diff> [--applied]` (`propose_add`) | submit one file's change; `--applied` says it is already in the tree (approve keeps it, deny reverts it) |
| `propose add-comments <proposals.json>` (`propose_add_comments`) | the comments mode's proposals file, one proposal per comment |
| `propose reply <thread-id> --body <text> --why <reason>` (`propose_reply`) | propose a reply to a review thread of a claimed PR; approving posts it under your login, and editing it keeps it pending |
| `propose update <id> --diff <diff>` (`propose_update`) | send the revision the user asked for |
| `propose review [--timeout-seconds n]` (`propose_review`) | open the review and wait; returns `{done, approved, denied, changed, edited, pending, commit}` |
| `propose status` / `propose clear` | the same result without waiting; forget decided proposals |
| `propose withdraw <id>` (`propose_withdraw`) | remove one open proposal without touching any file; refused once decided or already applied |

`review` replaces the tab's diff column with the review pane (a floating pane when the tab has no diff column). It steps through proposals singly, showing position ("2 of 5"), the agent's reason and the diff:

- `y` approves: the diff is applied with `git apply`; a change the file already holds is approved as it is.
- `n` denies.
- `c` takes free text returned to the agent as the revision recommendation (put in the workspace's inbox when no `review` call is waiting).
- `e` applies the change and opens `$OVERBRIDGE_IDE`, `$VISUAL` or `$EDITOR` at it, taking the saved file as the accepted version.

The call returns once all are decided or the user asks for a change; `propose update` then re-presents the revised proposal. When the review closes, the column goes back to the diff pane. `commit` lists the files to commit per repo. State is `<meta>/propose/<ws>.json`. The `propose-changes` skill runs it, and `ship-pr` runs that skill at its step 4a.

A nudge backs the rule up (`crates/ob-comments`, `crates/ob-hook/src/approvals.rs`). An `Edit`, `Write` or `MultiEdit` that changes a file of a kind that needs approval, or adds comment lines where comments do, triggers an `additionalContext` reminder after the call, once per file per turn. It never blocks. Generated files, licence headers, shebangs and lint pragmas are exempt, and a comment-like line inside a string can trigger it. Scaffold writes the kinds to `<meta>/agent/<ws>.approvals`, which the hook reads.

Where comments need approval, the `comment_recommend_table` tool reads proposed comments from a JSON file (`[{file, line, text, why}]`), keeps at most three per file and returns a numbered table. `comment_recommend_apply` inserts the rows you pick (or all) above their lines. Both refuse where comments need no approval.

## Install

overbridge needs Claude Code, `git`, `gh` and `tmux` on PATH.

Pane icons are [Nerd Font](https://www.nerdfonts.com) Material Design glyphs, so use a Nerd Font in the terminal. A Mono variant, such as FiraCode Nerd Font Mono, keeps each glyph one column wide.

### Release binaries

Each [release](https://github.com/DavidDudson/overbridge/releases) attaches `overbridge-vX.Y.Z-<target>.tar.gz` for `x86_64-linux`, `aarch64-linux` and `aarch64-darwin`, with a `.sha256` file each.

1. Unpack it and keep its folder whole: `ob`, `obd` and `ob-hook` sit beside `share/overbridge`, which holds the plugins and the bundled mods every workspace Claude loads, so a binary copied out of the folder loads none.
2. Link `ob` as `overbridge` (the name the rest of this manual and the generated hooks use) from a `PATH` folder. The link is followed to the archive's folder, so each binary finds the others and `share/overbridge`.
3. Set `OVERBRIDGE_SELF=overbridge` in your shell profile.

Verify an archive's build provenance attestation: `gh attestation verify <archive> --repo DavidDudson/overbridge`.

### Upgrade and migrate

```sh
overbridge upgrade [<version>]   # update this install, then run the new binary's migrate
overbridge migrate [--dry-run]   # apply what is pending; --dry-run lists it
```

`upgrade` updates the install it runs from:

- **Release archive:** it downloads the release, checks its `.sha256` and swaps `ob`, `obd`, `ob-hook` and `share/overbridge` in the archive's folder. It needs `curl` and `tar`.
- **Homebrew:** it runs `brew upgrade overbridge`. Homebrew installs only the latest release.
- **Nix:** it changes nothing and prints what to run. Run `overbridge migrate` after the rebuild.
- **A source build:** it changes nothing. Update it the way you built it, then run `overbridge migrate`.

It then points Claude's plugin marketplace at the new plugins and installs or updates them, runs `migrate` (only `--dry-run` under Claude), then `mods ls` and a check of the root `config.yml`. Unless run under Claude, it also moves each dead or not newer user mod that shadows a bundled mod into the mods folder's `.shadowed`. Restart running Claude sessions.

`migrate` applies, in order, each change to your config and state that a newer release needs, and records it in `<root>/.overbridge/migrations.json`, so it runs once. A migration that fails changes nothing and names its guide. A step you must do by hand is printed with its guide. Under Claude only `--dry-run` runs. A downgrade undoes no migration.

### Version

The app version is defined only in `[workspace.package] version` in the root `Cargo.toml`. All crates, GUI included, inherit it (`version.workspace = true`); `overbridge --version`, `obd --version`, the Nix package names and the plugin files all follow it. The plugin manifests have no `version`, so Claude versions plugins by git commit. The protocol, action and export schema versions, and the bundled mods' own versions, are independent. `just version-check` (a step of the CI job `rust / static`) fails when a crate, `Cargo.lock`, `flake.nix` or a plugin JSON disagrees with the source. Given built binaries (`just version-check result/bin/ob`), it also fails when one reports another version or sits in a store path naming `0.0.0`.

### Nix

`packages.<system>.default` installs the Rust `ob`, `obd` and `ob-hook` binaries and an `overbridge` wrapper of `ob` (it sets `OVERBRIDGE_SELF=overbridge`) in one bin folder, so they find each other on `PATH`.

### Releases

Versions are CalVer, `YYYY.M.PATCH`: PATCH counts up within a month and restarts at 0 in the next. There are three channels:

| Channel | Released by | Breaking changes | Published as |
| --- | --- | --- | --- |
| main | every merge | off | nothing |
| nightly | the daily schedule, when `main` has moved | on | a GitHub prerelease, `vYYYY.M.PATCH-nightly.YYYYMMDD` |
| stable | a merge holding a compatible `fix:` or `perf:`, or a manual run of the release workflow | off | a GitHub release, the Homebrew formula and the docs site |

A breaking change keeps its `!` and ships behind `next_major()`, so only nightly builds and `OVERBRIDGE_NEXT=1` see it. Removing the gate makes it stable.

The release workflow writes the version into `Cargo.toml` and `Cargo.lock` on a commit that only the tag holds, so `main` stays at `0.1.0-dev`. A release attaches `overbridge-vX.Y.Z-<target>.tar.gz` (`ob`, `obd`, `ob-hook` and `share/overbridge`; `x86_64-linux`, `aarch64-linux`, `aarch64-darwin`) with a `.sha256` file each. The release publishes with the Linux assets; the `release-mac` workflow, started at the tag, attaches the `aarch64-darwin` ones when a macOS runner has built them. If it fails, rerun it with `gh workflow run release-mac.yml --ref <tag>`. Its `tap` job then commits the formula to `DavidDudson/homebrew-tap` with the `HOMEBREW_TAP_TOKEN` secret (a fine-grained token with contents write on that repo only); without the secret it skips.

## Platforms

Linux (x86_64, aarch64) and macOS (Apple silicon; the flake builds `aarch64-darwin`). Process lookups use `/proc` where it exists and `ps` elsewhere (`crates/ob-proc`); the browser opener is `open` on macOS and `xdg-open` elsewhere. CI runs the checks on Linux, and builds and tests `aarch64-darwin` nightly. The default macOS filesystem ignores case and the guard's path checks do not: treat the guard as a guardrail there too, not a sandbox.

## Environment

| var          | default        | purpose                                    |
| ------------ | -------------- | ------------------------------------------ |
| `OVERBRIDGE_ROOT`    | `~/workspaces` | workspaces root                            |
| `OVERBRIDGE_NAME`    | –              | binds the process to a workspace (Claude)  |
| `OVERBRIDGE_SESSION` | `workspaces`   | session name (tmux)                        |
| `OVERBRIDGE_SELF`    | the running binary | how generated hooks/layouts invoke `overbridge` |
| `OVERBRIDGE_PACKAGE` | the running build's own package | a package folder to use instead (the one holding `.claude-plugin/marketplace.json`), such as a checkout. A value ending in `share/overbridge` is ignored when the running build has its own package, so an upgrade never keeps the old one |
| `OVERBRIDGE_NO_READ_NUDGE`, `OVERBRIDGE_NO_CD_NUDGE`, `OVERBRIDGE_NO_REPL_CHAIN_NUDGE`, `OVERBRIDGE_NO_POLL_NUDGE`, `OVERBRIDGE_NO_MISSING_HINT` | – | turn off the hook's advice on partial file reads, redundant `cd`, many Bash calls in one REPL script, repeated or large `Poll`, and missing files |
| `OVERBRIDGE_LSP_NUDGE` | – | turns on advice to use the language server (opted-in workspaces); `OVERBRIDGE_NO_LSP_NUDGE` overrides it, and `OVERBRIDGE_NO_LSP_REFUSE` turns off the refusal of a first whole read of a long Rust or TypeScript file |
| `OVERBRIDGE_NO_TASK_HOLD` | – | do not hold an agent's turn end while tasks are open |
| `OVERBRIDGE_GUI_BIN` | `ob-gui` beside an absolute `OVERBRIDGE_SELF`, else on `PATH` | the program `overbridge gui` opens, once `[gui] enabled = true` in `repos.toml` |

## Limits

The guard is a guardrail, not a sandbox: it pattern-checks Bash (paths into other workspaces, branch-changing git commands), so an obfuscated command can get past it. The patterns read the command without its data (`crates/ob-shellview`): heredoc bodies fed to `cat`, `python3 -` or `git commit -F -`, the values of `-m`/`--body`/`--title`, and `echo` strings are not commands or paths, and a relative path resolves after the `cd` before it. A heredoc fed to a shell, one with no terminator and a command substitution inside a message stay visible. gh aliases (`gh co`) and custom `gh stack alias` names are not recognised.

### Sandbox (observe mode)

An audit of agent access is on by default; `mode: off` in the root `config.yml` stops it. Nothing is blocked or prompted: accesses the policy would prompt for or refuse are recorded as `would-prompt` or `would-block` under `<meta>/sandbox/<workspace>.jsonl`.

```yaml
sandbox:
  mode: observe          # observe (default) or off
  web-ports: ["47821", "3000-3999"]   # the only localhost ports that pass
  allow-exec: [overbridge, git, rg]   # programs that run without a prompt
  allow-paths: ["~/.cache/nix"]       # besides the workspace and its scratch folder
  log-allowed: false
  rules:                 # first match wins; `mode: off` leaves a rule out
    - { id: gh-api, kind: net, match: ["api.github.com"], action: allow }
```

A rule's `kind` is `net`, `localhost`, `fs`, `exec` or `tool`; its `action` is `allow`, `prompt` or `block`. Events keep the workspace, agent, tool, the target (host, path, program or tool name) and the rule, never an argument or a command line. `overbridge sandbox` prints the `summary` (default), the latest `events` or `suggest` (allow rules for the most frequent would-prompt targets, for `guard propose`); each takes `--ws`, `--kind`, `--hours` and `--json`. `--limit <n>` caps `events` (default 50), and `--min <n>` sets how often a target must recur for `suggest` (default 3). The section is root-only, like `guard` and `request`.

## overbridge.yml

Per-repo rules go in `overbridge.yml` at the repo root. A missing file means defaults; the [root `config.yml`](#root-configyml) can add to or override it without a commit to the repo. Editors can use [`overbridge.schema.json`](../overbridge.schema.json) for completion.

```yaml
version: 1
project-management:
  name: github        # github | jira
  project: owner/repo # GitHub: owner/repo or project number; Jira: project key
  # url: https://example.atlassian.net   # optional provider base URL
  # tech-debt: 42                        # optional: parent item for tech-debt items, or label:tech-debt
apps: []              # launch/teardown commands, see below
commands:             # all optional; skills run these to check a change
  lint: pnpm lint
  typecheck: pnpm typecheck
  test: pnpm test
  build: pnpm build
  format: pnpm format
shell: nix develop --command   # dev shell prefix, see below; or { enter, env, key }
review:
  personas: [security, structure]      # optional; default is auto-select by diff signals
  exclude: [performance]               # skipped after selection
  local-dir: .overbridge/personas      # repo-local personas (this is the default)
  ship-pr: true                        # ship-pr runs mob-review before pushing and opening the PR (this is the default)
  coderabbit: { enabled: auto }        # the CodeRabbit CLI as a panel reviewer; see review.coderabbit.* below
ide: vscode           # vscode | zed | webstorm | none; or { name, link, github }
```

`overbridge config check [path]` validates a repo's file with the root `config.yml`, or the root `config.yml` alone if given its path. Unknown keys get a suggestion. `overbridge config show [path]` prints the resolved config as JSON and names its source files on stderr.

The `mux:` section (root `config.yml` only, read when a sidebar starts; reference: `docs/config-sections-reference.md`) has one key, `hidden-poll` (30s): how often hidden-tab sidebars gather and draw; the focused tab polls every tick. `0s` polls every tick on every tab.

The `stack:` section (root `config.yml` default, a repo's `overbridge.yml` or `repos.<name>` overrides; reference: `docs/config-sections-reference.md`) sets how stacks are built: `style` (`gh-stack`, `branch`, `none`), `max-depth` (4; 0 is unlimited), `on-depth` (`squash` or `refuse`), `intensity` (`off`, `low`, `medium`, `high`) and `thresholds` (`single-pr-lines`, `target-lines`, `min-lines`, `max-lines`, `max-files`, `siblings`), each replacing one number of the intensity preset.

`overbridge config get <key> [path]` prints one resolved value (`commands.test`, `review.local-dir`) and exits non-zero when it is unset.

`overbridge config set <key> <value> [--repo name]` writes one value to the root `config.yml`, such as `overbridge config set defaults.ide zed`. With `--repo web` the key goes under `repos.web`.

- A number, `true`, `false`, `null`, or a `[a, b]` or `{k: v}` flow collection keeps its type. Quote a value (`'"5"'`) to store it as a string. Any other value is stored as the string you typed.
- Put `--` before a value that starts with `-`.
- Comments and layout stay as they were.
- It refuses a key that `config.schema.json` or `overbridge.schema.json` does not describe, and checks the whole file before it writes, so a bad value leaves the file unchanged.
- It refuses to run from a Claude session in a workspace or an orchestration tab, because the root config holds the guard and the hooks.
- It edits block mappings only. Change a key inside a flow mapping (`{ ide: zed }`) or a list by hand.

### Dev shells

A repo's `shell` key sets how to enter its dev shell. `overbridge shell <repo> [--ws name] [--dir path] -- <cmd>` runs `cmd` in it from anywhere in the workspace (in the current directory when that is inside the repo, else its root), and exits with the command's code. With no `shell`, the command runs as is, so the wrapper is always safe. If the shell's program is not on PATH (`nix` on a machine without Nix, say), the command runs as is with a warning; put the repo's tools on PATH another way.

- **Prefix only** (`shell: nix develop --command`): each call runs `<prefix> <cmd>` from the repo, then moves to the wanted directory.
- **With `env` and `key`**: overbridge runs `env` once, keeps the variables that differ from its own, and stores them under `$XDG_CACHE_HOME/overbridge/shell/`, keyed on the worktree, the config and the contents of the `key` files. Later calls run directly with that env, skipping shell start-up until a key file changes.

Where it applies:

- **One repo in the workspace**: the agent starts inside the shell, with the workspace root as its directory.
- **Several repos**: the agent starts plain, and the generated workspace `CLAUDE.md` tells it to use `overbridge shell` and `overbridge check`. The skills run `commands.format` and installs through `overbridge shell`, and lint, typecheck, test, and build through `overbridge check`. The top panel's terminal button opens your `$SHELL` in the first repo's shell.
- Adding a second repo to a workspace whose agent is already inside the first repo's shell warns that the first env leaks into the agent. The add proceeds; `overbridge shell` still gives the second repo its own.

### Check queue

`overbridge check [repo] [--ws name] [--dir path] [--timeout-seconds n] [--force] [--fresh] -- <cmd>` runs a heavy command (lint, typecheck,
test, build) in queue order across every workspace. Several run at once if CPU and load allow. The skills send the repo's `commands.lint`,
`typecheck`, `test`, and `build` through it. Default repo: the current directory's, then the
workspace's only one.

**Repeat runs.** A command that passed on identical content (HEAD plus all changes, including untracked files) is not
rerun: `overbridge check` prints that and exits 0, with no queue wait. Any tree change, or `--force`, runs it. Passes live
in `.overbridge/check-passes.json`, keyed by repo and exact command.

- A command that names a git ref (`--changed origin/main`, `--base=origin/main`, which the scope rules require) is stamped with the tree and each ref's commit. So a git hook rerunning it after a pass is skipped, and a fetch that moves the ref reruns it (`check-queue.reuse-ref-checks: false` turns this off).
- A ref that does not resolve, or a flag with no ref, gives no reuse.
- A command that reads anything else outside the tree (the network) can pass, then fail, on the same tree, so pass `--force` for it.

**Repeat failures.** A command that failed on identical content is not rerun either: `overbridge check` prints
`unchanged since last run`, the failure's age and that run's last 40 printed lines, and exits with the same code, with no queue wait.

- Reruns: any tree change (or, with `check-inputs`, a change to files its globs match), `--fresh` (`--force` skips both
caches), or a failure older than `checkq.cache.failure-max-age` (10 minutes; `test-failure-max-age`, 2 minutes, for a test command, which can flake on an unchanged tree). Ignored files and the environment are not in the stamp, so installs and returning services go unnoticed.
- `--fresh` only applies to a plain `check -- <cmd>`. A pass clears the entry.
- Only a command that exited 1 or 2 is kept: not a queue give-up (75), a time limit (124), a stall or
kill (137), or a signal. A failure whose output names a network error (`checkq.cache.network-failure-patterns`) is not replayed.
- Output is read, and passed through unchanged, only when it is neither a terminal nor a file, so a terminal run
replays no tail (the failure is still cached).
- Failures live in `.overbridge/check-failures.json` (0600, as the tail is the
command's own output), keyed like passes, so a command naming a git ref replays only while the ref is unchanged (`check-queue.reuse-ref-checks: false` turns that reuse off).

Every failed check ends with `overbridge check failed [<kind>]`, which `history --by failures` shows as `check <kind>` instead of `other`.
The kind is `test`, `lint`, `typecheck`, `build` or `other` from the command's words, `queue` (75), `timeout` (124) or `killed` (137, a signal); a replay adds
` unchanged` to the kind.

**Inputs.** For a command reading few paths (`bun install`, a content import), list them under `check-inputs` in
`overbridge.yml`, keyed by the command as given to `overbridge check`:

```yaml
check-inputs:
  "bun install": [package.json, bun.lock]
```

Its pass is then keyed on the content of files those globs match (repo-relative; tracked and untracked, not ignored), not
the whole tree, so edits elsewhere don't rerun it. A change to a matched file or to the globs, `--force`, or a failed run on changed inputs reruns
it. Globs that match nothing turn reuse off, with a note. A pass is kept per worktree, so `check-inputs` gives up reuse across workspaces on the same tree. A leading `!` excludes: list every exclusion in one `!{a,b/**}` glob, since each glob adds what it matches. The globs must cover everything the command
reads: a command whose result lives in ignored files (`node_modules`) is reused while its inputs are unchanged even if those files were
deleted, so `--force` it then. Prefer Nx caching where the repo uses Nx.

**Scope.** CI runs the full suite, so checks run only what the branch changed. `overbridge check` refuses (exit 1):

- `nx run-many` with no `-p`/`--projects`, with more than `max-projects` of them, or with a `*` or `tag:` pattern
- `nx affected --all`
- a `test` or `test:unit` target (nx target or package script), or a vitest or jest run, with
no `--changed`, `--related`, narrow `--include` glob, or spec file or folder path
- `--skip-nx-cache` or `NX_SKIP_NX_CACHE`
- `cargo test`, `cargo nextest` or `cargo clippy` with `--workspace` or `--all`; scope with `-p <package>`
- a `just` recipe named in `full-suite-recipes`

The commands `check --changed` runs itself are not held to these two, so a change that reaches every package still runs.

The scope check reads through env
prefixes, `sh -c`/`bash -c`, `npx`, `pnpm exec`, `pnpm dlx`, `pnpm nx`, `timeout` and `nice`. The guard and `overbridge check` refuse `npx`, `bunx`, `pnpx`, `pnpm dlx`, `yarn dlx`, `bun x` and `npm exec`: an agent that thinks it needs one must ask the user. The refusal names the
rule and a scoped form: `nx affected -t <target> --base=origin/<base>`, `vitest run --changed origin/<base>`, or the
refused test command with `--changed origin/<base>` or spec paths added. A narrow `--include` glob names a file stem with no
wildcard (`**/a.spec.ts`, `**/{a,b}.spec.ts`) or a literal folder path two levels deep (`libs/app/**`). Every `--include`
must be narrow; `**/*.spec.ts`, `src/**/*.spec.ts` and `!` globs are not. The parse is best effort, not a sandbox.

`check-scope` in the root `config.yml` (under `defaults`, `owners.<owner>` or `repos.<name>`) tunes it. A repo's own
`overbridge.yml` can't set it, so a branch can't loosen it:

```yaml
defaults:
  check-scope:
    mode: enforce      # enforce (default) refuses; warn prints the message and runs the command; off skips the check
    max-projects: 5    # nx run-many -p lists longer than this count as unscoped
    full-suite-recipes: []    # just recipes that run everything, e.g. [test-all]; default none
```

1. **Queue.** Each call writes a ticket in `.overbridge/check-queue/`. Tickets start by priority class (see
   **Priority** below), then queue order: a ticket waits until every live-process ticket ahead has started. Waiters remove dead-process tickets and kill any command they left running, looking up all owners with one `ps` per poll.
2. **Load.** With nothing running, the first ticket starts at once, whatever the load: load from outside
   the queue (agents, panes, dev servers) can stay over the limit for hours, and an idle queue only adds
   waiting. Beside a running check, the next starts once CPU use over the last second is
   below `max-cpu-percent` and the 1-minute load average is under `max-load-percent` of the cores. The load
   average also counts threads waiting on disk and locks, so a busy Mac shows about twice the CPU use; it
   is only a backstop. Neither measure shows new runs immediately, so each run started in the last minute counts
   as up to one extra busy core. `max-parallel` caps how many run at once in each lane
   (heavy and light); `max-parallel: 1` runs one of each at a time.
3. **Run.** The command runs in the repo's dev shell, as with `overbridge shell`, in its own process group. A
   command started inside a held run, such as a git hook, runs straight away instead of queueing behind its parent.
4. **Stop.** The command is killed (TERM, then KILL after 10 seconds) when it runs past `timeout-seconds` (exit 124),
   or when its process group uses no CPU for `stall-seconds` (exit 137). A call unable to start within `wait-seconds`
   gives up with exit 75. Otherwise it exits with the command's code. Each run's history record splits its
   wait by what held it back (`waitsMs`: `heavy` slot, `headOfLine` behind a waiting heavy check, `parallel`, `memory` floor,
   `queue` order, `load`, `cpu`), which `overbridge history --by queue` and the Perf tab sum by hour. `headMs` splits the `queue`
   order part by what held the first unstarted check ahead, which `history --by queue` shows.
5. **Wake.** An agent never waits on a busy queue. Its check waits at most `check-wake.agent-wait-seconds` (30), then
   keeps its place as a detached run and exits 75, and the agent ends its turn. `check --changed` queues its remaining
   steps the same way and lists them as `queued`. When all the call's checks end, the watch tick puts the
   results in the agent's inbox, each output in a file under the workspace's scratch folder. An agent that rests
   `check-wake.icebox-after-minutes` (10) with only queued checks is iceboxed, keeping its unsaved work and checks,
   and is thawed with the results. `check-wake: false` turns this off.
6. **Quick checks.** A check whose own passing runs took under `skip-queue-seconds` (median of its last runs,
   default 10) starts at once, past the queue and the CPU and load gates. It needs at least 3 passing runs of the exact
   command: a failed run is not timed, and a command never borrows the time of others in its group. A heavy check
   (below) starts at once too, even while the heavy slot is full, when every kept run was under both
   `skip-queue-seconds` and the root's `heavy-skip-queue-seconds`, its recorded memory peak fits above
   `heavy-memory-floor-mb`, and no more than `heavy-max-parallel` heavy checks are running. A heavy run that does
   not pass and runs past that limit is kept as a run time, so the command queues again.
7. **Heavy checks.** A compile or whole-suite command (`ng`, `ngc`, `nx run`/`run-many`/`affected`, `tsc`, bundlers, test runners, a `cargo` command that compiles or tests, a `just` recipe, a `build` or `test` script) is marked heavy in its ticket; `nx graph`/`show`, `--version`, `cargo fmt`/`metadata`/`tree`/`update` and the like, `just --list` and formatting recipes (name holds `fmt` or `format`) are light. At most `check-queue.heavy-max-parallel` (default 1) heavy checks run at once across every workspace. A heavy check runs with `heavy-threads` workers (default 1) and `NODE_OPTIONS=--max-old-space-size=<heavy-memory-mb>` (default 4096) unless the caller already sets a heap size. With `heavy-max-parallel` above 1, a check also gets `CARGO_BUILD_JOBS` (which a shared `job-budget` jobserver replaces for a heavy cargo run), `NEXTEST_TEST_THREADS` and `RUST_TEST_THREADS` set to the cores divided by it, unless the caller already sets them or the thread cap that applies to the check is 0. At 1 or 0 they are left to cargo and the repo's own config.
   **Lanes.** Heavy and light checks queue in two lanes of the one queue. A light check (lint, a one-file test, `nx graph`) does not wait behind a heavy check waiting for a full heavy slot, so it cannot hold the head of the queue. `max-parallel` also counts per lane: heavy checks count only running heavy ones, light checks only running light ones. A light check passes a heavy one only while the heavy slot or the heavy lane is full, or its recorded peak does not fit in memory: once it can start, it holds its place and starts next. `overbridge history --by queue` shows the `headOfLine` share of the wait shrinking.
   **Builds one project at a time.** `overbridge check [repo] --graph-build <target> [-p a,b] [--only] [--affected [--base ref]]` reads the project graph (`nx graph --file`, one check), then runs `nx run <project>:<target>` for each project as its own check, dependencies first, stopping at the first failure. `-p` names the projects (their dependencies come first unless `--only`). `--affected` builds the projects `nx show projects --affected --base <ref> --with-target <target>` lists. A call with a configuration or another nx option (`web:build:production`, `--parallel`) is not rewritten as `--graph-build`: the guard suggests a plain check with the original arguments. Every step is queued, so other workspaces' checks run in between; steps already passed on this tree are skipped.
   **Assertion gate.** `overbridge check [repo] --assertions [--base ref]` (also run first by `--changed`) reads the diff since the branch left `--base` (default `origin/<default branch>`).
   - Fails on a test added or changed with no assertion (`expect`, `assert`, `t.is` and friends, or a name in `helpers`) and on a lowered or removed coverage threshold (`vitest`/`jest` config, `bunfig.toml`, `package.json`, `.nycrc`, `.c8rc`).
   - Warns on a skipped test, a strong matcher swapped for a weak one and fewer assertions in a file.
   - Test budget: a snapshot call or a new `.snap` file fails, an inline snapshot warns, a diff that adds over 60 test lines and over twice its source lines warns, and so does a test file that adds 8 or more mock lines and more mocks than assertions. Untracked source files count toward the ratio.
   - The scan is text-based (strings and comments are blanked first), not a parser, and also covers new files git does not track yet.
   - Root-only `check-assertions` (under `defaults`, `owners.<owner>` or `repos.<name>`) sets `mode` (`warn` default: prints and exits 0; `fail` exits 1 on a fail-level finding; `off`) and `helpers`.
   - A failure of the gate itself (no merge base, git error) fails the run only in `fail` mode.

   **Everything changed, one summary.** `overbridge check [repo] --changed [--base ref] [--targets lint,typecheck,test]` lists projects changed since `--base` (default `origin/<default branch>`; `nx show projects --affected`), then runs each target each changed project has as its own check (`nx run <project>:<target>`, with its own queue turn, time limit, pass cache and history record, so a timeout names the project; `nx show projects --withTarget`). A `test` target gets `--changed <base>` added.
   - `check-changed` in `overbridge.yml` sets `split` (default `true`; `false` is one `nx run-many` over all of them) and `test-args` (default `["--changed", "{base}"]`, for a runner that scopes another way).
   - Only the listed targets run (default lint, typecheck, test), so a CI-only job such as a cycle check never runs here.
   - A repo without `nx.json` runs each of its `commands.lint`, `commands.typecheck` and `commands.test` as its own check. In a Cargo repo, `typecheck` runs `cargo clippy {packages} --all-targets -- -D warnings` and `test` runs `cargo test {packages}`, and `check-changed.cargo` replaces the command of a target or adds one (`false` turns scoping off for that target, so `commands.<target>` runs as it is), with `{packages}` replaced by `-p` for each package holding a file changed since the merge base (untracked files included) and every package that depends on one. A changed file outside every package (lockfile, `justfile`, shared schemas) runs `commands.<target>`, or the command with `--workspace` when there is none; no change skips the target.
   - Every target runs to the end despite failures.
   - It prints a table (project:target, result, Nx cache hit or miss when Nx's output says, time, queue wait), the failures grouped by file with their first lines, and the exact `overbridge check` command that reruns only what failed. It exits non-zero if anything failed: 124 when a step hit the time limit, 137 when it was killed, else 1.
   - A refused step (scope, time limit) is a failed row with the refusal text, and the other targets still run.
   - Each step is a normal `overbridge check`, so the queue, `check-scope` and the time limit apply unchanged.
   - Per-target times are not in Nx's output, so an Nx run shows the whole run's time.

   **Pre-commit hook.** When something replaces the repo's pre-commit hook, an agent's commits skip it and the replacement runs once before the push: `overbridge check [repo] --pre-commit [--base ref] [--force]`. It covers every file the branch changed since `--base`, which defaults to the stack base, else `origin/<default branch>`. `ship-pr` runs it before its push, and the forwarded `pre-push` hook runs it before every agent push, including pushes from `merge-main`, `pickup` or a watch task. A pass on the same commit and base, with a clean tree, is not rerun. The push stops when the tools fail or change files.

   overbridge replaces the hook only given something to run instead: `pre-commit.run` in `overbridge.yml` or a hook it recognises:
   - A hook that only runs lint-staged (12.5.0 or later, read from `node_modules`) becomes `lint-staged --diff={base}...HEAD`.
   - A hook the pre-commit framework wrote becomes `<INSTALL_PYTHON> -mpre_commit run --from-ref {base} --to-ref HEAD`, through the interpreter the hook names.

   Any other hook runs on every commit, and so does every hook when `pre-commit.skip` is `false`.

   When no claimed repo has a replaceable hook, the agent's git is untouched, so `pre-commit.skip: false` under the root `defaults` turns the whole feature off after a relaunch. Otherwise the agent's env sets `core.hooksPath` to `<meta>/tmp/<ws>/git-hooks` through `GIT_CONFIG_COUNT`, so no git config file changes. Each script there runs `overbridge git-hook --dir <folder> <name>`, which forwards the hook to the repo's own hooks folder: its `core.hooksPath`, such as husky's `.husky/_`, else `.git/hooks`. If the overbridge that wrote a script is gone, it runs the repo's hook itself. The folder holds the client-side hooks husky installs, so an agent's git does not run a repo's `reference-transaction` or `post-index-change` hook. `commit-msg` and every other hook still run, and a commit from your terminal or editor runs every hook. While this is on, a hook installer that writes to `git rev-parse --git-path hooks` (`lefthook install`, `simple-git-hooks`) writes into the agent's folder, and `pre-commit install` refuses. CI runs as before. `ship prepare` reports the command as `preCommit`.
8. **One command.** A check is one command. `overbridge check` refuses a `sh -c` script that chains several with `;`,
   `&&`, `||`, `&` or a newline (quotes, `$(...)`, backticks, `[[ ]]` and comments do not count). Queue each as
   its own check, with `--dir <path>` (relative to the repo's worktree) instead of a `cd`. Never pipe or wrap a check (`set -o pipefail`, `bash -c`, `| tail`: the guard refuses them). Use `--quiet` (one line on a pass, the last 40 lines of a failure), `--tail <n>` (only the last `n` lines) or `--grep <regex>` (only the matching lines); the exit code is always the command's (flags go before `--`: `overbridge check --quiet -- vitest run a.ts`). A bare
   program found in one of `bin-dirs` (`node_modules/.bin` by default), such as `nx`, `vitest`, `eslint` or `tsc`,
   runs from the nearest one between the current directory and the repo root, as `npx` picks it, ahead of the dev
   shell's PATH. `bin-dirs: []` leaves every program to PATH.

`timeout-seconds` (default 120) is a hard limit: only the root `config.yml` sets it (a repo file's value is ignored, and
`overbridge config check` warns about it), and `--timeout-seconds` can only lower it for one run. A run killed at the limit is told to split into smaller checks and that it is not a pass (exit 124, nothing verified).

Each command's limit comes from the root `config.yml` (`crates/ob-checkq/src/timeout.rs`):

1. A `timeout-rules` entry (`{ match, seconds }`; the command contains `match`, first match wins, not capped).
2. Else `timeout-seconds`, or `heavy-timeout-seconds` (default 360) for a heavy command. Then a command that has passed before gets at least `timeout-headroom` (default 2) times its usual run time, up to `max-timeout-seconds` (default 480).

When the limit is not the plain default, the check prints it and its source, and each check record keeps it (`limitS`). The Perf tab's `timeouts` view (`v`) shows, per repo and command, how many runs hit the limit, stalled or gave up waiting for a turn, their limit, the slowest passing run, and the rule that would fit. The tab sidebar shows each running command, how long
it has run, and who is waiting, under a count of running and queued checks.

**Priority.** Each workspace has a class, and checks start by class, then by queue time. The root `config.yml`
lists the classes, highest first, under `priority-classes`; every repo shares one queue, so the list lives only
there. With none set, the classes are `high`, `normal` (the default), and `low`. A claim's class comes from the first
`check-queue.priority-rules` entry whose regexes all match, else from `check-queue.priority`, else the default
class. A rule can set `branch` (the claimed branch), `item` (its work item id), `type` (the item's type, such as
Jira's `Story`) and `label` (any one of its labels). A claim reads its item's type and labels from the `@work`
list, which the server holds, so a `type` or `label` rule matches only an item that list has read, and none with the server off. An older overbridge rejects
`type` and `label` as unknown keys, so update every install that reads the config before adding one. A multi-repo workspace takes its repos' highest
class; each check it queues records that class and its rank. For example:

```yaml
priority-classes:
  - { name: feature, icon: "󰑣" }
  - { name: overbridge, icon: "󰘘" }
  - { name: tip, icon: "󰌵" }
  - { name: tech-debt, icon: "󰃢" }
defaults:
  check-queue:
    priority-rules:
      - { priority: feature, type: "^Story$" }
      - { priority: tip, item: "^TIP-" }
      - { priority: tech-debt, label: "^tech-debt$" }
      - { priority: tech-debt, branch: "^chore/" }
repos:
  overbridge:
    check-queue: { priority: overbridge }
```

Each sidebar workspace card shows its class icon under the agent glyph.

The `@work` list (and `overbridge worklist show`) uses the same classes as its second ranking layer: among ready
items with the same Jira priority, a higher class comes first. The list opens in this ranked order; `s`, `<`/`>` and `S`
sort it by another column (see Sorting Perf tables and the Work list). An item takes the highest class any of its repos'
rules give it. It has no branch until it starts, so `branch` rules never match it.

**CPU priority.** Every 20 seconds the server sets nice values so that, on a busy CPU, the machine is shared in this
order:

| Tier | Processes | Nice |
| --- | --- | --- |
| Everything else | whatever overbridge does not run, such as a browser | 0, never changed |
| Interface | the GUI, tmux, the sidebars and other `overbridge` panes | 1 |
| Daemon | the server and its terminal holders | 2 |
| Orchestrator | an agent outside every workspace, and what it starts | 3 |
| Workspace agents | each workspace's agent | by class: 4, 8, 12, ... |
| Workspace subprocesses | everything else in the workspace: checks, builds, language servers, apps, MCP servers, hooks | the agent's + 2 |

The class sets how much CPU a workspace gets. A class with `nice` set gives its agent that value. Otherwise the
first class gets 4, the second 8, the third 12, and so on up to 19. A higher class's subprocesses come before a lower
class's agent. On macOS a class with `background: true` also puts its processes in Darwin background, which runs them
on the efficiency cores and slows their disk I/O. The built-in `low` class does this. A process belongs to a workspace
when it started with `OVERBRIDGE_NAME` set to that workspace: its agent, the shells and checks the agent starts, and
its apps. Any process one of those starts belongs to the workspace too.

A process inherits the nice value of whatever starts it, and only root can lower one. So a shell in a tmux pane, or a
browser opened from the GUI, starts at that tier's value instead of 0, and keeps it until restarted, also after
`cpu-priority: false`.

On Linux, nice only orders processes in the same CPU cgroup. A desktop session and the user service manager usually
sit in separate ones, which then share the CPU by their cgroup weights.

Only root can lower a nice value. When a workspace's class goes up, its running processes keep the old nice, and the
sidebar card says `priority raised · restart to apply`. Darwin background is different: the pass takes it
off as soon as the class no longer sets it. `overbridge priority` shows the last pass, and
`overbridge priority apply` runs one now. Set `cpu-priority: false` in the root `config.yml` to stop the passes.
Turning it off takes processes out of Darwin background, but a nice value already set stays until the process
restarts.

On Linux each thread has its own nice value, so the pass renices every thread of each process.

```yaml
priority-classes:
  - { name: feature, icon: "󰑣", nice: 4 }
  - { name: tech-debt, icon: "󰃢", nice: 13, background: true }
```

While an older overbridge's queued check waits or runs, every process sorts by queue time alone, as the
older one does, so the two never wait on each other. Classes and moves apply again once it leaves the queue.

The Perf tab (`@perf`) shows the queue as its checks view, which `v` reaches after the procs view. It lists
running checks first, then waiting ones in start order. The sidebar Stats card shows the
count and one icon per check: 󰓦 running, then 󰔟 waiting. Keys:

- `j`/`k` select a check.
- `K`/`J` move a waiting one up or down, `T` moves it to the top
and `B` to the bottom.
- `d` then `y` kills the selected check, running or waiting: its `overbridge check` exits
with 143 and the run is recorded as killed.

Each row shows `est`, the median of the last 20 runs of exactly that command in the repo, and `eta`: when a waiting check should start, or how long a running one has left. The bottom border shows the expected queue-clear time. A waiting `overbridge check` prints its estimated start and run time too. A command never finished in the repo has no estimate (`?`), and nothing waiting behind it gets a start, clear or done time. Run times live in `.overbridge/check-estimates.json`, built from the last week of history the first time the view opens.

The next views are check runs, then bash calls, repl calls and tool calls (Claude Bash calls, REPL calls, or every tool call, newest first, with result, time and class; a Bash call shows its program and task; history never keeps a command, code or description, so any other tool shows its name). Check runs lists finished checks, newest
first, with each one's result, queue wait and run time, and totals in the bottom border.

- These four views look back an hour (calls) or 24 hours (check runs) until `w` picks a window (1h, 24h, 7d, all), shared with the rest of the tab (at most the newest 500 are read).
- `/` filters them to problem rows, one kind at a time: slow (over a threshold), failed (a failed or denied call; any outcome but a pass for a check run), retried (the next call of the turn has the same pattern; the next run of the same command) and, for calls, large output (stdout plus stderr in characters).
- `t` steps the threshold of the slow filter (10s, 30s, 1m, 5m) or the large one (10k, 50k, 200k). The title shows the window, the filter and how many rows it keeps.
- The commands view takes `/` and `t` too (slow = its worst run, failed = any failure).

A move is saved in `.overbridge/check-queue/order.state` and lasts until the check leaves the
queue. A running check never moves. A low class can wait behind higher ones until `wait-seconds` runs
out; move it up if it must run.

### Keys and defaults

| key | default | meaning |
| --- | --- | --- |
| `version` | `1` | schema version; only `1` exists |
| `project-management.name` | none | `github` or `jira`. Without the block, item features are off |
| `project-management.project` | none | GitHub: `owner/repo` or a Projects v2 number (issues then come from the workspace's checked-out repo). Jira: the project key |
| `project-management.url` | none | Jira site, e.g. `https://example.atlassian.net`; needed for ticket links |
| `project-management.tech-debt` | none | where tech-debt items go: an item id (parent) or `label:<name>`; unset files them with no parent |
| `project-management.branch` | GitHub `{number}-{slug}`, Jira `feat/{id}-{slug}` | branch name template. Placeholders: `{id}` (`ENG-12`, `12`), `{number}` (`12`), `{slug}` (the title, at most 40 characters), `{type}` (see `branch-types`). Must use `{id}` or `{number}`. For GitHub, the number must start the name or follow `/` or `#`, and be followed by `-` or the end |
| `project-management.workspace` | GitHub `gh-{repo}-{number}`, Jira `{id}` | workspace name template. Placeholders: `{id}`, `{number}`, `{repo}`. Must use `{id}` or `{number}` |
| `project-management.branch-types` | none | the `{type}` for each item type: a Jira issue type or a GitHub label. The first of the item's types with an entry wins, ignoring case, then `default`, then `feat`. Type lookup needs the network, so it runs only when `branch` uses `{type}` |
| `project-management.issue-type` | `Task` | Jira issue type for new items |
| `project-management.worklist-project` | none | GitHub only: a Projects v2 board, `<owner>/<number>` (or a bare number for the repo's owner), such as `DavidDudson/2`. `@work` then lists that board's issues for the repo, assigned to you or not, not only yours. Needs `gh auth refresh -s project` |
| `project-management.worklist-statuses` | every Status but Done | With `worklist-project`: the board Status values to list, such as `[Backlog, Ready]` |
| `project-management.worklist-join` | `true` | `@work` joins a GitHub issue or PR naming a Jira key into that ticket's row. `false` keeps this repo's issues as their own rows and leaves its PRs unlinked |
| `project-management.worklist-jql` | `(sprint in openSprints() OR statusCategory = "In Progress")` | Jira only: JQL that narrows `@work` to some of your open tickets. `""` lists every open ticket. A switched Unassigned or All list drops the default and keeps one you set. Repos on the same project and filter share one read, so each ticket appears once and `n` asks which repo to start it in |
| `project-management.worklist-scope` | `assigned` | GitHub only: whose open issues `@work` lists. `assigned` is yours; `unassigned` is nobody's; `all` is every open issue. The GUI's Work screen switches between Mine, Unassigned and All and narrows to one repo; a switched list reads the repo's issues (also on Jira), not its `worklist-project` board |
| `board.columns` | none | GitHub Projects v2 only: maps a `Status` column name (any case) to `todo`, `in-progress`, `blocked` or `done`. Unlisted names fall back to common ones (done, in progress, blocked), then to labels. Needs `gh auth refresh -s read:project` |
| `loop.approve` | `ask` | `ask`: `loop-item` stops for you to approve its plan and scope. `auto`: it treats them as approved and carries on, for overnight runs; a scope `SPLIT` or `CLARIFY` still stops it. Settable in `overbridge.yml` and in the root `config.yml` under `defaults` (or per repo under `repos.<name>`) |
| `loop.pr` | `true` | `true`: it then implements, self-reviews and opens the PR. `false`: it stops after self-review with the work committed on the branch and no PR (same as `/loop-item <id> --no-pr`; `--pr` overrides it for one run) |
| `loop.plan` | `true` | `true`: `loop-item` runs the `plan` skill before plan mode: it asks the open design questions, gathers designs, contracts and baselines, and publishes a plan page. `false`: it goes straight to plan mode. |
| `sync.strategy` | `merge` | `merge` or `rebase`: how `sync-main` brings a branch up to date. A rebase keeps a backup branch; `merge-main` pushes it with `--force-with-lease` without asking only when every commit on the branch is yours and nothing on origin would be lost. Stacks always rebase. |
| `apps` | `[]` | launchable apps, see [Apps](#apps) |
| `browser.mode` | `manual` | `off` makes `overbridge browser open` refuse. `auto` is accepted and acts as `manual` |
| `browser.idle-close-minutes` | `10` | accepted, has no effect |
| `browser.profile` | `workspace` | `workspace` keeps one browser profile per workspace, `repo` one per repo |
| `commands.lint`, `typecheck`, `test`, `build`, `format` | none | shell commands for the skills' change checks; missing means the repo has none |
| `check-queue.max-load-percent` | `300` | beside a running check, start another only while the 1-minute load average is under this share of the cores (with none running, the first in line always starts); over 100 allows more load than cores. See [Check queue](#check-queue) |
| `check-queue.max-cpu-percent` | `75` | beside a running check, start another only while the CPU, measured over the last second, is less busy than this; over 100 turns the gate off |
| `check-queue.max-parallel` | none | max commands at once, per lane: heavy and light checks each count only their own running ones (see Heavy checks and lanes). Unset, the default, leaves the load and CPU gates as the only limit: they already stop a start the machine cannot take. Set it for a hard ceiling (with `heavy-max-parallel` heavy runs beside `max-parallel` light ones, the machine can run more than `max-parallel` at once) |
| `check-queue.timeout-seconds` | `120` | kill a queued run after this long; root `config.yml` only, and `--timeout-seconds` can only lower it |
| `check-queue.heavy-timeout-seconds` | `360` | a heavy check's time limit when longer than `timeout-seconds`; root `config.yml` only |
| `check-queue.timeout-rules` | none | list of `{ match, seconds }`: a command containing `match` gets `seconds` (first match wins, beats every other limit, not capped); root `config.yml` only |
| `check-queue.timeout-headroom` | `2` | a previously passed command may run this many times its median run time, up to `max-timeout-seconds`; `0` turns it off; root `config.yml` only |
| `check-queue.max-timeout-seconds` | `480` | cap of `heavy-timeout-seconds` and `timeout-headroom`; root `config.yml` only |
| `check-queue.stall-seconds` | `60` | kill a queued run once its processes have used no CPU for this long |
| `check-queue.wait-seconds` | `900` | give up (exit 75) when a run cannot start this long, due to the queue ahead, `max-parallel` or the load. Under an agent it is cut to the Bash call's limit less `timeout-seconds` and 30 s, but never below 30 s. A workspace's Claude gets that limit as `BASH_DEFAULT_TIMEOUT_MS` and `BASH_MAX_TIMEOUT_MS`: the longest check limit plus 60 s, at least 600 s. The guard refuses a check call that sets a shorter `timeout` |
| `check-queue.reuse-ref-checks` | `true` | a command that names a git ref (`--changed origin/main`, `--base=origin/main`) is reused like any pass while the tree and the commit each named ref resolves to are unchanged; `false` runs it every time |
| `check-queue.job-budget` | core count | the cargo build jobs all running heavy `cargo` and `just` checks share. Each run serves its own FIFO jobserver (`CARGO_MAKEFLAGS`) and moves it towards a fair share, so a lone check may use the whole budget and a killed run's share is free again. It bounds compiling only, not test threads; runs beyond the budget still get one job each, and a share moves only as cargo hands jobs back. Linux only; a caller that brings its own jobserver or job count (`CARGO_BUILD_JOBS`, `-j`, `--jobs`) keeps it; `0` turns it off; root `config.yml` only |
| `check-queue.sccache` | `false` | queued `cargo` and `just` checks compile through the `sccache` on their `PATH` (`RUSTC_WRAPPER`; `build.incremental` is not changed, so only dependencies are cached). The check starts the server, with no idle timeout, before its own cgroup scope when none answers on `SCCACHE_SERVER_UDS` or `SCCACHE_SERVER_PORT`; stop it with `sccache --stop-server`. The stall detector counts the server's CPU, so another check's compiles can hide a stall until the time limit. Skipped, running as without it, when `sccache` is missing or its server cannot be reached, or a rustc wrapper is set (environment or cargo config) or `CARGO_INCREMENTAL` is other than `0`. The server runs outside the check's scope with its own jobserver and the priority of the check that started it: `job-budget` does not bound its threads, a stopped check's compiles can run on, and no peak or usage is recorded for these runs. Linux only; root `config.yml` only |
| `check-queue.heavy-skip-queue-seconds` | `10` | a heavy check whose kept passing runs (at least 3) all took under this long skips the queue (see Quick checks); `0` queues every heavy check; root `config.yml` only |
| `check-queue.skip-queue-seconds` | `10` | a check whose last passing runs (at least 3) took under this long starts at once, skipping the queue and the CPU and load gates; `0` queues every check |
| `check-queue.bin-dirs` | `[node_modules/.bin]` | repo-relative folders searched for a bare program in a check, nearest the current directory first, before the dev shell's PATH; `[]` turns the lookup off |
| `check-queue.threads` | `2` | workers each check may use: `NX_PARALLEL`, `GOMAXPROCS` (esbuild), `NG_BUILD_MAX_WORKERS`, `VITEST_MAX_WORKERS`, `UV_THREADPOOL_SIZE`; also turns the nx daemon off and points `NX_CACHE_DIRECTORY` (unless already set) at one cache per repo shared by every workspace except review environments; `0` turns all of it off; root `config.yml` only |
| `check-queue.heavy-max-parallel` | `1` | at most this many *heavy* checks (nx, ng, ngc, tsc, bundlers, test runners, `cargo` builds and tests, `just` recipes, `build`/`test` scripts: `is_heavy` in `crates/ob-check/src/flow_heavy.rs`) at once, beside `max-parallel`; `0` leaves only `max-parallel`. A heavy check that has not started never holds a light one, and one that skips the queue (see Quick checks) may run one over this cap; root `config.yml` only |
| `check-queue.heavy-threads` | `1` | workers a heavy check may use in place of `threads` (`NX_PARALLEL`, `NG_BUILD_MAX_WORKERS`, `GOMAXPROCS`, ...); `0` uses `threads`; root `config.yml` only |
| `check-queue.heavy-memory-mb` | `4096` | `--max-old-space-size` for a heavy check (added to `NODE_OPTIONS` unless one is already set); `0` sets none; root `config.yml` only |
| `check-queue.heavy-memory-floor-mb` | `0` | beside a running check, hold a heavy check while `MemAvailable`, less the highest peak of its last passing runs and the peaks of heavy runs started within `checkq.queue.load-settle`, is under this many MB; light checks pass a heavy one held this way; a check with no recorded peak is not held, and an idle queue always starts one. Linux only; `0` is off; root `config.yml` only |
| `reclaim` | on | root `config.yml` only: a mapping `enabled` (`false` turns it off), `cpu-percent` (`80`, of all cores), `memory-percent` (`80`), `samples` (`3` passes, 20 s apart) and `grace-seconds` (`5`) and `machine` (the machine-wide loop: `enabled`, `dry-run`, `cpu-limit` `90`, `memory-percent` `92`, `memory-critical` `97`, `swap-rate` `500`, `psi-memory` `25`, `psi-cpu` `0`, `samples` `3`, `clear-samples` `4`, `cooldown-seconds` `60`, `sleep-max-seconds` `600`, `pause` `true`, `pause-die-seconds` `3600`, `min-share` `3`, `protect`; `machine: false` turns it off). See the Reclaim paragraph under Server |
| `check-queue.priority` | the default class | class of this repo's claims when no rule matches: a name from the root `priority-classes` |
| `check-queue.priority-rules` | none | list of `{ priority, branch?, item?, type?, label? }`; the first rule whose regexes all match the claim or work item sets the class, for the check queue and the `@work` list |
| `pre-commit.skip` | `true` | agent commits skip the repo's pre-commit hook when `pre-commit.run` or a recognised hook replaces it, and the agent's `pre-push` runs the replacement. `false` always runs the hook. Under the root `defaults` it turns the feature off. See **Pre-commit hook** under Check queue |
| `pr-artifacts` | `false` | `overbridge pr receipts` may publish a PR's evidence as a pull request artifact (GitHub public preview) |
| `pre-commit.run` | detected | one command that runs the hook's tools over the branch's changes. `{base}` is the branch's comparison ref. Detected: `lint-staged --diff={base}...HEAD` for a hook that only runs lint-staged 12.5.0 or later, and `<INSTALL_PYTHON> -mpre_commit run --from-ref {base} --to-ref HEAD` for a pre-commit framework hook |
| `icebox.idle-days` | none | suggest iceboxing a workspace whose claimed PRs are all drafts and idle this many days (since the latest of last commit, PR update and agent activity). The sidebar card shows `draft PRs idle <n>d · icebox?`; nothing is iceboxed automatically. Unset turns it off. Set it for every repo in the root `config.yml` under `defaults.icebox` |
| `icebox.prune` | `[]` | repo-relative paths `overbridge icebox --prune` deletes, such as `node_modules` or `target`; only paths git ignores and does not track. No `..`, absolute paths, globs, `.git` or `.claude` |
| `shell` | none | the repo's dev shell: a command prefix (`nix develop --command`, `direnv exec .`), or a mapping `enter` (the prefix), `env` (a command printing the env NUL-separated, as `env -0` does) and `key` (repo-relative files whose contents invalidate the cached env; needs `env`). See [Dev shells](#dev-shells) |
| `review.personas` | auto | reviewer personas to run; unset selects by diff signals |
| `review.exclude` | `[]` | personas to skip, applied after selection |
| `review.local-dir` | `.overbridge/personas` | repo-local personas, relative to the repo root |
| `review.max-parallel` | agent gate | Max reviewers a panel starts at once (1 to 20). `review plan` splits the panel into waves of this size; unset uses the root `agent-gate`'s `max-running`, or 20 with the gate off |
| `review.record` | `true` | Records each panel (reviewers, timing, status, findings with their outcomes, no code) in the workspace history for `review stats`, `history --by reviews`, the Perf tab's Mob review view and the export. `false` records nothing |
| `review.coderabbit.enabled` | `auto` | the CodeRabbit CLI as a panel reviewer (`coderabbit-cli`). `auto` runs it when `coderabbit` is installed and signed in, else shows `skipped (<reason>)` in the coverage table; `true` makes a missing or signed-out CLI a `failed` reviewer; `false` leaves it out. An explicit `review.personas` list leaves it out unless the list names `coderabbit-cli` or this is `true`; `review.exclude: [coderabbit-cli]` also drops it |
| `review.coderabbit.flags` | `[]` | extra arguments for `coderabbit review` (`--deep`, `--context`, …). overbridge sets `--agent`, the scope and the base itself, and refuses `--api-key` (sign in once with `coderabbit auth login`) |
| `review.coderabbit.timeout-seconds` | `300` | longest the local CLI review runs (1 to 7200) before it is killed and reported as `timed out`; CodeRabbit is advisory, so the panel never waits longer (its own docs put a review at 7 to 30+ minutes) |
| `review.coderabbit.pending-seconds` | `300` | how long a running CodeRabbit check on a PR reads as `reviewing` (1 to 3600) before it counts as absent. A CodeRabbit that is rate limited, skipped, paused, failed or past this window never holds a PR, wakes a watch or triggers a nudge |
| `review.ship-pr` | `true` | `ship-pr` runs `mob-review` on the committed branch and applies its fixes before it pushes and opens the PR. `false` skips that step |
| `agent.approvals` | comments only | root `config.yml` only: which changes need the user's approval. See [Approvals](#approvals) |
| `agent.local-review` | unset | root `config.yml` only: whether finished work waits for your local review before it ships. Order: repo, owner, root `defaults`, then `watch.local-review`, then your GitHub role: off when ADMIN (owner), on for MAINTAIN, WRITE or an unknown role. A repo that needs none ships without asking; a workspace with several repos needs review when any of them does. The role is read when the workspace is set up and at each `ship prepare`, and cached in `<root>/.overbridge/repo-roles.json` |
| `agent.close-fully` | unset | never partially close an item: the PR closes it and each unmet criterion becomes a follow-up ticket listed in the PR body. Unset: on when your GitHub role on the repo is ADMIN (owner), off for MAINTAIN, WRITE or an unknown role. Order: repo, owner, root `defaults`, role |
| `ci.gates` | `[]` | root `config.yml` only, so a branch cannot exempt its own failing checks; case-insensitive regexes of check names that wait for a person (a policy or approval bot). The `pr_status` tool reports them apart from the other checks |
| `branch.unique` | `collision` | when `start` and `item brief` add a time stamp to an item's branch name (`<id>-<type>-<slug>-<stamp>`; the stamp is the minutes since the Unix epoch in base 36, six characters, UTC, and the slug is cut so the name keeps its length). `collision`: only when the plain name exists locally or on origin and is not the item's live branch (an open PR, a claim, or commits ahead of the default branch that no merged PR took), so a stale squash-merged branch is never checked out again and a live one stays resumable. `always`: every proposal. `never`: the plain name. `start --unique` stamps once. A stamped name still names its item |
| `ide` | `$OVERBRIDGE_IDE`, then `$EDITOR` | `vscode`, `zed`, `webstorm` or `none`; the top panel's editor button opens the workspace folder. Unset or `none`, the button runs `$OVERBRIDGE_IDE` (an ide name or a command) or else `$EDITOR`; set those per user, not in the repo file. GUI editors only, as it is launched detached. The ide also sets the links agents write for file references (see [File links](#file-links)) |
| `ide.link` | per ide | editor link for a file reference, with `{path}` (absolute), `{line}`, `{relpath}`, `{owner}`, `{repo}` and `{sha}`; needs `{path}` or `{relpath}`. Defaults: `zed://file{path}:{line}`, `vscode://file{path}:{line}`, `webstorm://open?file={path}&line={line}`, none for `none`. `{path}` already starts with `/` |
| `ide.github` | `true` | add a GitHub permalink, `[↗](https://github.com/{owner}/{repo}/blob/{sha}/{relpath}#L{line})`, after the editor link |

Providers shell out to `gh` (GitHub) and `jira` ([jira-cli](https://github.com/ankitpokhrel/jira-cli), Jira), so no token
goes in config. A branch names its item when it contains the id: `123-title` or
`feat/123-title` for GitHub, `feat/ENG-12-title` for Jira (only the configured project's key counts).

### File links

Every agent writes file references as markdown links with an absolute path, plus a line when the point is one spot
in the file. The workspace `CLAUDE.md` and the orchestrator's brief say how,
from the `ide` of the workspace's first repo that sets one, else the root `defaults`, else `$OVERBRIDGE_IDE`
when it names an ide. With none of those, the brief has no file links section. With `ide: zed`:

```markdown
[AGENTS.md:268](zed://file/<absolute path>:268) [↗](https://github.com/<owner>/<repo>/blob/<sha>/AGENTS.md#L268)
```

The name opens the editor; the arrow opens the GitHub line, pinned to `git rev-parse HEAD`.
`ide: { name: zed, github: false }` drops the arrow. With `ide: none` the GitHub permalink is the only link, and
`ide: { name: none, github: false }` turns file links off. A layer can set `ide: { github: false }` over a plain
`ide: zed` below it; a layer that names another editor drops the `link` a lower layer set for the first one.

### Root config.yml

`<OVERBRIDGE_ROOT>/config.yml` holds settings outside the repos: for repos you can't or won't
commit an `overbridge.yml` to, and for your own settings rather than the repo's.
[`config.schema.json`](../config.schema.json) describes it.

```yaml
version: 1
agent: claude         # the agent a new workspace runs: claude (see Agent)
max-workspaces: dynamic # or a number, or off (see How many workspaces)
defaults:             # under every repo's overbridge.yml
  ide: zed
  project-management:
    name: jira
    project: ENG
    url: https://example.atlassian.net
owners:               # under the repo's overbridge.yml, for every repo a GitHub owner holds
  my-org:
    commands:
      lint: pnpm lint
mods-dir: ~/.claude/mods   # where overbridge mods installs Claude Code mods (see Mods)
working-hours:            # when you use Claude, local time: the weekly projection counts only these hours
  days: [mon, tue, wed, thu, fri]
  start: "09:00"
  end: "17:00"
bundled-mods: true         # false stops workspace Claudes loading the mods that ship with overbridge
tmux-conf: ~/.config/overbridge/tmux.conf   # your own tmux lines, sourced last by the generated server config (see tmux); base-index stays 0
review-env:           # a workspace per review request, feedback held (see Review environments)
  enabled: true
  max-active: 3
watch:                # watching finished workspaces' PRs (see How a workspace finishes)
  idle-minutes: 10    # remove a watched workspace after this long at rest
  bots: ['^coderabbitai$', '^copilot-pull-request-reviewer$', '^claude$']   # bot logins (regexes) whose review or comment brings it back
  nudge: true                  # message an idle workspace listing what its PR needs (conflict, red checks, bot threads, behind)
  nudge-cooldown-minutes: 30   # the same need-set is not sent again before this
  nudge-max: 3                 # sends of one need-set before the PR is flagged in @prs instead
  nudge-thaw: false            # nudge an iceboxed workspace whose PR has needs, thawing it
  draft-hold-hours: 24         # leave a draft's conflicts, red CI and behind-base alone once it was last pushed this long ago (0: never)
  skip-main-red: true          # no CI trigger when every failing check is also red on the default branch
  automerge: true              # merge a workspace's ready PR on repos you own (see Automerge below)
  landed-refresh: true         # refresh a workspace's PR chip as soon as its PR is seen merged/closed (list read, webhook, gh write), not at the 60 s poll
  conditional-poll: true       # ask GitHub's notification feed (a 304 is free) before the @prs probe; skip the probe while it is quiet
  reconcile-minutes: 5         # a quiet feed stands in for the probe at most this long before one real probe runs
  webhooks:                    # receiver on 127.0.0.1 only (see Webhooks under Watching)
    enabled: true
    port: 47821                # deliveries go to http://127.0.0.1:47821/webhook
    secret-env: OVERBRIDGE_WEBHOOK_SECRET   # NAME of the variable holding the secret, never the secret
    # secret-command: [op, read, "op://vault/overbridge-webhook/secret"]   # or a command that prints it
    max-body-kb: 256
    events: [pull_request, pull_request_review, pull_request_review_comment, issue_comment, check_suite, check_run, push]
request:              # what an agent may ask you to run (see Requests)
  enabled: true                # false refuses every `overbridge request` command
  allow:                       # exact argv lists that run with no click, on a turn with no outside text
    - [nh, os, test, .]
  env: [SSH_AUTH_SOCK]         # variables let through the scrubbed environment of a request
repos:                # over one repo's overbridge.yml, by its name in repos.toml
  app:
    commands:
      test: pnpm test --run
  infra:
    project-management: ~   # null removes a key
```

Layers apply in order; later wins:

1. Built-in defaults.
2. `defaults` in the root `config.yml`.
3. `owners.<owner>` in the root `config.yml`.
4. The repo's `overbridge.yml`.
5. `repos.<name>` in the root `config.yml`.

Mappings merge key by key. Lists, such as `apps` and `review.personas`, replace the list below whole. A
`null` (`~`) removes the key. Layers can be partial: required keys, such as `project-management.project`,
only need setting in the merged result. `overbridge start` reads the repo's file from its default branch, so
set up a repo that has no `overbridge.yml` in the root `config.yml`.

`owners.<owner>` matches the GitHub owner in the repo's URL in `repos.toml`, ignoring case. A repo not on
GitHub gets no owner layer.

`owners.<owner>` and `repos.<name>` apply only inside a workspace, where overbridge knows a
directory's repo. Outside, only `defaults` applies.

### Hooks

`hooks` in the root `config.yml` runs shell commands at worktree lifecycle points. Each hook takes a command
or list, under `defaults`, `owners.<owner>`, or `repos.<name>`.

```yaml
defaults:
  hooks:
    post-add: cp ~/.config/env/"$OVERBRIDGE_REPO".env .env   # copy gitignored local files in
repos:
  app:
    hooks:
      post-add: [pnpm install]
      post-pr: my-tool record-pr "$OVERBRIDGE_PR"
```

- **`post-add`**: after a repo's worktree is added to a workspace (`new`, `add`, `start`, `checkout` of a new repo, or `thaw` restoring a dropped worktree).
- **`post-checkout`**: after `overbridge checkout` claims a branch or PR and switches to it, or `thaw` restores one.
- **`post-pr`**: after `overbridge pr` records an open PR for a claimed branch.
- **`pre-remove`**: before `overbridge rm` removes a workspace, once for each repo in it.

Each command runs with `sh -c` in the worktree. Its stdout goes to stderr, so it can't mix with output from
commands such as `overbridge new`. It gets `OVERBRIDGE_HOOK`, `OVERBRIDGE_NAME` (the workspace), `OVERBRIDGE_REPO`,
`OVERBRIDGE_BRANCH`, `OVERBRIDGE_PR`, `OVERBRIDGE_ITEM` (the work item id in the branch name, empty when there is
none), `OVERBRIDGE_ROOT`, and `OVERBRIDGE_SELF`. Hooks run after the state lock
is released, so they may call overbridge.

A hook's commands run in order and stop at the first failure. A failing `post-*` hook prints a warning and the
command still succeeds. A failing `pre-remove` hook stops `overbridge rm`; `--force` removes the workspace
anyway.

Hooks are only read from the root `config.yml`. A repo's own `overbridge.yml` can't declare them, because
checking out someone's branch would then run whatever that branch says.

### Top panel buttons

`buttons` in the root `config.yml` adds top panel buttons for each workspace repo,
under `defaults`, `owners.<owner>`, or `repos.<name>`.

```yaml
defaults:
  buttons:
    - id: chromatic
      label: 🎨 Chromatic
      status: my-tool chromatic-status        # optional: run on each refresh
      url: https://example.com/{repo}/{branch}
    - id: docs
      label: 📚 Docs
      run: pnpm docs:open                     # run when pressed
      side: left
```

- **`id`** and **`label`**: required. The id must be unique within the list.
- **`url`**: opened on press. `{ws}`, `{repo}`, `{branch}`, `{pr}`, and `{item}` are filled in and URL-encoded.
- **`run`**: a shell command run in the worktree, detached, on press. Set `run` or `url`, not both.
- **`status`**: a shell command run in the worktree on each panel refresh (every minute, or `r`). It prints
  the text shown after the label, or a JSON object `{ "text": "…", "color": "green" }`. The colours are `red`,
  `green`, `yellow`, `blue`, `purple`, `cyan`, and `grey`. A button with a `status` stays hidden until its command
  prints something, so a command that fails or prints nothing hides it. When the claim has a PR, the panel keeps a
  repo's last `status` output while the PR is unchanged since the last run (same branch, PR number, PR view with
  its checks and reviews, and button commands) and that run is under 5 minutes old; `r` runs them anyway. While a
  GitHub rate limit pauses `gh`, no `status` runs.
- **`side`**: `right` (the default) with the launchers, or `left` with the links.

The commands get `OVERBRIDGE_NAME`, `OVERBRIDGE_REPO`, `OVERBRIDGE_BRANCH`, `OVERBRIDGE_PR`, and `OVERBRIDGE_ITEM`
(the work item id in the branch name, such as `ENG-1234`, empty when there is none). When the claim has a PR,
`OVERBRIDGE_PR_JSON` names a file holding the PR as the panel last read it, with the fields of `gh pr view --json
url,title,isDraft,updatedAt,state,headRefOid,mergeable,mergeStateStatus,reviewDecision,statusCheckRollup,reviewRequests,latestReviews,comments,labels,author`
plus `unresolved` (open review threads per bot, such as `{"Copilot": 1, "CodeRabbit": 0}`) and `humanUnresolved` (people's open threads, when the whole thread list was read). Read only the fields you need: the panel may
use one batched query that omits fields it doesn't use. With no PR, or none read yet, it is empty.
A `status` command reading it needn't call GitHub. This button copies a release
note for every repo the `megaport` org owns:

```yaml
owners:
  megaport:
    buttons:
      - id: release-note
        label: 📝 Release Note
        run: mega release-note "$OVERBRIDGE_ITEM"
```

With several repos, each button's label starts with its repo. Buttons have no keys: the panel's are taken.

Like hooks, buttons are only read from the root `config.yml`, because `status` runs without anyone pressing anything.

### Decorators

`decorators` in the root `config.yml` adds your facts to sidebar workspace cards: badges on a card's status
line, a sort order and a grouping. With `lists`, it also adds to the Work and PRs lists: badges after a row's title
and columns before it (see [Decorating the Work and PRs lists](#decorating-the-work-and-prs-lists)).
Each decorator is a command that reads a list's rows as JSON on stdin and prints what it adds to each. It is root-only, like
`hooks` and `buttons`, since it runs without a key press.

```yaml
decorators:
  - id: notes                    # unique: letters, digits, . _ -; names its sort and group view
    run: my-notes decorate       # your own command: sh -c, in the root
    timeout-seconds: 10          # optional, default 10, at most 120
    refresh-seconds: 60          # optional, default 60: rerun at most this often while the input is unchanged
    groups: [MINE, REVIEWING, SIDE]   # optional: the order of its groups
    lists: [workspaces]          # optional, default [workspaces]: also tickets and prs
```

For the cards, its stdin is `{ "workspaces": [ { "name", "item", "title", "agent", "lane", "repos": [ { "repo", "branch", "pr" } ] } ] }`:
the workspace cards (not the orchestration tabs, admin workspaces or review environments), with what each card already
shows. Its stdout is one JSON object of workspace name to `{ badges, sort, group }`, every field optional:

```json
{ "ENG-39494": { "badges": [{ "text": "✎ waits on #4321", "color": "yellow" }], "sort": 0, "group": "MINE" } }
```

- **`badges`**: up to four per card, from all decorators together, after the card's status text; a short row cuts them
  first, then the text. Colours are a button's: `red`, `green`, `yellow`, `blue`, `purple`, `cyan` and `grey`; an unknown
  one is dropped. Text goes on one line, cut to 32 columns.
- **`sort`**: a number. `s` then also orders the cards by it, lowest first, within each lane; a card without one goes last.
- **`group`**: a name. `b` then heads the cards by group instead of by lane: `groups` in its config order, then the other
  names, then `other` for cards it gave none. Group names, from the config or printed, go on one line, cut to 24 columns.

A sort or group view stays while its decorator is configured, even after a run that gave no sort or groups (a fetch that
failed quietly), and reverts to the built-in order or the lanes once the decorator is removed.

Invalid rows and fields are dropped. A run that fails, times out or prints something that is not a JSON
object keeps the last good output and shows `decorator <id>: <why>` in the sidebar footer, as does a decorator that
could not start (`could not start: <why>`).

A polling sidebar starts a decorator when it is due: it never ran, its input changed (workspaces, items, titles or
claims; agent states and lanes reach it on its next `refresh-seconds`, since they change every turn), `refresh-seconds`
have passed since its last start, or a refresh was asked for since. The start is stamped when the run is claimed, so a
decorator never starts twice within 5 s, even when its run exits at once. Across all sidebars and hand-started runs, one
holds the decorator's lock (`<meta>/decorators/<id>.lock`) at a time; a lock whose run has died is taken over. The
sidebar that takes it writes the input and starts `overbridge decorators run <id>` detached, so no pane waits. The run
starts the command in its own process group, so `timeout-seconds` stops everything the command started; background processes
it leaves are not waited for. The run writes `<meta>/decorators/<id>.json`, read by every
sidebar. With no `decorators`, nothing is read or run.
`overbridge decorators refresh [id]` requests a run on the next poll, for every list the decorator names; a request
during a run runs after it ends. Call it from your own `overbridge-<name>` command (see [Extending](#extending)) that
changes decorator output, such as a note or priority, to show the change at once. `overbridge
decorators` lists each decorator's last run, rows and error per list, and whether a refresh is waiting. `overbridge
decorators run <id> [--list tickets|prs]` runs one by hand, unless another run holds its lock.

#### Decorating the Work and PRs lists

A decorator whose `lists` names `tickets` or `prs` runs once per list it names, each run on that list's rows, with its own
record (`<meta>/decorators/<id>@<list>.json`; the cards keep `<id>.json`) and lock. The pane that shows the list starts it,
as sidebars do for cards, so unshown lists run nothing. For the GUI work list the server starts the `tickets`
decorators, in its own environment, when it reads the list; the GUI draws their columns before the title and their
badges after it. One command can serve several lists:
`OVERBRIDGE_DECORATOR_LIST` and the stdin's top key say which list's rows it was given.

- **`tickets`**: stdin `{ "tickets": [ { "key", "id", "title", "status", "ready", "repo", "url", "type", "labels", "epic",
  "epicTitle" } ] }`, every ticket the Work tab ranks. A row's key is `key`, the item column's text (`ENG-123`).
- **`prs`**: stdin `{ "viewer", "prs": [ { "table", "repo", "number", "url", "title", "author", "draft", "head", "decision",
  "reviews" } ] }`, both tables' rows: `table` is `mine` (my PRs) or `reviews` (the reviews asked of me), `viewer` is who
  `gh` is signed in as, the login the reviews list was last read for (omitted until that list is read once), and `reviews`, on the reviews table's rows, is each
  reviewer's latest review: `{ "author", "state", "submittedAt", "commit" }`, the commit being the one reviewed. A row's
  key is `url`.

Its stdout is one JSON object of row key to `{ badges, fields }`. Badges follow the row's title, as on a card. `fields`
is up to three `{ "<column>": "<text>" }`; each column name a decorator gives (at most three across them) becomes a column
before the title, headed by the name (cut to 12 columns, values to 16), and narrow panes drop the last columns before
shortening the title. A run is due when the list's rows change (in what a decorator reads: a re-rank or a newer update
time alone reruns nothing), after `refresh-seconds`, or on a refresh. If no decorator names a list, its pane reads
and runs nothing.
For example, two decorators of your own: a re-review marker on a review request whose latest review of yours is not on
the head commit, and the PR number beside a Jira key in Work.

```yaml
decorators:
  - id: rereview
    run: my-prs rereview         # prints { "<url>": { "badges": [{ "text": "⟳ re-review", "color": "yellow" }] } }
    lists: [prs]
  - id: pr-of-ticket
    run: my-prs ticket-prs       # prints { "ENG-39494": { "fields": { "pr": "#4353" } } }
    lists: [tickets]
```

```sh
# my-prs rereview, with jq: a review request whose viewer's latest review is on an older commit
jq '.viewer as $me | [.prs[] | select(.table == "reviews") | . as $p
    | ($p.reviews // [] | map(select(.author == $me)) | last) as $r
    | select($r and $r.commit and $r.commit != $p.head)
    | { key: $p.url, value: { badges: [{ text: "⟳ re-review", color: "yellow" }] } }] | from_entries'
```

### Key bindings

`bindings` in the root `config.yml` binds a command to run, or a text to send to an agent, to a key that the sidebar, the Work tab
(`@work`) or the PRs tab (`@prs`) does not use. It is read only from the root `config.yml`, like hooks and buttons,
because a key press runs it.

```yaml
bindings:
  sidebar:                 # sidebar | tickets | prs
    N: { label: note, prompt: Note, run: 'my-notes set "$OVERBRIDGE_NAME" "$OVERBRIDGE_INPUT"' }
    P: { label: priority, run: my-notes priority "$OVERBRIDGE_NAME" cycle }
  tickets:
    T: { label: ticket sync, send: /ticket-sync, to: "@root" }
  prs:
    C: { label: copy link, run: 'printf %s "$OVERBRIDGE_PR_URL" | pbcopy' }
```

- **The key** is one printable character other than a space. A pane's own keys win: it skips a binding on a key it already uses (a digit, a
  key of the shared table that the pane's views take, or a pane key such as the sidebar's `p` or `@prs`'s
  `m`). `overbridge config check` of the root `config.yml` refuses such a binding and names what
  uses the key, as does an `overbridge config set` that adds one. A repo's `config check` only warns, so a key that
  a later release takes never fails every repo's check before you move your binding.
- **`label`** (required) names the key in the Work and PRs legends and in the sidebar's `?` help panel, which
  lists every pane's bindings (the sidebar has no legend). `overbridge keys` lists every binding, and says nothing
  about bindings when there is no block.
- **`run`** is a `sh -c` command. It runs in the overbridge root as a child of the pane, so the pane keeps drawing, and is stopped
  after 30 seconds. The footer then says `<label>: done` or shows the first line of its error, and the pane re-reads what it
  shows. The limit follows the command: a process it leaves in the background (`cmd &`) keeps running, and the pane
  stops waiting for it once the command exits.
- **`send`** puts its text in an inbox: `to`'s (`@root`, the one orchestration tab that runs an agent), else that of the workspace the
  row stands for. The agent reads it there, so a leading slash command is text to it and is not run. The text must not
  start with `!`. The footer reports an iceboxed or missing workspace instead.
- **`prompt`** first opens a one-line prompt in the pane's footer (Esc cancels). The trimmed text reaches `run` as
  `$OVERBRIDGE_INPUT` and is appended to `send` after a space. An empty answer does nothing. The prompt keeps the row it
  was opened on: a list that moves while you type never sends the text to another row, and a row that left the list is not
  acted on. A paste with newlines is one answer, its lines joined by spaces. Only an Enter that ends what you typed
  submits, and nothing in a paste is read as a pane key.

A pane runs one binding at a time: while one runs, another binding key says so instead of starting a second. In the
PRs pane a binding runs beside a list refresh, and the focused list does not refresh while a prompt is open.

The GUI's Work screen lists the `tickets` bindings above the list and runs one on the selected ticket. A binding with a
`prompt` asks on that line (Enter runs, Esc cancels). It reads the block when the screen opens and on `r`.

`run` gets these, beside `OVERBRIDGE_ROOT` and `OVERBRIDGE_SELF` (a variable with nothing to put in it is left out):

| Pane | Variables |
| --- | --- |
| sidebar | `OVERBRIDGE_NAME` (the sidebar's own tab, the one `z` and `d` act on), and `OVERBRIDGE_ITEM` when its card names a ticket |
| tickets | `OVERBRIDGE_ITEM`, `OVERBRIDGE_ITEM_URL`, `OVERBRIDGE_REPO`, and `OVERBRIDGE_NAME` when a workspace holds the ticket |
| prs | `OVERBRIDGE_PR`, `OVERBRIDGE_PR_URL`, `OVERBRIDGE_REPO` (`owner/name`), and `OVERBRIDGE_NAME` when a workspace holds the PR (on a review request, its review environment) |

A pane reads the block once at start. It reads it again, only if the file changed, on its refresh key, when the
help panel opens, and on a key it does not bind; never on a draw or a poll. A block that does not load leaves
the pane with no bindings. The pane says why in one line, without the file's path: after a refresh, on a key it does not
bind, and at the head of the help panel's bindings. A root config that does not load and has no `bindings` block says
nothing here.

### Project MCP servers

In every new workspace, Claude asks before it starts a server from the repo's `.mcp.json`. `mcp-servers` in the root `config.yml` lists the servers to approve ahead of time, under `defaults`, `owners.<owner>`, or `repos.<name>`.

```yaml
repos:
  web-app:
    mcp-servers: [playwright, nx]
```

overbridge writes the list into the workspace's Claude settings as `enabledMcpjsonServers`. Claude reads that key through `--settings` even in a folder it doesn't trust (see [project server approvals](https://code.claude.com/docs/en/mcp#project-server-approvals-and-workspace-trust)). The agent starts in the workspace's first repo, so only that repo's list and `.mcp.json` count. Claude still asks about any server not on the list, and no overbridge setting approves them all.

The list is read only from the root `config.yml`, like hooks: a server in `.mcp.json` runs a command from the repo, so a branch can't approve its own servers. An approved name still runs whatever command the checked-out branch gives it.

### Guard additions

A top-level `guard` block in the root `config.yml` adjusts the workspace guard for every workspace. A repo's
`overbridge.yml` can't have one, so a checked-out branch can never loosen the guard.

```yaml
guard:
  read-paths:              # under the root, but readable from any workspace
    - ~/workspaces/.seeds
  deny:                    # more Bash commands to block, checked after the built-in rules
    - pattern: '\bnpm\s+publish\b'
      reason: publishing is for the user, not a workspace Claude
```

- **`read-paths`**: absolute or `~/` paths under the root that a workspace's Claude may read. Write tools still can't touch
  them. A Bash command may name them, because the guard can't tell a read from a write in a shell command.
- **`read-root-config`** (default `true`): a workspace's Claude may read the root `config.yml` with its Read, Grep and Glob
  tools, so it can write a `guard propose` diff against it. Bash still can't name it, and a review environment never reads it.
  Set `false` to close that read; keep secrets out of `config.yml` while it is on.
- **`deny`**: a regular expression matched against each Bash command, and the reason shown to Claude on a match.

If the root `config.yml` can't be read, the guard blocks every tool call until it is fixed, as for any internal error.

### Requests

The guard blocks some commands, so a workspace agent can't run them. `overbridge request` lets it ask: the agent stores one command,
you decide, and the result goes back to it. No model decides anything.

```sh
overbridge request --why "clear the stale index.lock" -- rm .bare/app.git/index.lock   # the agent; waits for you
overbridge request git status --why "..."                                              # same, flags last
overbridge request wait <id>                                                           # keep waiting for one
```

`--reaches <text>` and `--undo <text>` (200 characters each) say what the command touches and how to reverse it. The GUI's
request card shows them as the agent's unverified words, or "not stated". Its "while you decide" row is worked out from the
request's kind and the workspace's open tasks.

The agent's exit status is the command's own, or 75 (still pending), 76 (expired), 77 (refused or denied). You answer in a
terminal outside Claude:

```sh
overbridge request ls [--all]                 # pending requests
overbridge request show <id>                  # the whole request, as you will be asked about it
overbridge request approve <id> [--workspace] # reads the request back, asks y/N, then runs it
overbridge request deny <id>
overbridge request grants | revoke <workspace>
```

**The `@requests` tab** makes the same decisions from the sidebar. It lists every request waiting on you (and any
`sudo` command shown for you to run by hand), oldest first. Below the list it shows the selected one exactly as stored: the argv
one entry per line with control characters escaped, the folder, the workspace, the time left, whether the turn had outside
text in it, and the agent's reason labelled as written by the agent. overbridge draws all of it from the stored request; no model
writes any of it.

- `j`/`k` select, `A` approves once, `w` approves for the workspace (refused for a tainted request), `d` denies.
- Each asks `y` first and binds to the digest of the request you were looking at, so a request that changed under you is dropped.
- The run happens in the pane's own process, not the agent's.
- The sidebar card shows one icon per waiting request, red for a tainted one.
- The workspace's history records each decision and run by program name only.

**What is stored.** `<meta>/requests/<id>.json` (0600): the argv as a list, the folder, the workspace, the session and turn,
the agent's reason, whether the turn is tainted, the expiry, and a digest over what an approval authorises. A request whose
file no longer matches its digest is not read.

**What runs.** The argv, with no shell, so `$(...)`, `;`, `|` and quotes are plain text.

- The environment holds a few identity variables (`HOME`, `USER`, `LOGNAME`, `LANG`, `LC_ALL`, `LC_CTYPE`, `TZ`), a `PATH` without workspace folders, `TMPDIR` set to the workspace's scratch folder, what `request.env` names, and git settings that turn off hooks, `fsmonitor`, pagers, credential helpers and a repository's own `sshCommand`. Nothing else from your shell reaches it.
- A git request is also refused when the repository's own config sets a filter, `textconv`, merge driver or credential helper, since those run a program under an ordinary `git status`.
- The folder must be inside the requesting workspace after symlinks resolve.
- The process runs in its own group with a timeout (`request.timeout-seconds`, default 120, killed with its group). A request whose runner dies reads as failed after the timeout plus a minute.
- Output is capped (`request.output-bytes`, default 64 KiB), stripped of terminal escapes, and redacted for tokens, keys and `secret=` values before the agent sees it.
- Approval runs it in your process, not the agent's, and judges it again then. It is refused if the deny list changed, a folder was swapped for a symlink, the workspace went away, or a file changed after you read it (the digest you were shown no longer matches).

**What can never be requested** (the hard deny list in `crates/ob-request-policy`; `request.allow` cannot override it, and a root
config that lists one is rejected):

- shells and interpreters (`bash`, `python`, `node`, `perl`, `awk`, `sed`, editors, pagers), and wrappers that launch another program
  (`env`, `xargs`, `timeout`, `nohup`, `direnv`), because the approval cannot show what they run;
- task and build runners (`make`, `just`, `npm`, `cargo`, `nx`): use `overbridge check`;
- `sudo`, `doas`, `su`, `pkexec` anywhere in the argv: stored and shown so you can run it yourself, never run;
- `nix build`/`profile`/`flake`, `home-manager`, `nixos-rebuild`, `tmux`, `systemctl`, recursive `rm`, `chmod` and `chown`, `find -exec`/`-delete`, `dd`, `mkfs`, `kill`, `crontab`, `ssh`, `rsync`, `nc`, containers, `gpg`, `op`;
- `git` with `-c`, `-C`, `--git-dir`, `grep -O`, a force, delete, mirror or prune push, `rebase -x`, any program-running option, and any subcommand
  outside a short list (so no aliases, `config`, `clean`, `worktree`, `checkout`); `gh auth`, `secret`, `alias`, `extension`, `repo delete`; `nix run`/`shell`/`develop`/`eval`;
- any argument naming `~/.ssh`, `~/.claude`, `~/.aws`, `~/.config/gh`, shell start-up files (`~/.zshrc`, `~/.profile`), `~/.gitconfig`, `~/.local/bin`, systemd and autostart folders, key and `.env` files, `config.yml`, `overbridge.yml`, `repos.toml`, the meta
  folder, `.git/config`, `.git/hooks`, another workspace, or a `.claude`/`.agents` folder;
- a program inside the workspaces (an agent wrote it) or a relative program path.

**Taint.** A turn is tainted when it began with a task the watch sent, began with a message from another session, or has
read GitHub, the web or an MCP tool (`gh pr view`, `gh issue view`, `gh api`, `curl`, `WebFetch`). A tainted request is
shown as such, can be approved once only (never `--workspace`), and never runs from `request.allow` or a grant. A turn with
no hook record counts as tainted. Taint is a flag for you, not a boundary: a repository file can carry an injection that no
hook sees, so read the argv, which is shown one element a line with every non-ASCII character escaped.

**Limits.**

- A request expires after 10 minutes (`request.expiry-seconds`, at most 3600).
- A workspace may hold 3 pending requests (`request.max-pending`) and make 20 an hour (`request.max-per-hour`).
- An argv you denied is refused for an hour, from every workspace.
- Finished requests are removed after a day.
- `approve --workspace` grants the same argv in the same folder to that workspace for 12 hours (`request.grant-hours`) while no outside text is in play.
- Every step is a line in `<meta>/requests/audit.jsonl`.

**Permission prompts (overnight runs).** With `request.prompts: true` (root `config.yml`, default `false`), a workspace agent's
permission prompt goes to this inbox instead of waiting at its terminal. `ob-hook permission-gate` is added to Claude's
`PermissionRequest` hook (a session started before the key was set keeps the old hooks) and stores a `permission` request that
shows the tool and its input, marked `PERM`.

- `A` (then `y`) allows that one tool call; `d` declines it.
- It has no workspace grant, and the pending and hourly caps and the one-hour block on a denied argv do not apply to it.
- A prompt nobody answers within `request.prompt-timeout-seconds` (default 300, at most 3600) is declined with a message telling the agent to carry on with other work and mention what it skipped, so an unattended run stalls for at most that long per prompt.
- If the key is off, `request.enabled` is false, or the prompt cannot be stored, the hook prints nothing and Claude shows its own prompt.
- Orchestration tabs are not routed.

**Removal without a prompt.** The orchestrator's guard allows `overbridge rm <workspace>` (the Bash command or the `rm` tool, never with
`--force`) outright, so Claude's auto-mode classifier never asks, only when all of these hold:

- the workspace has a live `overbridge cleanup mark` (no commit, push or PR since);
- it has nothing uncommitted or unpushed;
- it is not an admin workspace, a review environment or already being removed (`crates/ob-guard/src/rm_allow.rs`).

Every other `rm` is judged as before.

**Trust model.** The agent cannot approve, deny, list or edit requests: `overbridge request approve` and the rest refuse under
Claude (an environment variable and an ancestor process the agent cannot clear, the same test as `mods` and `review post`),
the guard blocks the commands, and the store is under the root, outside every workspace. Like the rest of the guard this is a
fence against a mistaken or injected agent, not a sandbox against one that sets out to escape it: the user is the one gate
that holds. The `request` block is root-only: a repo's `overbridge.yml` cannot have one.

### Admin workspace and rule-change proposals

The guard and the other root-only blocks of `config.yml` stay the user's. An agent that keeps hitting the same denial proposes a change
instead of working around it:

```
guard_propose  why [diff | patch]   # tool: any workspace or the orchestrator; the reason is shown to you as the agent's words
guard_draft    id (diff | patch)    # tool: attach a unified diff of config.yml (an admin workspace, or the proposal's own workspace)
overbridge guard ls | show <id>     # also a tool: guard_ls, guard_show
overbridge guard apply <id> | reject <id>                   # user only: from a terminal outside Claude, in no admin workspace
```

Agents call these through the `guard_propose`, `guard_draft`, `guard_ls` and `guard_show` tools. The orchestrator may propose too, so a
config change you ask it for needs no workspace. The guard's refusal of an edit to the root `config.yml` points at `guard_propose`. To write the diff, a workspace agent may read the root
`config.yml` with its Read, Grep and Glob tools (never through Bash, never in a review environment); `guard.read-root-config: false` turns
that off, so keep secrets out of `config.yml`.

A patch may change `config.yml` only (no rename, mode, new, deleted or binary change, at most 64 KiB). It is applied to a scratch copy,
parsed as a root config, and shown as the diff it makes. When `config.yml` (or its folder) is read-only, as with a file
generated by an OS or dotfiles configuration, the replies give that diff to port to the source, and `apply` refuses. `apply` prints the reason (escaped, labelled as the agent's) and that diff, asks
`y/N`, refuses when the file changed while you read, and keeps the old file in `<meta>/proposals/<id>.before.yml`. Proposals live in
`<meta>/proposals` (0600); at most 20 are open at once.

`overbridge admin start [name] [-r repo]...` opens `admin-<name>`, a workspace for the home directory, nix-home and overbridge's own
rules. Only you start one (it refuses under an agent or from inside a workspace). Its card and tab show `[admin]`. Its Claude:

- asks before every file edit, commit, push and PR;
- runs under a stricter brief (show every write outside its repos, no secrets, no pushes without asking);
- cannot approve or deny requests or apply a proposal.

It is never reaped, swept after a merge, watched or offered for cleanup: it ends only when you remove it.

### Extension keys

A key that starts with `x-`, such as `x-acme`, passes validation at the top of `overbridge.yml`, and in the root
`config.yml` under `defaults`, `owners.<owner>` or `repos.<name>` (not at its top level). overbridge keeps it as
written and never reads it, so skills and tools built on overbridge can keep their own settings next to overbridge's.
Read one with `overbridge config get x-acme.squad`. Extension keys merge across layers like any other mapping.

### Examples

A GitHub-managed repo, with checks and one app:

```yaml
version: 1
project-management:
  name: github
  project: owner/repo
commands:
  test: npm test
  lint: npm run lint
apps:
  - id: web
    start: npm run dev -- --port {port}
    ports: [3000, 3001]
    ready: { http: "http://localhost:{port}" }
    open: true
ide: vscode
```

A Jira-managed repo with a tech-debt label and no apps:

```yaml
version: 1
project-management:
  name: jira
  project: ENG
  url: https://example.atlassian.net
  tech-debt: label:tech-debt
commands:
  test: make test
review:
  exclude: [performance]
```

[`overbridge.example.yml`](../overbridge.example.yml) is a commented copy of every key.

### Apps

`apps` declares what a repo can launch and tear down. `overbridge app` runs them from a shell or an agent; the top panel's toggles use the same code.

```yaml
apps:
  - id: web
    label: web                  # defaults to id
    dir: apps/web               # relative to the repo root, defaults to "."
    prepare: pnpm build:libs    # optional, runs to completion before start
    start: pnpm dev --port {port}
    stop: ~                     # optional; default signals the whole process group
    ports: [3000, 3001]         # pool: at most this many workspaces run it at once
    ready: { http: "http://localhost:{port}" }   # or { tcp: "{port}" } / { tcp: 5432 }
    open: true                  # open the browser once ready
    when: feature-branch        # always (default) | feature-branch
```

`{port}` is the port allocated from the pool. Apps run detached in their own
process group, so they outlive the shell that started them and stop as a whole
tree. State lives in `<workspace>/.overbridge/apps/<repo>/<id>.json` and the log
next to it as `<id>.log`. When the pool is used up, the error names the
workspaces holding the ports.

```nu
overbridge app                 # list every app in this workspace with its status
overbridge app web start       # start, wait until ready, open the browser if asked
overbridge app web stop
overbridge app web restart
overbridge app web status      # stopped | starting | running | exited
overbridge app web log         # print the log path
```

Use `--repo <name>` when two repos declare the same id, and `--no-wait` to skip the ready check.

### Browser

`overbridge browser open [<url>]` starts the repo's browser panel:

- Chromium in app mode (no tabs or address bar), sandbox on, never a debugging port. With the root `guard.browser-mcp` on, it is driven over a private debugging pipe.
- A profile of its own under `.overbridge/browser/`: one per workspace, or per repo with `browser.profile: repo`.
- A window class `overbridge-browser-<workspace>` that a compositor rule can match.

`close` ends it and every process it started; `status` says whether it is open. With more than one repo in the workspace, name it with `--repo`. `--headless` runs without a window. The binary is `chromium`, or whatever `OVERBRIDGE_BROWSER_BIN` names. `browser.mode: off` makes `open` refuse. Only `open` starts a browser: `browser.mode: auto` and `browser.idle-close-minutes` have no effect.

### History

Each workspace keeps a history of where its time went, in `.overbridge/history/<workspace>.jsonl` (capped at 4 MB,
then cut to the newest half). Two things write it:

- The Claude hooks (`SessionStart`, `UserPromptSubmit`, `PreToolUse`, `PostToolUse`, `PostToolUseFailure`, `Notification`, `Stop`,
  `SessionEnd`) record the event, the tool name, the session id and, for Bash, a class (`test`, `lint`, `build`, `typecheck`,
  `format`, `git`, `other`). Prompts and command text are never stored.
  - When a turn stops, the hook reads the new lines of Claude's transcript and records one `usage` record for the turn: input, output, cache-write and cache-read tokens, thinking tokens, API calls by model, and the context size (the last call's and the largest). Only token counts are kept, never transcript text.
  - A streamed message counts once. Subagent calls count for tokens but not for the context. Turns without a `usage` record have no usage.
- `overbridge check` records each run: the full command line, its leading words, its group (the task it ran: `nix develop --command just check` is `check`), its class, queue time, run time and exit code (including 124, 137, 75). The tab and reports show the group; the full command is kept.
  - Blanking is best effort: every `NAME=value`, URL credentials and secret-looking query parameters, `Authorization`/`Bearer` values, the value of a secret-looking flag such as `--token`, and the arguments of `-H`/`--header`/`-u user:pass` are blanked. A secret passed as a bare positional argument is kept.

Four more events are recorded: `PreCompact` (with its trigger), `SessionStart` with source `compact`, and `SubagentStart`/`SubagentStop`. On a subagent's stop the hook reads the subagent's own transcript for a `subagent` record of its token counts. The transcript's compaction boundary lines give the context size before and after each compaction.

`overbridge history` folds the history into time totals. Flags: `--ws`, `--hours`, `--by repo|commands|total|prs|skills|queue|usage|machine|denials|errors|reviews|patterns|output|retries|repl|chains|failures|scripts|gates|asks|cache|blocked|hooks|lsp|jobs|gh|calls|context|capacity`, `--tool`, `--slower-than`, `--larger-than`, `--failed`, `--retried`, `--idle`, `--json`.

Turn time splits into model, tool time, time **blocked on the user**, **idle** time, and the checks by group.

- Blocked is the agent unable to go on: a permission or elicitation prompt (`permission`, from the prompt to the tool running) or an `AskUserQuestion`/`ExitPlanMode` call (`question`, the whole call).
- Idle is the turn having ended with nothing running until someone sends more (Stop to the next prompt). A gap over 30 minutes is `away`, not idle.
- `--json` keeps `userMs` (= `idleMs`) and `permissionMs` for older readers, and adds `blockedMs`, `questionMs`, `idleMs`, tool calls per turn (`toolCalls`, `maxCallsPerTurn`, `toolFailures`), `interrupted` turns and `tokens` (input, output, cache write and read, hit rate = cache read / all input, context mean and peak).
- Each workspace's text summary adds a `tokens` and a `context` line, and the Perf (`@perf`) dashboard a Tokens section. Its sessions table shows `block` and `idle`. Shares are exact, to one decimal (`12.4%`).
- `--by repo` totals the check runs of every workspace per repo.
- `--by calls` lists the calls themselves (`--tool bash|repl|poll|all`, newest first, at most 200 in text). The filters keep the problem ones and combine: `--slower-than 1m`, `--larger-than 50k` (output characters), `--failed`, `--retried`. `--by commands` takes `--slower-than` and `--failed`. They are the same rows the Perf tab filters.

**Cost** in USD comes from the root `config.yml`'s `prices` (`prices: {<model or model prefix>: {input, output, cache-write-5m, cache-write-1h, cache-read}}`, USD per million tokens; only `input` and `output` are required). A turn is priced only when every kind of token it used has a price: with no price the cost is absent (`n/a`), never $0. History and `@perf` show cost per workspace, turn and session, and per PR.

**Other stats**, each also a section of the `@perf` dashboard:

- compactions: count, auto/manual, context before and after, turns between;
- subagents: count, time, tokens, cost by type (the fan-out cost);
- tokens and cost per skill (a turn's tokens are split between the skills it ran; `--by skills` lists the top);
- per PR: time to green CI (open, first green, merge; read from the PR batch the server already fetches, so no extra `gh` load), review wait (ready, first review, approval), rework (turns, check reruns after a failure, commits after the PR opened) and cost;
- cycle time per work item (workspace created, first commit, PR opened, merged). `--by prs` lists the PRs;
- `--by queue`: check-queue pressure by hour of day (runs, queue depth, waits, and how much of the wait was the `check-queue.max-parallel` cap against the CPU/load gate);
- `--idle`: claims with no turn in `perf.idle-days` days (root `config.yml`, `perf: {idle-days: 7}`, default 7), as icebox candidates (`z` in the sidebar, `overbridge icebox`).

**Time limits.** Every periodic child and server-side `gh`/`git` call has a time limit. The root `config.yml`'s `timeouts` block sets two of them, in seconds: `refresh-seconds` (a top pane's refresh child, default 180) and `git-seconds` (its local `git` queries, default 30). `pass-seconds`, `job-seconds`, `gh-seconds` and `query-seconds` are accepted but have no effect.

**Resource usage series.** The server's usage pass (every 10 s, one process scan) also records, once per `perf.usage-interval-seconds` (root `config.yml`, default 60):

- one `usage-sample` per workspace (resident memory, CPU share, process count);
- one `machine-sample` for the whole machine (CPU, load, memory, swap, PSI where the kernel has it).

They live in `<meta>/usage-history/<workspace>.jsonl`, `@machine.jsonl` and `@limits.jsonl` (each cut to its newest half past 3 MB, so the workspace history is never crowded out). `ob-history` folds them into time-weighted average, p95 and maximum, and time under pressure, never filling in a gap where the server was down. Memory is the sum of each process's resident set, so pages shared between processes count more than once; CPU is the share over the 10 s before the sample.

The Perf tab shows them as the `usage` view (a `top`-style table: memory and CPU now, average, p95 and maximum per workspace, sortable) and the `machine` view (CPU, memory, load and memory-stall sparklines with the time under pressure).

The `@limits` series is Claude's usage limits. Each interval, when the statusline has written `<meta>/limits.json` since the last record (it writes only while a session runs, so an idle machine adds nothing), a `limit-sample` keeps the percent used and the reset time of the session (five-hour) and weekly windows, at about 130 bytes a record. The folds give the average, p95 and peak percent used, the burn rate (percent per hour over the elapsed part of the newest window, unset in its first tenth) and from it the time to the limit and the percent at the reset.

The machine view shows the limits under the machine's rows, and the usage view's detail line shows each window's percent now, peak and burn. `history --by machine` prints them (`--json` under `limits`) and `--by usage` adds the one-line summary. `overbridge history --by usage|machine [--hours n] [--json]` prints the same, and `ob stats export` adds a `usage` line per workspace, a `machine` line and a `limit` line per window ([docs/stats-export.md](stats-export.md)).
**Tool denials.** Every refused tool call is a `denial` record in the workspace's history: when overbridge's guard blocks a call (written by the guard itself), and when Claude's `PostToolUseFailure` hook reports one that the permission classifier, a permission rule or you refused (`source` is `guard`, `classifier`, `permission` or `user`). Claude's wording is matched best effort, so a refusal it words differently counts as an ordinary failure.

- A record has the time, the tool, a stable `rule` id (`guard:<first words of the reason>`, or `<source>:<tool>` for the others), the reason with its paths, hashes and numbers collapsed, and for Bash the command class.
- It never keeps the prompt or the command. For the three sources that are not the guard, the reason is fixed wording rather than Claude's text.
- The Perf tab's **denials** view lists one row per case (source and rule) with its count, workspaces hit and last seen. `w` cycles the window, and the selected row's reason, tools and workspaces show below it.
- The dashboard lists the top cases, `overbridge history --by denials` prints the table (a workspace's own summary has `denied` lines too), and `ob stats export` writes a `denial` line per case (see [docs/stats-export.md](stats-export.md)). Compare a window before and after a guard change to see whether it cut denials.

Claude's Bash calls keep their command label (the program and, for task runners and tools with subcommands, the task such as `bun test`; every other word is dropped) and Skill calls their skill name, so history can say which commands were slow and which skills ran. `--by commands` lists every Bash and check command (kind, runs, total, mean, worst, failures) and `--by total` adds every workspace together.

`overbridge history --by asks` lists every `AskUserQuestion` call: workspace, skill, questions, options, answer, wait and outcome (`answered`, `declined`, `refused` by the guard, or `open`). The hook records them in `<meta>/asks/<workspace>.jsonl` (mode 0600, secrets blanked, newest kept under a size cap). With `OVERBRIDGE_NO_HUMAN_TEXT` set only counts and times are kept. The `audit-history` skill (asks mode) judges which asks were unneeded and proposes a fix for each pattern.

The **Perf** orchestration tab (`overbridge perf`, `p` or `overbridge go perf`; its id is `@perf`) has these views, switched with `v`:

- **dashboard** (home): sessions, turns, where Claude's time went, time in each tool, Bash by kind, checks, skills and the slowest commands across every workspace. `j`/`k` scroll, `g`/`G` jump.
- **sessions** (below).
- **usage** and **machine** (see Resource usage series above).
- **commands**: every Bash and check command with its kind, runs, total, mean and worst time.
- **tool denials** (above), **errors** (see Engine logs and internal errors) and **procs** (running processes per workspace; `t` toggles the tree, `space` expands a group).
- **check queue**, **check runs**, **bash calls**, **repl calls** and **tool calls**.

The dashboard also has a Time per stage section: for each stage of the sidebar's progress bar, how often it was entered, its wall time and share, turns, tokens, cost, checks, and the time spent waiting on CI, reviewers or you. The sidebar records each move between stages in the workspace's history, and the export has a `stage` line per stretch (see [docs/stats-export.md](stats-export.md)).

**Sessions** shows the same per workspace, busiest first: turns, time in turns, the model, tool, permission and user shares, and the check count and time. Below, for the selected workspace: slowest tools and check groups, waits (blocked on the user by prompts and questions, idle, away, tool calls per turn), tokens (input, output, cache write and read, hit rate, mean and peak context) and stages, longest first. `b` switches to one row per repo (check runs, run time, queue wait, failures, and for the selected repo each group's share of its check time and the full command of the slowest). `j`/`k` move, `w` cycles the window (1h, 24h, 7d, all), `r` reloads; it reloads itself every 5 seconds.

`overbridge serve` builds every window and both groupings and keeps them in memory (`POST /refresh/perf`, rebuilt at most every 5 seconds). The tab reads them over the socket and computes the views itself when the server is down. The `audit-history` skill (perf mode) reads this history and recommends where to get time back.

**Call views** read what the hook records about each Bash call, never its text:

| `--by` | shows |
| --- | --- |
| `patterns` | calls grouped by a normalised pattern (programs, subcommands and flag names; every other word becomes a placeholder) |
| `output` | what came back to context, ranked |
| `retries` | whether the call after a failure repeated, tweaked or changed course |
| `repl` | how many Bash calls ran inside a REPL call |
| `chains` | runs of 3+ same-pattern calls in a turn |
| `failures` | failures counted by program and fixed class |
| `scripts` | interpreter calls (`python3`, `node`, …) grouped by interpreter from the script profile: calls, workspaces, how many handle JSON, how many of those also write files (rewrites) and how many only read, calls with no readable body, failures, run times and the imports seen most |

Records without these fields group by label.

`--by blocked` lists the Bash calls that waited rather than worked, by what they waited on: the check queue (a `check` call's queue wait, from its check record), CI (`ci wait`, `--watch`) or you (a permission prompt or question raised during the call).

`--by cache` lists Nx check runs per command: tasks restored from the cache (hit), cache hits whose outputs were already in place (replay) and tasks that ran (miss), the start-up before the first task and whether the Nx daemon was on. Below that, when any check was answered without running, it lists per command how often it ran, reused a pass or replayed a failure (a `check-reuse` record). The Nx table reads the `nx` field of check records, which `overbridge check` fills from the profile Nx writes to `NX_PROFILE`: the check sets that variable, reads the file when the run ends and removes it, and Nx adds a `Performance Profile:` line to the output. A command that runs Nx more than once records only the last run. A run records none when:

- you set `NX_PROFILE` yourself;
- Nx is stopped before it writes the file;
- it runs under Nx's native orchestrator.

`--by jobs` is where the server's periodic passes spend their time. Each pass obd runs (usage, reap, reclaim, priority, export) and each `top sweep` writes one record (job, time, outcome `ok|error`) to `<meta>/job-history/server.jsonl`, a file of its own capped at 1 MB. The periodic child commands record themselves the same way:

| command | job |
| --- | --- |
| `top refresh` | `top-refresh` |
| `worklist refresh` | `worklist-refresh` |
| `silence refresh` | `mention-scan` |
| `decorators run` | `decorators` |

Each record also carries the cpu the process used, the children it started under a limit and the `gh` calls it made. The view gives runs, p50, p95, max, total, the share of the window spent running, timeouts, errors, skips, cpu, children and `gh` calls per job.

`--by context` is where the context grew. At each `Stop` the hook reads the turn's new transcript lines and writes one `context` record: the context size (input, cached and cache-written tokens) before and after the turn, each tool call's size before it (the call that asked for it) and after it (the next call, which holds the result) with the tokens its result added, and the context loads, each with its source.

- The result tokens are the growth between the two calls, less the model's own output and the loads, shared out by result size when calls ran in parallel.
- A load is estimated from its text (about 3.5 characters a token), since the transcript has no count.
- Sources are the startup memory files (`memory`: CLAUDE.md, AGENTS.md and rules, path shortened to `~/`), a nested CLAUDE.md or rule pulled in by reading a folder (`nested`, tied to the call whose result it arrived beside), and the skill list, MCP and agent listings, hook context and session context.
- A record keeps paths of memory files and tool names, never prompt or command text.

The view ranks tools (Bash by pattern) by tokens added and loads by source. The Perf tab shows the same as a `context` column (mean tokens a run added) in the commands view and in the bash, repl and tool calls and check runs views, and `--by calls` prints it per call. Turns without the record show `-`.

`--by hooks` is where the hook processes' time goes. Every `overbridge guard`, `hook` and `ob-hook agent-gate` run writes one record to `<meta>/hook-timing/<ws>.jsonl` (a file of its own capped at 1 MB, so the volume never shortens the Claude history; never the payload). The record holds the hook, Claude's event, the tool name, the time from process start to exit, the boot before its own code ran, and its time in each stage: `stdin`, `config`, `state`, `rules`, `history`, `server`, `refresh`, `wait`.

The view gives p50, p95 and max per hook and event with the stage that dominated the slowest run, the ten slowest runs and the tool calls whose `PreToolUse` never recorded: a hook killed at its timeout, or one that never started, leaves no record, and the `PostToolUse` that follows shows it. `OVERBRIDGE_NO_HOOK_TIMING=1` turns the records off.

**Hook timeouts.** Every tool call runs hooks, and Claude kills one that outlasts its timeout and carries on without it. A killed guard lets the call through, and its `PreToolUse` goes unrecorded (the `--by hooks` view counts those). So the work is kept small and bounded:

- PreToolUse is one process, `overbridge guard --record`: it decides the call, then records it as `overbridge hook` would, so a call starts one runtime, not two. It is `ob-hook guard --record`, a Rust binary. No `ob-hook` on `PATH` writes no hooks (a warning says so).
- The guard entry has a 30 s timeout, the recorder after a tool call 15 s and the turn and session state hooks 60 s, instead of Claude's long default.
- The guard answers by itself after 20 s (`GUARD_DEADLINE_MS`). A call it had already decided keeps that decision. An undecided one goes ahead only when the tool just reads (`Read`, `Glob`, `Grep`, `WebFetch`, `WebSearch`, `TodoWrite`), with a note; Bash, a write and any other tool are blocked. The check itself is synchronous and cannot be cut short, so the deadline covers a payload that never arrives. The record is bounded separately (3 s) and abandoned when slow, since the decision is already made.
- Every server call from a hook has a total deadline, not only an idle timeout (`call` in `crates/obd-client/src/lib.rs`, which also closes the socket), and the agent hook's calls are 500 to 800 ms. The hook and guard read state without its lock, the agent gate's lock is a non-blocking `mkdir` with a stale break, and the wait for the state lock is capped (15 s), under the timeouts above.
- A subagent held by the agent gate for 3 s or more gets a message when it starts (`waited 12s for a free slot`), so a deliberate wait does not look like a hang. The gate's own timeout stays `wait-seconds` + 30 s.

#### Stats export

`ob stats export [--ws name] [--hours n] [--out path|-] [--offline] [--full-commands]` writes the history as JSON lines for the analysis repo (default `.overbridge/export/overbridge-stats.jsonl`, `--out -` for stdout; `--offline` makes no `gh` calls, `--full-commands` keeps whole check command lines).

- The first line is a manifest with `overbridge_export_version`.
- Then, per workspace session, one OTLP/JSON trace request: a span per turn (OpenTelemetry GenAI `invoke_agent`, with token usage, context size and the working/blocked split), a child span per tool call (`execute_tool`) and per wait on the user (`overbridge.wait`, kind `blocked_permission`, `blocked_question`, `idle` or `away`).
- Per `overbridge check` run it writes one [CTRF](https://ctrf.io) report.
- Optional additions (cost, compaction and subagent spans, skill tokens, PR lifecycle, cycle time, queue pressure, idle days) are listed in `docs/stats-export.md`.

Each workspace's trace carries its links: repos, branches, PR numbers, urls, states, merge times and stack layers, and the work items, all read from the claims and the top-panel cache and kept in `.overbridge/links/<ws>.json` so they outlive the workspace (a removal snapshots them, and the merge time comes from `gh pr view`, best effort).

The format is versioned and documented in [docs/stats-export.md](stats-export.md); within a version it only gains fields. The store lives in `ob-history`. `overbridge serve` keeps the default file current unless the root `config.yml` sets `perf: {live-export: false}`. It exports offline at most once a minute after the history changes, and reads `gh` once an hour. `.overbridge/export/status.json` records when the file was written and whether the last attempt failed. See "Live export" in [docs/stats-export.md](stats-export.md).

**PTY host.** `obd` hosts terminal sessions outside any GUI: they keep running when the GUI closes, and the next GUI attaches and replays the screen. It serves them on `<root>/.overbridge/session.sock` and on `/session/*`; one `obd` per root owns that socket, and one session per workspace agent is named `agent-<ws>`. Only the client attached as controller sends input and size; others view. The root `config.yml`'s `pty: {scrollback-kib: 1024}` sets how much output each session keeps for a client that attaches later (default 1024 KiB, at most 8192).

### Artifacts

`overbridge artifacts` lists and shows what a workspace writes for the user besides code. Nothing needs registering for most of it: `crates/ob-work/src/artifacts/scan.rs` scans the places the agent already writes, per workspace.

| kind | found in |
| --- | --- |
| `plan` | plan-mode plans (`.overbridge-plans/` in the agent's folder and each worktree; `@root`'s are in `<meta>/orchestration/plans`) |
| `handoff` | `<ws>/.overbridge/handoffs/` |
| `review` | a mob-review scratch folder (`plan.json` beside `aggregate.json`) in the workspace's `TMPDIR`, shown as a report |
| `check` | the last 10 `overbridge check` runs of the past week, from history |
| `test-plan`, `pr-body`, `scratch` | `.md`/`.txt` files in `TMPDIR` (a name with `test-plan`, `handoff` or `pr-body` picks the kind), and content registered with `artifacts add` into `<meta>/artifacts/<ws>/` |

- `overbridge artifacts ls [--ws name | --all] [--kind k] [--json]`: id, age, kind, source and title, newest first (the current workspace by default).
- `overbridge artifacts view <id> [--raw]`: the artifact rendered for the terminal; `<ws>:<id>` reaches another workspace's.
- `overbridge artifacts add --kind pr-body|test-plan|plan|scratch [--title t] [file|-]`: register content that has no file of its own (the `ship-pr` skill registers each PR body). A title with no heading in the text is added as one.
- `overbridge artifacts viewer [--ws name | --all]`: the overlay a sidebar's `A` opens: a list on the left, the chosen artifact rendered on the right. `j/k`, space/`b` and the wheel scroll, `n/p` pick another, `w` flips between this workspace and all of them, `r` refreshes, `q` closes. On an orchestration tab `A` opens it over every workspace.

### Workspace steps

Each workspace's step list follows the kind of its item: spike, performance, bug or feature, read from the item's labels and
the type of its title (`perf(x): …`). A spike ends at its posted outcome and filed follow-ups; a performance item owes a
before and an after benchmark. The root `config.yml` adds more words per kind:

```yaml
state:
  kinds:
    - { kind: performance, words: [speed] }
```

In the GUI, a sidebar card writes its title in full, then its repos and PR numbers. The ticket, else the first PR, sits under
the state icon, boxed twice with more than one PR; hovering the box lists the ticket and every PR, a stack's bottom first.
In the GUI, a sidebar card draws the owed steps as a meter with a done/total count. The hover card and the workspace's ticket
pane list each one with its state as a shape and colour and one line on what is left.

### Step outcomes

As a step finishes, its tool writes the result to `<meta>/outcomes/<workspace>.json` (mode 0600), kept per repo and
branch and left in place when the workspace is removed. It holds each check command (redacted) with its runs, reused
results, last result and duration, and each receipt with its published URL or a retained copy, waivers and benchmark
runs. It also holds the local review's personas and each finding's severity and disposition; each proposal's kind, file,
reason and decision; and each PR's link, state, review decision and checks, as the top panel last read them.
A missing section means nothing was recorded. Bounds: 200 records and 200 MiB in all, the longest untouched going
first; retained files up to 5 MiB each and 20 MiB a workspace.

### Repos screen

The GUI's Repos screen (F5, or a click on main CI in the status bar) lists the main CI the status bar holds, for the repos
workspaces claim: its state, how many checks failed, are running or went unread, the commit and when it was read. A click on a repo opens the run that needs a look.

Agents read the same watch data, for every registered GitHub repo, with `overbridge ci main [repo] [--logs]` (the `main_ci` tool), which adds how long main
has been red, the head commit's PR and each failed check's job. A first `gh run list --branch main` is answered once with
that command.

### Finished screen

The GUI's Finished screen (F8) lists the removed workspaces that left a record, newest first, each with how it ended and
when. Removing a workspace records its ending: merged, or why it ended with no PR. The summary of the picked one lists
every step with its state and reason, what the step produced, its retained screenshots and its links. A step with no
state reads "not recorded". Up and down move the selection.

### Tab sidebar

`overbridge sidebar` is the pane down the left of every tab. It lists each workspace with:

- an agent state icon: 󰎔 empty (just started or cleared), 󰒲 idle, 󰓦 busy, 󰄬 done, 󰔟 done with background shells still running, 󰋗 blocked on you (a permission prompt or question), 󰅙 ended, `·` unknown;
- its item id and title when cached (`ENG-1234: add dark mode`, GitHub ids as `#12: ...`, no conventional-commit prefix), else the workspace name;
- its number in tab order (`⌥1` to `⌥9`, then `10` and up). Only workspaces have numbers, so `⌥1` is the first workspace.

Each tab runs its own copy and marks its own tab.

Under each title a status line reads `■■│■▪■□│… time status · stage · detail`: the bar, the time in the state, the state in words, then the stage. It is led by the workspace's check queue class icon under the agent glyph (see [Check queue](#check-queue)). The state words are the server's headline for the workspace, else `empty`, `idle`, `working`, `needs input`, `finished`, `background tasks`, `ended` or `no session`.

The bar shows where the work is in its lifecycle (`crates/ob-state/src/progress.rs`), one cell per stage, with a fix cell after each gate that can find problems:

| group | stages |
| --- | --- |
| local | plan, implement, local check, check fixes, mob review, review fixes |
| remote | PR, CI, CI fixes |
| people | AI review, AI fixes, human review, human fixes |
| land | sync main, mergeable, merged |

| cell | meaning |
| --- | --- |
| green `■` | done |
| green `▪` | fix cell whose gate found nothing |
| yellow | running, or being fixed while the agent works |
| red | failed |
| grey `□` | not reached |
| grey `▪` | skipped or does not apply |

The whole bar turns cyan once the PR is mergeable and purple once it has merged.

After the bar come the current stage and one detail, such as `check fixes · lint`, `AI fixes · CodeRabbit` or `implement · 2/3`. A stacked PR adds `(stack n/m)`. With several claimed PRs, the least advanced one decides. On a stack line each layer carries the group its PR has reached: `stack 12●·[13]◑·14◕` (◑ remote, ◕ people, ● land).

Where the stages come from:

- PR stages come from the top cache.
- Human review reads GitHub's `reviewDecision` and the unresolved threads people opened.
- CI fixes count as done once a later head goes green after a failure.
- Sync main fails on a conflict, or when the repo requires the branch to be up to date and it is behind.
- Before a PR exists, the workspace's Claude records the phase with `overbridge phase <plan|implement|mob-review> [--stack n/m]` (the dev-loop skills do), stored in `<meta>/phase/<ws>.json`.
- `overbridge check` records each command group's last pass and failure, `review aggregate` the panel's findings and `review mark` when the fixes are in, all in `<meta>/progress/<ws>.json`. `overbridge phase plan` and a re-bind clear it, since those start new work.

A card with one claimed PR drops the PR chips, which the bar replaces; a card with several keeps them. A cleaned-up workspace has no card. Errors, failed removals, kept-by-the-sweep and unsaved-work notes replace the line.

Each workspace's Claude session is named after it (`claude --name <ws>`), so the orchestrator's `ListAgents` and `SendMessage` address it by workspace name. `overbridge ahead [--json]` lists workspaces whose branch holds commits main lacks. The orchestrator's `whip --revisit` mode uses it to ask each one's Claude whether those commits are still relevant.

`overbridge whip plan [--json] [--draft-hold-hours N]` (Rust, `crates/ob-work/src/whip_plan.rs`) is the whip skill's table. Per workspace it gives a send or skip verdict with the findings (proposals waiting, draft, conflicts, review feedback, behind, red build, uncommitted, commits with no PR, item not shipped) or the skip reason, from the state file, git and one cached `pr-state` per repo. It sends nothing.

The guard also allows `git worktree list` and `git checkout --ours|--theirs <file>`, which change no branch.

Four audited commands give an agent the few privileged actions it needs. Each is narrower than the `gh` or `git` call it replaces and acts only for the workspace it is bound to (an `OVERBRIDGE_NAME` that disagrees with the folder it runs in is refused). Each run, refused ones included, is logged to the workspace's history as an `audit` record.

- `overbridge repo unlock [repo]` clears a stale `index.lock` that a dead git left in the shared bare repo.
  - It takes no path. It can remove only `index.lock` in the git dir of this workspace's own worktree of that repo (found from the worktree's `.git` file, checked from both ends, without running git).
  - It removes it only when it is a plain file older than 60 s and no git process holds that worktree: none has its working directory, command line or `GIT_DIR`/`GIT_INDEX_FILE`/`GIT_WORK_TREE` there. A git whose working directory cannot be read counts as holding it (macOS cannot read it, so a running git there always blocks).
  - It re-checks just before the unlink.
- `overbridge plan page <plan.json> [--check]` checks a plan manifest and writes `plan.html` beside it, for the agent to publish as an artifact. It refuses a `goal`, `architecture` or `pattern` that is empty or too long to skim, and open questions. It also refuses a `ui` change with no design, an `api` or `db` change with no example, and a `perf` change with no baseline of at least three runs. The manifest's files must sit in the workspace or its scratch folder.
- `overbridge pr receipts <repo> <manifest.json> [--pr n] [--check]` checks the evidence a PR owes and publishes it. The manifest lists entries of kind `screenshot`, `recording`, `perf`, `transcript` or `diagram` ([format](../plugin/skills/ship-pr/receipts.md)).
  - It is refused while an entry has no evidence, an entry marked `changed` has no `before`, a benchmark has under three runs a side, misses a target or improves no metric, or a file looks like it holds a credential. `waived` records the user's acceptance of a gap. `--check` only reports.
  - Publishing writes the `receipts` [pull request artifact](https://docs.github.com/en/pull-requests/reference/pull-request-artifacts), adds `receipts-interactive` (side by side, swipe, fade and changed pixels in green) for still-image pairs up to 1.5 MiB in total, links it from the body beside each new still, and puts screenshots, recordings and benchmarks in the PR body at the `<!-- receipts -->` marker or over an earlier block.
  - It needs `pr-artifacts: true` in the repo's config, the [gh-pr-artifact](https://github.com/github/gh-pr-artifact) extension and the Pull Request Artifacts preview on your account.
  - Only files from this workspace or its scratch folder are sent, only to a PR this workspace claims. A review environment is refused.
- `overbridge pr reply <thread-id> (--body t | --body-file f|-)` and `overbridge pr resolve <thread-id>` answer or resolve a review thread.
  - The thread must be on a PR this workspace claims (a stack's other layers included), opened by a bot, and hold only bots' comments and the signed-in user's own earlier replies. A thread a person wrote in is refused.
  - A review environment's workspace is refused outright. The history record keeps the thread and the reply's length, not its text.
- `overbridge scratch-tree <repo> <rev>` adds a detached worktree of a repo the workspace holds, under its scratch folder (`<meta>/tmp/<ws>/scratch`, its `TMPDIR`), for before/after measurements.
  - `rev` is one plain ref or sha that must resolve to a commit. Repo hooks do not run. At most five exist at a time.
  - `scratch-tree ls` lists them and `scratch-tree rm <path>` removes one (only a direct child of that folder). Removing the workspace unregisters them from the shared clone first.

**Moving between tabs.**

- Up/Down or `j`/`k` step to the neighbouring tab. A click picks a row and focuses its Claude pane.
- A tab's number jumps to it. A digit that could start a two-digit number waits 0.6 s for a second one, so with 14 tabs `1` then `2` goes to tab 12 and `1` alone goes to tab 1. If you leave the tab some other way while a digit waits, the digit is dropped.
- Left/Right or `h`/`l` go back and forward through the tabs visited from the sidebar, like a browser. Every tab's sidebar shares one history per tmux session (`<meta>/sidebar-history/<session>.json`). Tabs closed since are skipped, and a failed switch leaves it as it was. Switches made outside the sidebar (tmux keys, `overbridge next`, `overbridge go`) are not recorded.
- `p` jumps to the `@perf` tab (also `overbridge go perf`, or its number).

**Agent gate.** Claude's `Agent` tool runs a hook, `ob-hook agent-gate`, that paces subagents across every workspace, because a mob review in each of several workspaces would otherwise start a dozen at once. A new subagent waits while `max-running` subagents run on the machine (default 6) or every core is over `max-cpu-percent` busy (default 85). After `wait-seconds` (default 600) it is refused, and Claude starts it again later. One subagent always starts on an idle machine. Set the limits in the root `config.yml` under `agent-gate`, or set `agent-gate: false` to turn the gate off.

The guard also makes agents run build, lint, type and test tools through `overbridge check`, so subagents queue with every other check. It blocks a Bash call that runs one of the root `guard.require-check` programs directly, or through `npx`, `bunx`, `pnpm` or `yarn`.

- The default list is `tsc`, `vue-tsc`, `eslint`, `oxlint`, `vitest`, `jest`, `nx`, `playwright`, `ng`, `ngc`, `ng-packagr`, `karma`, `cypress`, `webpack`, `vite`, `esbuild`, `rollup`, `rspack`, `turbo`, `storybook` and `bun test`. An empty list turns the rule off.
- `guard.require-check-scripts` does the same for package scripts (`pnpm build`, `npm run test:unit`): by default `build`, `test`, `lint`, `typecheck`, `e2e`, `compile`, `check`, `verify`, `ci` and `tsc`.
- The guard sees through `sh -c`, `env`, `timeout`/`nice`/`sudo`, `direnv exec`, `overbridge shell`, `nix develop -c`, `nix-shell --run`, `devenv shell --`, `mise exec --`, `corepack`, the package runners (`npx`, `bunx`, `pnpm dlx`/`exec`, `bun x`, `npm exec`) and `node <script>` (`node node_modules/.bin/ngc`).
- The block message gives the exact command to run, in the repo the call ran in: `overbridge check <repo> -- nx run web:test --include=a.spec.ts` (the runner and package manager dropped, since a check runs package bins by name), or for a build target `overbridge check <repo> --graph-build build -p a,b`. A runner of something that is not a compile is still refused as a runner.
- A server or watcher cannot stay up under `overbridge check` (it is killed at the time limit): run it with `overbridge app`.

`guard.browser-mcp: true` (default `false`) lets a workspace agent drive its own browser panel:

- Its MCP config gains a `chrome-devtools` server (`overbridge browser mcp`, which runs `chrome-devtools-mcp`, or the program in `OVERBRIDGE_CHROME_DEVTOOLS_MCP`, against the panel's debugging pipe through a per-workspace socket). With it off, the guard blocks every `mcp__chrome-devtools__*` call.
- The panel is the one `overbridge browser open` started. The agent can neither open nor close it, and DevTools requests that would close or crash it are answered and dropped.

Each workspace's top panel puts its usage in the top border after the task name: CPU, memory, processes and running
subagents from the last sample, then the server's CPU and memory. `server down` means the last sample found no server,
and `server not sampling` means there is no sample from the last 30 s, so the server is down or unreachable.

**Procs** is an htop-style process view: one row per workspace with its process count, CPU share, a CPU meter and resident memory, plus rows for the orchestration tabs, the session's shared panes and the server. Two kinds of row are red and sit on top whatever the sort:

- a **stray** session: the live session does not reach it, so `overbridge reap` ends it;
- a **gone** workspace: processes of a workspace that state no longer lists.

Space opens a row's process tree, with the subagents its Claude is running under it, and `t` opens every tree. `s` sorts by CPU, memory or name. While the view is focused it samples every 2 s. Otherwise it shows the server's last sample, taken every 10 s; with the server down, usage is not measured. CPU is the share of one core used since the last sample. `overbridge usage` prints the same groups (`--json` for the groups with their trees).

**Removing and iceboxing.** `z` iceboxes the sidebar's own workspace (see Icebox); the Work tab's iceboxed view thaws it. `d` pressed twice within 5 s kills the sidebar's own workspace: it is removed like Cleanup but whatever its state, so uncommitted changes and unpushed commits are lost. An orchestration tab refuses it.

The new tab's sidebar takes focus so stepping continues. The list scrolls to keep the current tab visible. Long titles wrap under their text (up to three rows).

The sidebar has two frames. The **Orchestration** frame is on top, lists the orchestration tabs and does not scroll. Its cards have no number and no agent glyph: Orchestrator (`@root`), Work (`@work`), PRs (`@prs`), Requests (`@requests`), Local review (`@local-review`), Perf (`@perf`) and Explore (`@explore`). Each list tab shows its count and a badge line. The Orchestrator card is one line: its state and its last turn, such as `Orchestrator  finished 4m · last turn 2m14s · 3 edits`.
The Orchestrator tab runs Claude in the overbridge root (`$OVERBRIDGE_ROOT`, `~/workspaces` by default). That Claude coordinates and doesn't do the work itself.

- It loads the agent-state hooks and a guard through `claude --settings <meta>/orchestration/@root.settings.json`, and gets a brief through `--append-system-prompt`.
- The guard lets it read anything, run read-only `git` and `gh` commands, check status, and start or remove workspaces. It blocks file edits, branch changes, commits, pushes, and changes to PRs and issues, and tells Claude to start a workspace instead. The one file write it allows is a plan-mode plan: `plansDirectory` in its settings is `<meta>/orchestration/plans`.
- When you ask it for a task, it runs `overbridge start` with your request as `--prompt`, and the new workspace's Claude does the work.
- When you ask it to pick up, fix or resolve a PR (`/pickup #127`, "there's a conflict on PR 127"), it first checks `overbridge status --all` for a workspace that claims the PR's head branch. If one exists, it sends that workspace's Claude `/pickup #<pr> <the rest of your request>` with `SendMessage` (asking to be told when it goes idle) instead of opening a duplicate workspace. Only when no workspace holds the branch does it run `overbridge start ... --prompt '/pickup #<pr> ...'`.
- `/whip` messages every workspace whose work is outstanding to continue. `/whip --revisit` asks the Claude of every workspace whose branch is ahead of main whether its commits are still relevant. `/cleanup` finds the workspaces that can go (see [Claude Code plugin](#claude-code-plugin)).

The **Workspaces** frame is below it. Up, down, clicks and `overbridge next` treat both frames as one list. Digits count the workspaces only, so `1` goes to the first workspace.

`s` cycles the workspace order:

- a-z (the default);
- by status (faults, then agents that want you, then Working, then the rest);
- by age (longest in its state first).

The mode shows in the Workspaces title. Every mode ends in the workspace name, so the order never shifts between redraws, and the Orchestration tabs stay first. Digits typed in the sidebar follow the order shown. The multiplexer's `⌥1`-`⌥9` keys follow tab position, so they match only in a-z order when tabs were opened in name order. In the reviews table of `@prs`, `s` cycles the same three orders (by status by default: conflicts first).

When a decorator gives cards a sort (see [Decorators](#decorators)), `s` also steps through one order per such decorator, and `b` switches the Workspaces frame between its state groups and each decorator's groups. With no decorator giving groups, `b` does nothing.

**State groups.** The Workspaces frame heads its cards by lifecycle state, each header with its count, in these blocks. A workspace in two states sits in the first group listed, so open comment proposals put it under Comment proposals even while its agent works.

| block | groups, in order |
| --- | --- |
| Needs you | comment proposals, needs input (a permission or a question), plan to approve, requests, stuck (a failed read, a kept merge, unsaved work or a stalled stop), review ready (a local review, a mergeable PR), CI failing, conflict, changes requested |
| Active | Working (Claude or a subagent is working, or fixing a failure), waiting on checks (a queued or running check or CI, including a turn blocked on `overbridge check`), waiting on others (a reviewer, the merge queue, a draft, a background shell, a mob review with no one working) |
| Quiet | idle (an agent at rest, a watched PR), done (merged, closed, marked for cleanup) |

- CI failing and conflict head a card only while nothing is under way (no working agent, background shell, local check or CI run); otherwise the card sits under Active.
- Inside a group the workspace waiting longest on you comes first, then the name.
- Orchestration tabs stay pinned above the groups and review environments below them. The focused view hides the active block.
- `c` folds the selected workspace's group to its first card (its header then reads `Working (3) ▸`) or opens it again. The choice is kept in `<meta>/sidebar-groups.json`, and a group that gains a card opens again. The GUI folds with `c` too, for the session.
- The order changes only when a workspace's state does, so a refresh never moves the selected workspace, which both sidebars track by name.
- The server's `GET /view/sidebar` rows carry each workspace's `group` and `waitingSince`. The GUI lists iceboxed workspaces last under Iceboxed. A row of an iceboxed or pressure-stopped workspace carries `hold`: the GUI draws its reason on the card and hover card, and above the workspace's pane with links to what it waits on and, unless the processes are only stopped, a Thaw button.

Orchestration tab names start with `@`, which a workspace name can't, so an orchestration tab's state and sidebar files never share a name with a workspace's.

An orchestration tab always stays open. `overbridge rm @root` refuses it, and Cleanup never offers it. When its Claude session ends, a fresh one starts in the same pane; a session that keeps exiting within a few seconds waits a little longer each time (up to 30s). When the tab is closed, the next sidebar poll opens it again at the front and returns focus to the tab you were on. A lock in `<meta>/orchestration/@root.reopen.lock` makes sure only one sidebar reopens it.

**Keys.** Every list pane shares one key table (`crates/ob-life/src/keys.rs`), so a key means the same thing in the sidebar, `@prs`,
`@work` (and its iceboxed view), `@perf` (and its check views) and the explore repo list. A pane answers only to the actions it has,
and its footer legend is built from the same table.

| Key | Action | Key | Action |
|---|---|---|---|
| `j`/`k`, `↑`/`↓` | move | `o` | open in browser |
| `g` / `G` | top / bottom | `x` | silence / un-silence |
| `⏎` | primary action on the row | `d` | kill (asks again) |
| `l`, `→` | drill in | `z` | icebox / thaw |
| `esc`, `h`, `←` | back, cancel, clear filter | `r` | refresh |
| `/` | filter | `␣` | expand (a stack in `@prs`) |
| `s` | cycle sort | `q` | quit |
| `<` / `>`, `[` / `]` | sort column left / right (Perf tables, Work) | `S` | flip ascending / descending (Perf tables, Work) |
| `v` | cycle view | `a` | sidebar: next tab that needs you |
| `f` | cycle source filter (sidebar: focus, hiding Working, tooling, checking and watched workspaces) | `n` | new (sidebar: workspace; `@work`: start item) |

**Sorting Perf tables and the Work list.** In the Perf tab, the sessions view (by session or repo), the check queue, check runs and the Bash, REPL and tool calls sort by any column. The dashboard tables and the other views keep a fixed order.

- `<`/`>` (or `[`/`]`) move the sort column and `S` flips the direction.
- The sorted column's header shows ▲ or ▼.
- In the check queue the first column (`#`) is queue order; `K`/`J`/`T`/`B` move a check only while it is sorted that way.

The Work tab (`@work`) sorts the same way. It starts in its ranked order, and `s` steps through epic, priority and item, then back to that ranked list with its plain title.

- By epic: tickets group under their epic's title (A to Z, those with none last) and keep their rank inside each group. The step is skipped when no ticket has an epic.
- By priority: tickets order by their priority field (p0 first, none last), then by priority class (see Check queue's Priority), regardless of readiness. Priority is a sort, not a column, so no header cell is marked.
- `<`/`>` reach every printed column (`#`, ready, stream, item, epic, title) and `S` flips the direction of any sort. Equal values keep their rank.

The frame's title names the sort (`Work · by epic ▲`), which matters for priority and when the pane is too narrow for the epic column. The choice lasts while the pane runs. The iceboxed view (`v`) and a ticket's detail keep their own keys.

**Pressing a top panel button while Claude has the keyboard.** The multiplexer takes one chord, the leader
(`Ctrl+Space`; set `[keys] leader = "alt-x"` in `repos.toml` for another), before Claude sees it. The next key is a
button key of the panel (`i p u w c e t D C b m y`, `1`-`9`, plus `r` and `o`) and runs `overbridge top press <key>`,
which hands the key to the panel of the current tab through `<meta>/top-press/`. Any other key cancels. tmux gets the
bindings in its generated config. `overbridge keys` prints the table and the leader.

Pane-only keys: `K`/`J`/`T`/`B` reorder a waiting check, `w` cycles the `@perf` window and `b` its grouping.

**PRs tab.** `@prs` lists GitHub PRs through `gh search` in two tables, one above the other: the open PRs you opened, then the open PRs waiting for your review.

- `j`/`k` move, and moving past the last row of one table goes on into the other. `tab` jumps between them.
- `o` opens the PR in a browser, and `r` refreshes the table the cursor is in. Each table also refreshes every minute.
- When both tables fit, the reviews table takes the space left; when they don't, a table that needs less than half the pane keeps what it needs and the other scrolls.

**Stacked PRs.** A PR whose base branch is the head branch of another PR in the same table sits on top of it, so a `gh stack`, or any chain of PRs built on each other, shows as one row: its bottom PR, the one closest to the default branch, marked `▸ 3` for a stack of three.

- That row sums up the whole stack: the worst CI of any layer, a conflict or change request in any layer, every layer's threads and failed checks, and the newest update. So in `@prs` the stack sits in the section of its most urgent layer.
- `␣` expands it: each layer then shows as itself, bottom first, the ones above indented with `├`/`└`. `␣` again folds it.
- Keys such as `m` merge act on the bottom PR, and `x` silences every layer together.
- A fork's PR, or a head branch two listed PRs share, holds no stack up.
- Linking stacks costs no extra `gh` call, since each read asks for the PR's base branch too.

`@prs` splits your PRs into sections by stage, most urgent first: Conflicting, Checks failing, Changes requested (a review, or unresolved threads opened by people), Behind base, Draft, Checks running, Needs review, Ready to merge, Merge queue (in GitHub's queue) and Merged (the last day). Each row's `next` column says what to do (`fix conflicts`, `rerun or fix CI`, `reply to 2 threads`, `update branch`, `mark ready`, `wait: CI`, `request review`, `wait: reviewer`, `merge`), coloured when the step is yours and dim when you are waiting.

The footer lists the keys the selected row allows. A key a stage does not allow does nothing, so a draft or red PR cannot be merged from here.

| key | action |
| --- | --- |
| `m` | merge: asks `y` to confirm, then merges only the commit the row showed, with the repo's first allowed method (squash, merge, rebase) |
| `y` | mark ready |
| `u` | update branch |
| `R` | rerun the failed workflow runs |
| `A` | turn auto-merge on, or off when it is on; the row then reads `+auto`, in the section of whatever still blocks it |
| `w` | pause or resume the watch on the PR |
| `W` | wake the workspace that holds the PR |

Each runs `overbridge prs act <action> <owner/repo#n>` in a child, so the pane keeps drawing, then re-reads the list.

On a PR in a stack:

- `ready` and `no-auto` act on every layer, bottom first, and stop at the first layer that fails.
- `merge` and `auto` act on the bottom layer only: a layer above merged early would land in its parent's branch and never reach the default one.
- A PR whose base branch has already merged is not merged there. When that branch's one merged PR went to the default branch and the branch has not moved since, `merge` and `auto` move the PR to the default branch: refresh, then run the action again. Otherwise they change nothing and say why.
- Only the layer you pressed is pinned to the commit the row showed; the others use the head read when the stack was looked up.
- A PR from a fork never joins a stack, and a lookup that fails or fills a page of 200 open PRs acts on nothing.

The sidebar card shows a count per stage (`󰉁1 󰅙2 󰗠1`) instead of an icon per PR. `github-orgs` in the root `config.yml` limits both to some owners, so each machine can differ:

```yaml
# <root>/config.yml
github-orgs: [DavidDudson]   # a work machine: [megaport]; leave out for every owner
```

**Every open PR gets a decision.** `overbridge prs triage` reads the `@prs` list and gives each open PR one decision:

| decision | meaning |
| --- | --- |
| `silenced` | you silenced it, so it needs nothing |
| `claimed` | names the workspace that holds it, stack layers included |
| `watched` | the watch reopens its workspace when a trigger fires |
| `waiting` | CI, a reviewer or the merge queue has the next step |
| `pickup` | needs you and nothing holds it |
| `unregistered` | the same as `pickup`, in a repo with no `overbridge repo add` |

Each run writes to `<meta>/pr-triage.json` the decisions, each PR's head commit, when the list was read (`listAt`) and the read error when the list could not be refreshed. `--json` prints the record, and `--cached` skips the refresh.

- The orchestrator runs it as its first message each time its tab opens, and asks which `pickup` PRs to start.
- `/whip` runs it too and starts a workspace for each `pickup` PR, but starts none when the record has an error, since a stale list can name a PR that has merged since.
- The record also lists `duplicates`: a workspace whose PRs another workspace holds as well, such as single-PR `pr-2795` beside a `pr-2799` stack that covers it, or a second workspace on a PR a `watch-*` workspace holds. The keeper is the workspace a watch entry names, then the larger claim, then an active agent over an idle one. Each is printed as a `duplicate` line with whether it is idle, and never nudged. `overbridge watch ls` lists them too.

The reviews table has two sections with the same columns: reviews asked of you directly, and reviews asked of a team of yours
(the `asked via` column names the team). Each row shows merge state (a conflict is red and pulses), CI, and Copilot and
CodeRabbit status (a spinner while a reviewer is working, `󰆈 n` for its unresolved threads, `󰜺` when rate limited).
The sidebar card shows the count and one icon per PR, worst first: 󰉁 conflict, 󰀨 changes requested, 󰅙 checks failing,
󰦖 waiting, 󰝦 draft, 󰗠 ready. The sidebar's `motion = "off"` stops the pulse. The list comes from one GraphQL search per
owner in `github-orgs`, so a refresh costs one `gh` call per owner plus one for your login.

**Review environments.** With `review-env.enabled: true` (off by default), each PR whose review is asked of you directly gets its own workspace, `review-<repo>-<n>`, under a Reviews header in the sidebar. A team request gets one only with `review-env.include-teams`, and a draft never.

- Every minute, the same tick as the watch reads the review list, checks the PR out and starts an agent that runs `mob-review` in hold mode. It edits, pushes and posts nothing, and keeps its aggregated findings with `overbridge review hold` in `<meta>/review-held/`.
- When the PR head moves, the agent is told to review again. When the request is gone after you posted or approved, the workspace is removed.
- At most `review-env.max-active` are open at once.
- The guard blocks every `gh` write in a review environment, and `overbridge review post|approve|toggle|dismiss` is yours alone.

The reviews table has a `review` column for them (`● 2/5`: five findings held, two will be sent). On the selected row:

- `v` opens the diff viewer, with each file's held findings above it (◆ sent, ◇ toggled off).
- `P` opens the post checklist: `␣` toggles a finding, `a` all of them, `c` picks comment or request changes, `⏎` goes to
  a confirm step and `y` sends the kept findings as one GitHub review. A line GitHub refuses (not in the diff) sends
  that review again with every finding in its body.
- `A` approves, after a confirm step. It sends the summary only.
- `X` dismisses the request: the workspace is removed and no environment opens for it again.

The same from a shell: `overbridge review show|toggle|post|approve|dismiss [--ws <name>]` (`--dry-run` prints the payload).
A post refuses when the PR has new commits since the feedback was prepared, unless `--force`.

```yaml
# <root>/config.yml
review-env:
  enabled: true        # default false: opt in
  max-active: 3        # review workspaces open at once
  include-teams: false # also requests made of your teams
```

**Silencing.** `x` in `@prs` or `@work` silences the selected item, and `x` again brings it back.

- A silenced item stays in its list, dim and marked 󰂛, but its sidebar card leaves it out of the count and icons.
- A review asked only of a team of yours starts silenced.
- A comment that mentions you (`@<your login>`) after the silence started lifts it. After each list refresh, `overbridge silence refresh` reads the comments, review bodies and review comments of every silenced GitHub item in one `gh api graphql` call per 20 items, at most every 30 seconds. It does not read mentions on Jira items.
- Silences live in `<meta>/silenced.json`, keyed by URL. The next toggle drops every entry whose item has left all three lists.
- `overbridge silence` lists what is silenced now, and `overbridge silence toggle <url>` flips one item from a shell.

Under the list, up to three rows show workspaces being removed or removed in the last hour (see **Seeing what was
removed** above). Below them, while the [check queue](#check-queue) is busy, a `checks: n running · n queued` row, then a `▶` row for each running command shows its
workspace and how long it has run, and a `⧗` row lists the workspaces waiting.

The width (default 60) comes from the global config:

```toml
# repos.toml
[sidebar]
width = 60                # 12 to 200
motion = "while-active"   # or "off"
frame-ms = 1000           # how long each busy clock frame shows
layout = "auto"           # auto, compact or wide
```

With `motion = "while-active"` (the default), cards move as follows:

- a card's 󰓦 becomes a clock hand turning a quarter each second, only while its agent is working;
- a waiting card pulses to a bell, background work to a full hourglass, ended work with unsaved changes to a flash;
- a PR chip with a merge conflict pulses.

Motion is computed from the clock when the frame is drawn, so it adds no polling, timer or file read. It moves at the sidebar's existing redraw rate (once a second on the focused tab, slower on hidden ones), and the sidebar still writes only frames that changed. `frame-ms` sets how long each clock frame shows. `off` keeps every glyph still. The setting is read when the pane starts; a bad value shows in the footer and the glyph stays still.

`overbridge gui` opens the native window (`ob-gui`: `OVERBRIDGE_GUI_BIN`, else beside an absolute `OVERBRIDGE_SELF`, else on `PATH`); set `[gui] default` to make it the default. It is off until you turn it on, and tmux
stays the default interface:

```toml
# repos.toml
[gui]
enabled = false           # true lets `overbridge gui` open the window
theme = "daylight"        # optional: darcula (default), daylight, contrast, or the path of a theme file, such as
                          # {"base": "daylight", "deck": "#ffffff", "ansi_1": "#a00000"}

[keys]
leader = "ctrl-space"     # the window takes the same leader chord as tmux: then a top panel button key presses that button of the open tab; "off" binds none
```

In the window, Alt+Space goes to the next item that needs you, again for the one after. Many desktops take Alt+Space for a window menu or launcher; unbind it there. Leave `leader` off `alt-space` too: the window reads the leader first, so the jump would have no key. In the window, `z` iceboxes the selected workspace (thaws an iceboxed one) and `d` then `d` kills it; any other key between the two presses cancels the kill. The cursor of the focused terminal pane blinks unless `cursor-blink` is `false`; other panes show a hollow one. The window keeps at most `pane-cap` terminal panes and as many diffs (1 by default, so only what was last on screen), dropping the least recently used; the program in a dropped terminal keeps running and is replayed when you return. Editors and diffs with unsent comments stay. The widest the list and the tallest the top pane get are `list-width` and `top-height` (pixels) in the `gui-views` section of the root `config.yml`; in a wide window the list also stops short of the room both sides of the Claude and diff split need. A window 1100 pixels wide or less caps the expanded list at 272. A line above the agent terminal gives the turn count and the current turn; Alt-N, or a click on it, opens the turns drawer under it with the latest three turns (`a` shows all). Each row has the prompt, time, context added as a share of the context window, tool calls, checks and diff size; an expanded turn says how much of the window is in use after it. With no context reading for the workspace, both are token counts. Moving the selection to a turn or a file moves a diff that is on screen to it. `space` shows a turn's files by repo, `enter` shows the diff, `e` opens the editor, `t` lists category totals, `m` and `c` switch the diff between everything and focused and add context, and `escape` closes. The window does not go under 800x500.

Drag the line between the agent and the diff to set their widths; the agent keeps at least 360 pixels and the diff 320. A double click restores the default. The widths are kept as shares of the window in `<meta>/gui-layout.json`, one layout for every workspace. With less than 680 pixels beside the workspace list (a window under 952 pixels with the list at 272), it shows one side at a time.

Each side's header has a button to maximize it and one to hide it, whatever it shows (a left side under 640 pixels leaves its two to the right side's header). Maximizing one side and hiding the other leave the same thing on screen: one side alone, with a thin rail where the hidden one was to show it again. Alt-D hides or shows the diff (on the left side, a first press gives it the keyboard), Alt-A Claude's side (the left one when neither side shows Claude), and Alt-Z maximizes the side with the keyboard or restores both. The choice is one for every workspace and is kept in `<meta>/gui-layout.json`, so it survives a restart. A narrow window leaves it as it was.

Each sidebar pane pings the server (`GET /sweep`, which starts it when it is down) on its first poll and then every `presence.every` (10s), waiting `presence.timeout` (5s) for the answer. Set these in the root `config.yml`'s `sidebar-run: {presence: {...}}` section (reference: `docs/config-sections-reference.md`).

A narrow pane (under 36 columns) under `auto`, or `layout = "compact"`, draws compact cards in the Workspaces frame: one
row per workspace with its item id (the workspace name when it has no item) and the progress bar, and no title, status
row or stack lines. The id's colour still marks a card that waits for you or has a problem. `wide` always draws the full
card. Orchestration cards are always full.

`v` flips the Workspaces cards between compact and wide in every tab's sidebar. The choice is kept in
`<meta>/sidebar-layout.json` and wins over `layout`. When a press lands on what `layout` would draw anyway, the file is
removed and `layout` applies again.

Space expands this tab's card: the whole title, its PR numbers, the CI state and the last three tool calls (read from
the end of the history file, only while expanded). Space again collapses it.

`n` opens a one-line prompt at the foot of the sidebar, with its keys shown when there is room. Type `<repo> <id>`, such as `overbridge 79` or
`web-monorepo ENG-123`. If the tab's workspace holds one repo, the id alone is enough; otherwise the prompt asks for
the repo next. Enter runs `overbridge start`, which opens the item's workspace in a new background tab, or switches to its tab if
it already has one. Esc cancels. While the prompt is open, every key goes into it. If the start fails (unknown repo,
item not found, or a refused claim), the footer shows the error until you press another key.

At the foot sit Claude's usage limits (5-hour, Weekly), coloured green, yellow or red by
projected usage at reset, and nothing else. A prompt, a running start or icebox, or an error takes one row below them
while it lasts. Claude's statusline script writes them to
`<meta>/limits.json` as `{"at": <ms>, "fiveHour": {"pct", "resetsAt"}, "weekly": {...}}` (`resetsAt` in epoch
seconds); unknown or over six hours old shows `–`.

A busy card also shows a context gauge, `working ▕███░░▏62%`, with `↻` for 30 minutes after a compaction. Claude's
statusline writes the percent to `<meta>/context/<ws>.json` as `{"at": <ms>, "pct": 62}` (the sidebar reads it only while under ten
minutes old). The turns drawer takes the window size from `"window"` (tokens) when the file has it, else estimates 200k or 1M from
`pct` when the reading is within a minute of the last turn's end. The selected card shows a last-turn receipt (`last turn 2m14s · 3 edits · 1 error`) from
`<meta>/agent/<ws>.turn.json`, which the agent hook updates only on a prompt, an edit tool, a failure, a stop or a
compaction. Both files are read mtime-cached; the sidebar never reads the history.

`overbridge next` (the `a` key in the sidebar, and a tmux binding) goes to the next tab that needs you:
pending comment proposals first, then waiting for input, then finished, then finished with background tasks running, cycling from the current tab.

`overbridge go <n>|<name>|next|prev` switches tab by its sidebar number (`go 1` is the first workspace, like `⌥1`), by name (`go root` is the Orchestrator),
or to the neighbouring tab (wrapping), and lands on that tab's Claude pane. It works from outside the session too,
so a window-manager key (say Hyprland `SUPER+ALT+<n>`) can be bound to it: without `$TMUX` it targets the session by
name, `$OVERBRIDGE_SESSION` or `workspaces`.
#### Agent state

Each workspace's `.claude/settings.json` registers `overbridge hook` for `SessionStart`, `UserPromptSubmit`, `PostToolUse`, `PostToolUseFailure`, `PostToolBatch`, `Notification`, `PermissionRequest`, `PermissionDenied`, `Interrupt`, `SubagentStart`, `SubagentStop`, `PreCompact`, `Stop` and `SessionEnd`, next to the guard. It records one state in `<meta>/agent/<ws>.json`:

| state | meaning |
| --- | --- |
| `empty` | a session just started or cleared. Claude's later idle notification does not turn it into `waiting`, and the workspace becomes a Cleanup candidate if nothing is uncommitted or unpushed |
| `idle` | a session that resumed or compacted |
| `busy` | working |
| `waiting` | a permission request or a `permission_prompt`/`elicitation_dialog` notification only: the idle reminder Claude sends a minute after a turn is ignored |
| `done` | the turn finished |
| `end` | the session ended, with Claude's SessionEnd `reason`; `/clear` and `/resume` record nothing |

- On `Stop` it also records the pids of shells still running under the session (background tasks). `done` reads as `busy` while a subagent is running, else as `bg` while any shell is alive. `SubagentStart`/`SubagentStop` keep a marker per subagent in `<meta>/agent/<ws>.sub/`, and a running subagent keeps a quiet `busy` from going stale.
- Plan-mode plans are written to `.overbridge-plans/` in the folder the agent starts in (`plansDirectory` in the generated settings), not `~/.claude/plans`. Claude ignores a `plansDirectory` outside that folder, so in a repo worktree the plans sit inside it, and the repo's shared `info/exclude` keeps them out of `git status`.
- The root tab's Claude records its state the same way, under its tab name (`<meta>/agent/@root.json`).
- The hook never blocks or fails the agent and loads none of the rest of the CLI.
- A `busy` state with no update for 10 minutes (the agent died mid-turn) and any state older than a day show as unknown.

At most once a minute per workspace, the hook asks the server (below) to refresh the top panel's data, without waiting. With no server running it starts one `overbridge top refresh` in the background, at most once per 30 seconds.

An agent that stops right after an *automatic* compaction (`PreCompact` with trigger `auto`, then `Stop` with no
tool call or prompt between) is restarted: the `Stop` hook blocks the stop once with a "continue where you left off"
reason. Manual `/compact` is left alone.

### Rendering cost

Every pane paints through one writer. A frame is written whole, every row padded to the pane's width, and only when it differs from the last one. A gone terminal ends the pane. The shared tab view (`mux-view.json`) is one `tmux list-windows` per second for the whole session, whichever panes poll.

With `OVERBRIDGE_RENDER_STATS=<file>`, `overbridge widths` appends one JSON line per tmux call: the subcommand and time, never the arguments.

### Pane frames

The Claude and diff panes sit in the same rounded, titled frame as the Workspaces pane. Both are full screen and can't draw a frame, so tmux draws it: it puts a one-cell border between every pane and sets the pane's title into the border above it
(`pane-border-format`).

### Top panel

`overbridge top` is a pane at the top of every tab, in a rounded frame titled with the task name (the message, e.g. a refresh error, sits in the bottom border). It has one row per PR: status icon, repo, number and title, with actions at the right.

- **Ready**/**Draft** flips the PR, or every PR of its stack, between draft and ready for review.
- **Merge** appears once the PR is green and not a draft, asks for a second press within five seconds, and merges it. It refuses a PR in a stack, which `gh stack merge` merges.

Between the PR and its actions sit Copilot and CodeRabbit chips:

| chip | meaning |
| --- | --- |
| 󰦖 | reviewing |
| 󰗠 | reviewed |
| 󰀨 | changes requested or failed |
| 󰆈 (blue, with a count) | unresolved review threads that reviewer opened; wins over every other state |
| 󰜺 | out of quota (CodeRabbit says when it is back, e.g. `󰜺 CodeRabbit 56m`) |
| 󰝦 | skipped or no review |

Copilot has no check of its own, so 󰝦 also covers a Copilot out of premium requests, a request never made and a repo without Copilot review: GitHub accepts the request and does nothing, so they look the same.

With PR rows showing, the launchers get their own section under an `── actions ──` divider, left-aligned: a toggle per app with its state (󰝥 stopped, 󰦖 starting, 󰗠 running, 󰀨 exited) and port, an editor button (`ide`), and the 󰆍 terminal / 󰢪 diff buttons.

PR buttons are coloured by status:

| icon | status |
| --- | --- |
| 󰘭 | merged |
| 󰗠 | mergeable (GitHub `CLEAN` or `HAS_HOOKS`: could be squash-merged now) |
| 󰦖 | pending: no conflict, but checks running or not `CLEAN` (review missing, behind, unstable) |
| 󰀨 | failing build or conflicts |
| 󰍶 | draft |
| 󰝥 | closed |

Every workspace tab opens with the diff beside the agent (`overbridge diff pane`: always the live diff viewer, inline with no file list, which follows the changes; `t` flips between the branch and a turn, `q` reads git again, and no key opens a prompt to dismiss). Terminal opens a shell in the first repo, in a column to the agent's right, and a second press closes it.

**Diff viewer.** The diff button (`D`) always opens the diff viewer as an overlay (`overbridge diff viewer`; a second press closes it, and so do `q` and Esc). A file list sits in the left quarter and, beside it, one side-by-side diff of every file that scrolls as a whole (`j`/`k`, the wheel, Space/`b`, `g`/`G`).

- The list only jumps: arrows or a click on a file move the diff to where that file starts, and scrolling moves the list's choice to the file in view.
- The header gives the files changed and the lines added (green) and deleted (red).
- While an agent works, each file it edits or deletes through a mod that runs `overbridge diff focus <file>` (see `mods/compact-work`) makes every open viewer read git again and jump to it. `[` and `]` step back and forward through the recent ones.
- `v` flips the focused and full views, `s` shows a summary (totals, each file's counts, why the focused view hides a file, and the files and lines before and after), `c` relaxes the context, and `t` flips between the whole branch and the last turn.

**Turns panel.** Every workspace tab opens with `overbridge turns` above the agent. It is only as tall as its rows, then scrolls; the top panel is likewise only as tall as its buttons, and Claude fills the rest of the column. It has a row per turn, newest first: the first line of the prompt, the time it took, the tool calls, the checks (and how many failed), the diff size and the files changed.

- The cursor (`j`/`k`, arrows, `g`/`G` or a click) points the tab's diff column at that turn. The panel writes the diff view with the turn's start time, and the viewer follows it from the diff the hook cached when the turn stopped (`<meta>/turn-diff`, kept three days; a running turn diffs against the worktree), so moving between turns runs no git. The newest turn follows the live one.
- Space (or `l`/`h`) expands a turn into its start and stop times, tools used, checks, repos and files. Enter or a click on a file row jumps the diff to it.
- `e` opens the turn in your editor (`ide` in `overbridge.yml`, else `$OVERBRIDGE_IDE` or `$EDITOR`): in the repo that holds most of the change, or in the folder of all the repos when none holds over half. It opens on a file the turn edited (the selected file row's, else the biggest change). For VS Code, Zed and WebStorm it shows that file's diff against how the turn found it, the nearest their command lines come to opening the diff panel.
- `d` opens the diff overlay, `f` focuses the diff column and `m`/`c` flip its mode and context.
- The prompt's first line is kept in `<meta>/turn/<ws>.ring.json` beside the turn's trees, never in the history.
**Targeted panel.** A mod's diff button (`overbridge diff panel toggle --edit <id> --path <file> [--turn-at <ms>]` for one edit, `--turn-at <ms>` for one turn's change set) opens a panel in the tab's diff column in place of whatever it shows, even the branch scope (the column is respawned into `diff pane`, which runs the viewer while a panel is open).

- An edit's panel shows only that call's hunk. The hook keeps each Edit, Write or MultiEdit's patch in `<meta>/diff-panel/<ws>.edits.jsonl` (the newest ~1 MB); a file a shell command wrote has no patch, so it shows its change in the turn the button was on.
- A turn's panel diffs the tree recorded when its prompt was submitted against the tree recorded when it stopped (`<meta>/turn/<ws>.ring.json`, the last 20 turns, so an older turn's button still shows that turn), not the worktree.
- Esc or `q`, the same button again, `overbridge diff panel close`, or 30 seconds with no key closes it. The view it covered comes back as it was (the panel never writes the diff view or diff-focus files), and edits the agent made meanwhile do not move the screen until it closes.
- The panel's state is `<meta>/diff-panel/<ws>.json`.

**`overbridge diff`** prints once, with no pager, and is focused by default: the changes since the default branch without their noise, as a mini diff with a `⋯ imports +zod −lodash` marker where a block was hidden, a summary of everything hidden and how many of the files still need a read (`12 of 47 files`). `--full` shows every change inline, nothing hidden, and `--side-by-side` the same side by side.

`--turn` shows only what the agent's last turn changed. The hook records the tree of each repo when a prompt is submitted (`<meta>/turn/<ws>.json`, built in a throwaway index, so the repo's own index is untouched), and the diff is that tree against the tree now, so edits made before the prompt stay out and a file changed and changed back shows nothing. In the tab's diff column `t` flips turn and branch, `v` focused and full, and `c` relaxed context.

Every diff starts with a header: the view, the files changed and `+added −deleted` counts, coloured. Focused diffs are aggressive about context: `diff.context` (default 1) unchanged lines either side of a change, and `diff.relaxed-context` (default 3) once relaxed (`c`, or `--relaxed`). Both are set in the root `config.yml`. The full mode shows the same number of context lines, and where comments need [approval](#approvals) reduces each edit to comments alone to a `⋯ comments +1 −1` marker unless a comment proposal is waiting for review.

An edited line, in the focused diff viewer and the propose review, shows its changed words bold and the words around them dim, so two lines that differ by one word read as one edit. Lines that share little are still shown whole.

The focused view treats these as noise:

- formatting only, import statements, comments, and code that only moved within its file;
- lockfiles (any `*.lock`, `go.sum`, `package-lock.json`, `pnpm-lock.yaml` and other managers') and generated files;
- documentation files (markdown, rst). Never `CLAUDE.md`, `AGENTS.md`, `SKILL.md`, `*.instructions.md` or files under `skills/`, `commands/`, `.claude/`, `.agents/` or `prompts/`, which instruct an agent;
- pure renames and mode changes;
- `export`/`readonly`/`declare`/`override` added or removed;
- three kinds proved from the changed tokens:
  - `identifiers`: a name changed one way at three or more places with the old name in no added line;
  - `threaded`: the same tokens added to or removed from three or more lines (the first is shown);
  - `mirrors`: a `*.schema.*`, `*.example.*` or `*.sample.*` file restating a setting another changed file names;
- new test and story files (listed with their size; a changed test file is shown);
- files that carry the same edit, line for line, as another file (three or more: shown once, the rest listed).

A new file prints as an outline: its top two nesting levels, without imports, comments or closers. In the languages it knows (JavaScript and TypeScript, Rust, Python, Go, the JVM family, C, shell, Ruby, Nix, TOML, YAML, JSON and CSS) it splits each hunk into tokens and says which lines really changed, so re-indented code and comment edits are judged by their tokens. Any other file, or a hunk it cannot read to a clean end, is judged line by line. Both ways are deterministic and show anything they cannot prove is noise.

- `--keep comments,imports` shows those kinds anyway.
- `--hide-imports` (which wins over `--keep imports`) drops every import change with no marker, count or collapsed line, also the import lines inside a block that changes code.
- `--stats` prints the files and changed lines before and after, and which noise hid how many.
- `diff.generated` in the root `config.yml` (a list of globs, never read from a repo's own file) marks more files as generated. Lockfiles, minified files and a file whose own unchanged `@generated` header sits in its first lines always are.

Under tmux the wheel scrolls the diff viewer and Claude: an app that asked for the mouse gets it, an alternate-screen app (the viewer) gets arrow keys, and any other pane scrolls its history in copy mode.

Claude comes back by itself. When its process exits, the supervisor starts it again with `--continue` (a session you ended with `/exit` stays closed, and quick repeated exits back off), and the focused tab's sidebar reopens a Claude pane that was closed.

**Panel keys.** Click or Enter to activate, arrows or Tab to move, `o` open a running app, `L` show its log, `r` refresh, `q` quit. Every button shows its key and the key presses it: `i` the work item, `p` the PR (`u`, `w`, `c` for more), `1`-`9` the apps, `e` the editor, `t` `D` terminal and diff, `C` Cleanup, `y` ready/draft, `m` merge. No button takes a key of the shared table above, so those keys keep their meaning.

The panel reads caches and local app records only. `overbridge top refresh` rebuilds the cache and the panel refreshes it every minute (`r` forces one).

### Native tools (`ob mcp`)

Agents call overbridge through tools, not through the Bash tool. `ob mcp` is a stdio MCP server (Claude is launched with `--mcp-config`, so the tools are `mcp__overbridge__<tool>`, and in a Code Mode REPL `tools.mcp__overbridge__status({all: true})`). Each tool is a row of `proto/native-tools.json`: the CLI words it replaces, named arguments, and who may call it (a workspace's agent, the orchestrator, or either).

A call builds the CLI's argv from the arguments and runs it as a child with the agent's environment:

- nothing needs shell quoting (a `'` or backtick in a `send` text or a `start` prompt is just text);
- the result is the CLI's JSON, compacted;
- the authority is the Bash call's, so the user-only commands (`new`, `up`, `review post`, `watch wake`, `config set`, `mods`) have no tool.

`overbridge native-tools ls` lists them; the same table is `plugin/skills/workspace/tools.md` (`overbridge native-tools md` regenerates it). `overbridge native-tools json` prints `proto/native-tools.json`, the hand-edited table (with `proto/mcp-tools.json` for the tool server's hints and examples). `overbridge check` and `overbridge shell` stay Bash: they run the user's own command in the repo's dev shell, stream its output, and `check` is killed by process group on a timeout, none of which a request/response tool carries.

The guard (workspace and orchestrator) refuses an agent's Bash call of `overbridge` or `ws` that has a tool (also in a chain, a pipe, `bash -c`
or `timeout`), and names the call: `mcp__overbridge__status {"all":true}`. A command with no tool yet, a form the tool cannot carry (a flag it
has no field for) and `check`/`shell` are allowed, so the ban widens as rows are added. The hooks, the statusline, the sidebars and the
user's terminal never pass through it. A session whose tool server is not running is advised, not refused: relaunch it.

```yaml
# <root>/config.yml (root-only)
native-tools:
  mode: ban        # off | nudge (the call runs, with advice) | ban (default). false is off
  allow: [item view]   # CLI forms or tool names that stay allowed through Bash
```

`overbridge native-tools coverage [--hours n]` reads the Bash history and shows how many `overbridge` calls the tools could take over. The `planned` list in `proto/native-tools.json` names the commands with no tool, each with the reason.

**Language servers.** Off by default. With `lsp.enabled: true` in the root `config.yml` (`rust-analyzer` and `typescript-language-server` are configured), a workspace opts in with `overbridge lsp enable` (`disable` opts out; `--ws <name>` names another). The `lsp_*` tools and `overbridge lsp definition|references|hover <file> <line> <col>`, `symbols <file> [--query <text>]`, `diagnostics <file> [--wait <ms>]` and `rename-preview <file> <line> <col> <new-name>` then query them; positions are 1-based, `--lang` overrides the language, and a rename is never applied. `lsp status` lists the running servers. At most `lsp.max-servers` (2) run machine-wide, and one with no query for `lsp.idle-timeout` (3m) stops. The other keys are in [the config reference](config-sections-reference.md#lsp).

### Binaries

- **Server.** The daemon `obd` owns `server.sock`, `server.pid`, the watch tick, the passes, the webhook receiver, the stats export and the session host. `overbridge serve` runs it; clients start it when it is on the `PATH` (`OVERBRIDGE_OBD_BIN` names it). Without `obd` installed there is no server and each client reads for itself.
- **CLI.** `ob` is the entry point. `nix build .#ob` builds it; `nix build .#default` builds `ob`, `obd` and `ob-hook` together.
- **Tool server.** The `--mcp-config` overbridge hands Claude starts `ob mcp` (`OVERBRIDGE_OB`, else `ob` on `PATH`), and answers `history --by hooks` in process. With no `ob` installed the agent has no `mcp__overbridge__*` tools and a warning says so.
- **Hooks.** The scaffolded settings run `ob-hook` (`OVERBRIDGE_HOOK_BIN`, else `ob-hook` on `PATH`; `nix build .#ob-hook`) directly for the guard, the agent gate and the recording hooks. With no `ob-hook` installed a workspace gets no hooks and a warning says so.

### Engine logs and internal errors (`overbridge logs`)

The server and the GUI write leveled logs to `<meta>/logs/` (0600): one file per component per process, `<component>.<pid>.<n>.log` (`server` or `gui`), one JSON line per event with `ts`, `level`, `component`, `pid`, `build` and `msg`. A file rolls at 1 MiB and the newest 8 of a component stay, plus those of a running process. A log write never fails the caller.

The root `config.yml` accepts a `logs` block (`level`, `max-size`, `max-files`, `max-total`, `max-age`); the limits above are fixed.

Each warning or error of the server is also an engine-error record in `<meta>/engine-errors`, with secrets redacted and fingerprinted by its message with digits ignored. `overbridge logs ls`, `logs tail [component] [--lines n] [--level l]` and
`logs path [component]` read the logs and change nothing.

The Perf tab's **errors** view (`v`) lists one row per fingerprint (component, count, workspaces, first and last seen, newest message; `w` cycles the window). Opening it marks the errors seen: until then a sidebar footer row says how many new ones appeared. `overbridge history --by errors [--json]` prints the same table, and `ob stats export` writes an `error` line per fingerprint (see [docs/stats-export.md](stats-export.md)).

### Automation log (`overbridge automation`)

What overbridge does on its own goes to one log for all workspaces, under `<meta>/automation/`, which removing a workspace leaves alone. Each entry has the time, the trigger, the action, the workspace, repo and target when there is one, the outcome (`done`, `failed`, `skipped`, `no-op`) and a short reason. What an agent schedules for itself is logged too, with trigger `agent`: `cron-create` and `cron-delete` (the job id and its schedule), `wakeup-schedule` (the delay), `wakeup-stop`, and `cron-fire` and `wakeup-fire`, which are written when the turn the firing started ends or is interrupted. No prompt is stored. Identical no-op scans collapse into one entry with a count, listed where the run began.

```sh
overbridge automation [--since 1d] [--until 1h] [--ws w] [--action a] [--outcome failed] [--limit 50] [--cursor c] [--json]
```

```yaml
# <root>/config.yml (root-only)
automation:
  max-age: 30d     # older entries are dropped
  max-size: 16MiB  # log files; a quarter holds no-op scans, so they cannot push out actions
```

### Bulk GitHub reads (`overbridge gh`)

Reading GitHub one item at a time costs one call per item: a dozen `gh pr view <n> --json ...` calls, then `gh pr list --search "2818 OR ..."`, each costing a round trip, rate-limit points and transcript space. `overbridge gh` reads any number of them in **one GraphQL call**, from the
server's shared cache, and says how old each answer is.

```nu
overbridge gh issues 2818 2819 2820 2249 --repo o/r      # issues and PRs mixed, one request: #2818 issue CLOSED 2026-11-30 "title" [bug] url  (cached 4m)
overbridge gh issues 7 other/repo#9 --json --fields number,title,state,closedAt
overbridge gh pr-state 120 121                             # checks, merge:<mergeable>/<mergeStateStatus>, review decision, unresolved threads
overbridge gh pr-state --fresh                             # no number: this workspace's PR, compared with the local HEAD, read live
overbridge gh linked 2818                                  # the PRs that close an issue, or the issues a PR closes
overbridge gh prs --head feat/a --head feat/b              # the PRs of several branches, one query
overbridge gh prs --search "2818 OR 2819" --state all      # a search of PRs in the repo
overbridge gh prs --base feat/a                            # the PRs stacked on a branch; also narrows --head and --search
overbridge gh search "label:bug crash" --type issues       # any search, across repos with no --repo
overbridge gh list --label bug --assignee @me              # a repo's issues, newest update first; --state open|closed|all
overbridge gh issues 2818 --comments                       # the issue, then its newest 30 comments
```

Output is one line per item, or `--json` with stable field names (`--fields` picks them; `number kind repo title state url labels author
updatedAt closedAt mergedAt body`, for issues `comments commentCount assignees milestone parent subIssues blockedBy` (`gh issues` prints the last three by default, a line each), and for PRs `isDraft head base headSha mergeable mergeStateStatus reviewDecision checks unresolved closes`).
Bodies are never printed unless `--body`. `--repo` is `owner/name`; with none the directory's repo, else the workspace's only one. An item
ref may carry its own repo (`owner/name#12`): each repo is one request. A number GitHub does not have prints `not found`. With no server
the same request runs once in the CLI, uncached.

**Freshness.** What the server holds is served by default, and every line says `(live)` or `(cached <age>)`; `--fresh` reads live.

| Data | Served from cache for | Why |
| --- | --- | --- |
| Merged PR, closed issue, closed PR | indefinitely (`immutable-ttl-seconds: 0`) | done items do not change; a reopened one shows after `--fresh` |
| Open item meta: title, state, labels, links | 10 min, then served stale for up to an hour while one refetch runs | rarely moves, and a stale answer is worth an instant one |
| `pr-state` of a PR with checks pending or mergeability unknown | 20 s, never stale | CI after a push, mergeability: an agent acts on it |
| `pr-state` once checks are done and mergeability is known | 2 min | settled |
| PR lists and searches (`prs`, `search`) | 2 min | a list is one query; what it returns also warms single reads |
| A number GitHub does not have | 1 min | |

A local HEAD that GitHub has not seen (a push) makes the PR's entry stale, so `pr-state` right after a push is read live. The agent hook
tells the server about a write (`gh pr edit|comment|close|merge|ready|review|create`, `gh api -X POST|PATCH|PUT|DELETE`, `git push`,
`gh stack push|submit`, `overbridge pr`): the named items are dropped, and with no number every open PR of the workspace's repos has its live
state marked stale (its meta still serves). The claimed-PR batch the top panel already reads is seeded into the same store, so `pr-state` of a
claimed PR often costs no call at all. Entries are capped (`max-entries`); a mutable one is evicted before an immutable one.

**Rate limit.** One server, one budget: every read goes through the shared rate gate, so a limit hit by any of them pauses all of them.
While paused, held items are served with the reason on stderr and nothing is called (`--fresh` is let through once to learn whether the limit
is over). Each query asks for `rateLimit { cost remaining resetAt }`; below `low-remaining` points (default 300) only items not held are read
and held ones are served until the reset. `overbridge server status` shows the calls, points, hits, stale serves and points left under `ghBulk`.

**`gh issue`.** From the next major release (`OVERBRIDGE_NEXT=1` or a nightly build) the guard refuses `gh issue view|list|create|edit|comment|close|reopen|status` and names the overbridge command. A form overbridge cannot do (`--web`, `--milestone`, a `--json` field it does not print, `delete`, `transfer`) still runs.

**Guard nudge.** A `for`/`while`/`xargs` loop or chain of per-item `gh issue view`, `gh pr view`, `gh pr checks`, `gh pr diff`, `gh run view` or `gh api` issue and PR reads in one command (also inside `bash -c`) is refused with the command to run instead. A second read of those kinds, `pr list`, `issue list` or `run list`, of the same kind and repo within `window-seconds` (120) in separate calls is answered **once** with that command and then let through, so a single legitimate call is never blocked twice.

`gh` writes, `--web` and `--comments` reads are never touched, and a command another rule blocks is not recorded. State is `<meta>/gh-nudge/<ws>.json`. Run and job logs are `overbridge ci logs`'s (`POST /ci/logs`, cached in `<meta>/ci-logs/`): a raw log read (`gh run view --log`, `gh api .../actions/{jobs,runs}/<id>/logs`) is advised toward it. On the next major (`OVERBRIDGE_NEXT=1` or a nightly build) the guard refuses it instead, unless `gh-bulk.nudge` is `false`. `gh api` reads of other endpoints are not nudged.

The root `config.yml` `gh-bulk` block (root-only; `false` turns the cache and the nudge off) holds the policy, in seconds:

```yaml
gh-bulk:
  enabled: true                  # false: overbridge gh always reads live, nothing is cached
  meta-ttl-seconds: 600
  meta-stale-seconds: 3600       # past the TTL, served while one refetch runs
  state-ttl-seconds: 20          # live PR state while something moves
  state-settled-ttl-seconds: 120
  search-ttl-seconds: 120
  missing-ttl-seconds: 60
  immutable-ttl-seconds: 0       # 0: a merged PR or closed item stays until evicted
  low-remaining: 300             # GraphQL points left below which only misses are read
  max-entries: 5000
  nudge: true                    # the guard's nudge off per-item gh reads
  window-seconds: 120
```

### PR context bundle (`overbridge pr context`)

Picking a PR up by hand takes a chain of reads: the review threads (with their text, file, line and diff hunk), the review summaries, the
failing checks and their logs, whether the branch is behind or conflicts. `overbridge pr context [repo] [--pr n]` returns all of it in one
call, from a bundle the server keeps per PR in `<meta>/pr-context/<owner>-<repo>-<n>.json` (0600), and says how old it is.

```nu
overbridge pr context                    # this workspace's PR: threads, reviews, failing checks with a log tail, conflict facts
overbridge pr context api --pr 120 --json   # another repo's or PR; JSON with stable names
overbridge pr context --full             # whole comment bodies, hunks and log tails (the default cuts them: 600 characters, 8 hunk lines, 40 log lines)
overbridge pr context --fresh            # read GitHub again, whatever the bundle's age
```

The bundle holds:

- unresolved threads only (id, author, bot flag, text, path, line, outdated, diff hunk);
- reviews;
- the failing checks of the newest run per name, with the tail of each failing step (up to 6; a log that cannot be read says why);
- conflict facts: GitHub's `mergeStateStatus`, commits behind and ahead of the base, and the files a merge would conflict in (`git merge-tree` on the server's bare clone, by commit id, so no ref has to be current; commits not yet in the clone read as `not measured`).

**Freshness.** A bundle is served for 2 minutes. After that it is served only while the shared item store, having looked at the PR since (claimed PRs are read every few seconds), still sees the same head, update time, check state and merge state. A merged or closed PR never expires. The agent hook's gh-write and push invalidation drops the bundle at once, and `overbridge pr reply|resolve` read it again in the same call.

Only `--fresh` always calls GitHub; otherwise GitHub is read only when there is no bundle or it is stale. A rate-limit pause, or a failed read, serves the held bundle marked `stale` with the reason. With no server the same read runs once in the CLI and writes the file. The bundle also keeps every check of the newest run (name, bucket, link) and the reviews still requested (a Copilot or CodeRabbit run in flight), both read in the same single call.
#### `overbridge pr status`

`overbridge pr status [repo] [--pr n] [--fresh]` (tool `pr_status`) is the short form for deciding what to do next. It prints one JSON line built from the same bundle, so it makes no GitHub call of its own (`--fresh` reads GitHub again, as in `pr context`):

- `base`: ref, `behind`, `ahead`, `conflicts` and the conflicting `files`; `mergeStateStatus`; `pushed` (this worktree's HEAD is the PR's head; `null` when the worktree is not on the PR's branch).
- `checks`: `rollup`; `failed` (name, class `fail`|`infra`|`cancel`, link, a 12-line `logTail`, `rerunsLeft` of the 2-rerun budget); `gates` (checks matching `ci.gates`); `pending`; `passed`.
- `threads`: unresolved, split `bot` and `human`, each with id, path, line, `outdated` and the first line of the text.
- `reviews`: `inFlight` (requested, not given) and the `latest` per author; `watch`: `watching`, `paused` or `none`.
- `next`: `{action, command, why}` from the first rule that matches: not open, conflicts or merge state `DIRTY`, or `BEHIND` (`/merge-main`; being behind alone is not a step), unpushed, infra failure with reruns left (`ci rerun`), failing check (`ci logs`), bot threads (`/pickup`), human threads or requested changes, pending checks, pending gates, reviews in flight or an unknown merge state (wait), a stale bundle (`refresh`: read again with `--fresh`), a bundle still cut short or stale after a fresh read (`verify`: check by hand), blocked on a rule (wait), ready. Nothing is called ready on a read it could not trust.

A failure is `{ok:false, step, error, done, next}` with the exact command to run next, and the exit code stays 0.

`overbridge pr request-reviews [repo] [--pr n]` (tool `pr_request_reviews`) asks Copilot for a review, and CodeRabbit on a draft it has not answered, never twice, and prints what was requested or why not.

### Read advice

After a Bash command that only reads part of a file (`cat`, `head`, `tail` or `sed -n '10,20p'` on a named file), the agent hook adds a line of context pointing to the Read tool with an `offset` and `limit`. A `sed -n` on a file that `rg` or `grep` just searched (the same command, or within five minutes) points to `rg -n -C <n>` instead. It is advice only: the command has already run and nothing is blocked. Pipelines that transform data, redirects, `sed` edits (`-i`, `s///`), `tail -f` and commands with no file are left alone. State is `<meta>/read-nudge/<ws>.json`. Set `OVERBRIDGE_NO_READ_NUDGE` in the environment to turn it off.

When a `Read` fails because the file is missing, the hook adds a hint as context: the same tail under one of the workspace's repos, a relative path resolved under the repo folders, the closest file name in the nearest folder that exists, and a note when the path is outside the workspace. History records the failure as `error: not found (<cause>)` with the cause `relative`, `outside workspace`, `no directory`, `near name` or `gone` (never the path), so `overbridge history --by failures` shows which cause dominates. Set `OVERBRIDGE_NO_MISSING_HINT` in the environment to turn the hint off (the history class stays).

A REPL script that makes `CHAIN_AT` (30) Bash calls, failed ones included, gets one line of context from the same hook after the last of them. The line names `gh_issues`, `item_brief`, `pr_status` and `status` (`all: true`) with an example call, because one of them answers in one call what a loop of Bash calls pays a process and a hook round trip each for. It is advice only and fires once per REPL call. A new prompt, a Stop or the end of the REPL call closes the count; state is `<meta>/repl-chain/<ws>.chain` (one byte per call) and `.advised`. Set `OVERBRIDGE_NO_REPL_CHAIN_NUDGE` in the environment to turn it off.

### The server

`overbridge serve` runs `obd`, one long-running daemon per workspaces root. It owns the top-panel refresh: the panel,
the agent hook and the merged-PR sweep all ask it, so three triggers on one workspace inside a minute cause one
refresh, and no child process is started per refresh. The server keeps the top data in memory: with it down, panes
show the data as unknown, and after a restart each workspace is unknown until its next refresh.

- Clients start it on demand (at most once per 30 s) and it exits after 10 minutes with no request. It listens on
  `<meta>/server.sock` (mode 0600; under `$XDG_RUNTIME_DIR` when that path is too long), pid in `<meta>/server.pid`
  (a second `serve` finds a live pid and exits; a dead pid and a leftover socket are replaced).
- Every call carries the client's version and, on a nix build, its build time. A client of another version gets a 409 and
  falls back for that call. When the client has a later build time (both sides have one) or else a later release version, the server also finishes
  what runs and exits, so the next call starts the new version. Without a build time on both sides, a rev or a dev
  version is never newer, so a pane that outlived an upgrade never replaces a newer server.
- An upgrade that deletes the server's own files (a package manager removes the old package folder) makes the server exit on its next
  request, with a 503, or starts draining within 5 s on its sweep timer. Running work can delay the exit.
- Down, refused or on another version, every caller takes its own path: the panel spawns `top refresh`, the
  hook spawns it under its 30 s lock, the sweep refreshes in-process. A refresh that failed on the server (a 502, with
  the cache's error backoff) is not retried by the caller; the panel shows the error.
- `r` and the panel's PR actions force a refresh: it is always fetched after the request, behind any fetch already
  running. `OVERBRIDGE_NO_SERVER=1` keeps every caller on its own path and starts nothing.
- `overbridge server status` shows uptime, the rate-limit state and, per key, hits, misses, whether a fetch is in flight and
  the last error (`--json` prints the raw `GET /status`, which also has `rssBytes`, the server's resident memory, and
  `inFlight`, the requests being answered with their age in ms). `overbridge server stop` lets the server finish what runs and
  exits (`--force` kills it); `overbridge server restart` stops it and starts a new one.
- **One reachable server.** A server checks every 5 s that the pid file still names it and that `server.sock` is still
  the socket it bound. When a racing start or a stop has taken either, no client can reach it, so it exits, and it
  removes only the files that are still its own.
- **Reclaim.** Every 20 seconds the server runs `overbridge reclaim apply`, which samples the usage of each workspace (not an orchestration tab, the session or the server).

  A workspace whose processes alone hold more than `reclaim.cpu-percent` of the machine's CPU (all cores = 100) or `reclaim.memory-percent` of its memory for `reclaim.samples` passes in a row (default 3, a minute) has the topmost build or test process of each tree (`HEAVY_PROGRAMS` in `crates/obd/src/reclaim.rs`: cargo, nx, ng, ngc, tsc, bundlers, test runners; a `just` recipe is not one by itself, the build tools under it are) sent TERM, then KILL after `reclaim.grace-seconds`. The agent, `overbridge`, the multiplexer, the server and shells are never touched, and a workspace with no heavy tree running keeps its streak but loses nothing.

  The workspace's agent is then told, through its inbox, not to rerun it locally: use CI (`overbridge pr checks`) or ask the user with `AskUserQuestion`.

  Each reclaim is a `reclaim` record in the workspace's history (reason, shares, processes, what was stopped, whether the agent was told) and shows under **Reclaimed** on the @perf dashboard.

  `overbridge reclaim` shows the streaks, `overbridge reclaim apply --dry-run` plans a pass without counting or stopping anything, and `reclaim: false` in the root `config.yml` turns it off.
- **Machine pressure.** The same 20-second pass also watches the whole machine (`reclaim.machine`), since many workspaces that are each under their limit can still overload it. It reads CPU busy share over all cores (`/proc/stat`), memory in use (`MemAvailable`), swap use and swap traffic (`/proc/vmstat`), and on Linux the kernel's pressure-stall numbers (`/proc/pressure/memory` and `cpu`, the best signal; `psi-memory` is the "some" average over 10 s). The machine is *hot* when CPU is over `cpu-limit` (90), memory in use is over `memory-percent` (92), swap traffic is over `swap-rate` pages/s while memory is over 80%, or a PSI limit is met. After `samples` hot passes in a row it climbs a ladder, one step per `cooldown-seconds`, cheapest first:

  1. **renice** the worst build tree of up to three workspaces to nice 19 (skipped when memory is the problem, since nice frees none).
  2. **pause**: the worst tree's workspace is paused politely: its checks and apps are stopped, a handoff is written, its tab is closed (so its agent and subagents end) and it is iceboxed with reason `paused`. Only a workspace with nothing unsaved is paused, and only from inside the multiplexer session; anything else goes straight to the next step. An idle agent (no turn in progress) is paused before a busy workspace, lowest class and biggest first, even with no heavy tree of its own. `machine.pause: false` skips this step. An idle pause has no `sleep-max-seconds` cap: it thaws on calm, and one still paused after `pause-die-seconds` (3600; 0 never) is removed, since it holds nothing unsaved and its branch is pushed (the watch recreates it if a PR needs it; a merged PR's workspace is removed by the merged-PR sweep as usual). A paused workspace is thawed by the loop, one per calm step after any sleeper (a workspace you thawed or froze yourself is left alone), and a busy workspace's pause also ends after `sleep-max-seconds`.
  3. **sleep**: SIGSTOP the worst tree (for a check, the `overbridge check` that owns it too, so its stall timer stops with it), one tree per step.
  4. **kill**: TERM then KILL the worst tree (a stopped tree is continued first so it sees the signal).

  Memory at `memory-critical` (97) or a full stall skips to the kill. Stopping frees no memory, so under memory pressure a sleeping tree can be killed next; under CPU pressure only a running one is. Victims are ranked by:

  1. priority class, lowest first;
  2. a check, lint, test or benchmark, then another build tool, then any other tree;
  3. the biggest by the scarce resource;
  4. the shortest running (least work lost).

  A tree under `min-share` percent of the machine's CPU or memory is never a victim. The agent, overbridge, the multiplexer, the server, orchestration tabs, a workspace in the highest priority class (when there is more than one class) and anything named in `protect` (a workspace or a program) are never touched.

  Calm (CPU under 80% of the limit, memory 5 points under its limit, swap and PSI under a fraction of theirs) for `clear-samples` passes resumes *one* sleeper, oldest first, then waits again, so the load returns in steps; nothing sleeps longer than `sleep-max-seconds`. What is asleep is kept in `<meta>/reclaim.json`: the server continues every sleeper when it exits, each stop starts a detached `sh` that continues the same pids after the cap, and `overbridge reclaim resume` does it by hand. Turning the loop off or on dry run continues whatever was asleep.

  Each kill or sleep is put in the owning agent's inbox with the machine's numbers, the command and what to do next: for a check, lint, test, benchmark or build tool, do not rerun it locally: push and use CI (`overbridge pr checks`) or ask the user with `AskUserQuestion`, with the exact `overbridge check` line to queue once the machine is calm; for another process, a stopped one needs nothing from the agent or the user, and a killed one is reported with its command and size in the next reply, with a question only when work cannot go on. Every step is a `reclaim` record in the workspace's history (`action` is `deprioritise`, `sleep`, `resume` or `kill`), shown under **Reclaimed** on the @perf dashboard with the time spent asleep, and a sleeping workspace's sidebar card reads `asleep · machine busy`. `machine.dry-run: true` (or `overbridge reclaim apply --dry-run`) only logs what it would do, to `<meta>/pressure.log`. `overbridge reclaim` shows the sleepers and the last sample.
- **Reap.** Every minute the server runs `overbridge reap`. It kills the processes of workspaces that have no state
  entry and no folder holding a workspace, such as an nx daemon, a language server, or a dev server that outlived its
  workspace. A folder holds a workspace when it has a worktree, `.claude`, or `.agents`. A folder that such a process
  re-created by writing its cache holds none, so the pass kills the process and then moves the folder to `reaped` in
  the meta folder, where it stays for seven days before a later pass deletes it. `overbridge up` runs the same pass before it attaches.
  `overbridge reap --dry-run` lists what a pass would kill, and `reap.log` in the meta folder records what passes
  killed. `reap: false` in the root `config.yml` turns it off. `overbridge rm` stops the workspace's processes
  before it removes the worktrees.
- **Rate limit.** A `gh` failure that reads as a GitHub rate limit pauses every `gh` key until GitHub's reset time
  (read with `gh api rate_limit`, five minutes when it cannot be read). Paused keys serve what they hold and the top
  panel's message row says `GitHub rate limit reached: gh calls paused until …`. `status` shows the pause; `r` (a forced
  refresh) goes past it. The pause is not counted as a failure, so no backoff outlasts the reset.
- **Watchdog.** A worker thread restarts a server whose main thread has not beaten for 30 s (a hang): it starts a
  replacement, then kills the hung process (`server stop` marks a stop so it is not undone). A suspended machine is not a hang: a check that runs late is skipped.
- **Events.** `GET /events` is a Server-Sent Events stream of changed keys. Panes redraw on it and a hidden pane stops
  polling while it is open; down, the polls and file watches run as before. Idle exit waits while a stream is open.
- `curl --unix-socket <meta>/server.sock http://x/status` is the same data over HTTP.
- **What reads.** `overbridge logs` shows a `work` line per pass, perf rebuild, view build and periodic child `overbridge` with
  its time, bytes read (`read` any read, `disk` from storage) and resident memory, and once a minute an `io` line with
  the whole process's bytes, the biggest sources and `unmetered`, the bytes no source accounts for, such as those `git` subprocesses read.

## Review findings

Every review finding is kept with its source, reviewer, file and line, severity and the reviewer's **full recommendation text**, in `<meta>/findings/<ws>.jsonl` (0600). It is a store of its own, apart from `history`, because history never keeps a reviewer's text. Sources: `panel` (each persona and the built-in `code-review`), `coderabbit-cli` (CodeRabbit's CLI as a panel reviewer), `coderabbit` and `copilot` (their PR bots) and `other-bot`. Tables, the overlap matrix and `findings ls` name a panel finding by its persona and an `other-bot` finding by its login; `--source` takes the stored values.

- **Capture.** `review aggregate` stores every finding of the panel, the ones its own filters dropped too (those get a `not-actioned` / `duplicate` or `nitpick-style` decision by `aggregate`). `findings ingest` stores a PR's bot-opened review threads; `pickup` runs it before it replies or resolves. The agent tool `findings_add` takes a finding the threads do not hold. The `findings <sub>` names here are the `findings_<sub>` MCP tools, served by the Rust `ob-findings` crate; they have no CLI form.
- **Decisions.** `findings dispose --items '[{"id":..,"outcome":"actioned"|"not-actioned","reason":..,"note":..}]'` records what became of findings (the id is the finding's or its thread's). A not-actioned finding needs a `reason` and a one-line `note`; the call refuses the whole batch otherwise. `findings taxonomy` lists the reasons: `incorrect-claim`, `misread-context`, `spec-conflict`, `repo-convention`, `already-handled`, `out-of-scope`, `stale-knowledge`, `tooling-false-positive`, `outdated`, `nitpick-style`, `subjective-preference`, `low-value`, `duplicate`, `deferred-followup`, `needs-human`, `left-unfixed` and, as a last resort, `ignored` (its note must say why nothing else fits). `deferred-followup`, `needs-human` and `left-unfixed` do not count as noise; `needs-human` counts as decided, left for the user. `mob-review`'s apply step and `pickup` call it.
- **Overlap.** Findings of different reviewers in one workspace are one issue when they are on the same file and spot (within 3 lines, then 10, then anywhere in the file) and share enough wording (Jaccard over the summary and the start of the text: 0.1, 0.25, 0.4; 0.5 with no file), or when an agent links them (`findings link`) or gives them a `dedupeKey`.
- **Stats.** `findings stats` (also appended to `review stats`, and the Perf tab's `findings` view: `Enter` cycles source, reviewer and category) shows per row the findings, the actioned and noise share of decided findings, the left-for-you and open counts (duplicates the aggregate dropped count as overlap, not noise), overlap and unique share, the top reasons, the overlap matrix and the issues raised by several sources, where each persona and each other bot counts as its own source. `findings ls --full` lists each with its text and decision.
- **Skill.** `audit-history` (reviews mode) reads these and recommends which personas and bots to trim or retune, which rules to change, the repeated false positives and the coverage two sources duplicate.

## Extending

A team or a person can extend overbridge without a fork: add commands, keep their own settings, and set up repos they can't commit to.

- **Commands**: `overbridge <name>` runs the first `overbridge-<name>` executable on PATH when `<name>` is not a
  built-in command, the way git runs `git-<name>`. It gets the arguments as given and its exit code is passed on.
  `overbridge help` lists the ones it finds. The command gets these environment variables:
  - **`OVERBRIDGE_ROOT`**: the workspaces root, with symlinks resolved.
  - **`OVERBRIDGE_SELF`**: how to call overbridge back, the executable's path, such as `/usr/local/bin/ob`.
  - **`OVERBRIDGE_NAME`**: the workspace the caller is bound to, when there is one.
- **Settings**: `x-<name>` keys at the top of `overbridge.yml`, or under the root `config.yml`'s `defaults`. See
  [Extension keys](#extension-keys).
- **Repo setup outside the repo**: the [root `config.yml`](#root-configyml).

A workspace's Claude may run any `overbridge` command (its `.claude/settings.json` allows `Bash(overbridge:*)`), so
that includes every `overbridge-<name>` on PATH. Only put commands on PATH that you are happy for it to run.

## Licence

overbridge is licensed under the [GNU General Public License v3.0 or later](../LICENSE) (`GPL-3.0-or-later`).

Code contributed before the relicense was released under the MIT licence, kept in [LICENSE-MIT](../LICENSE-MIT); the combined work is distributed under the GPL.
