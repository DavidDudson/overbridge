---
name: workspace-admin
description: 'Manage overbridge workspaces from outside one: repos, workspaces, tmux, mods. Use for "add repo X", "new workspace", "install a mod".'
disable-model-invocation: true
---

# Managing overbridge workspaces

Layout under `$OVERBRIDGE_ROOT` (default `~/workspaces`):

```
repos.toml          # registry: [repos.<name>] url = "...", default_branch = "..." (optional)
.bare/<repo>.git    # bare clones, fetched not re-cloned
.overbridge/state.json   # claims (ws → repo → branch/pr); edit only via overbridge commands
.overbridge/layout.tmux  # generated tmux layout script
.overbridge/agent/       # per-workspace agent state written by the hook, read by the sidebar
<ws>/<repo>/        # git worktree per repo per workspace
<ws>/<repo>/overbridge.yml  # per-repo config: work items, apps, check commands, review, ide
<ws>/.claude/       # generated settings binding Claude to the workspace (guard + agent state hooks)
<ws>/CLAUDE.md      # generated workspace instructions
```

## Commands

```sh
overbridge init                                   # once
overbridge repo add <name> <git-url> [--branch main]
overbridge repo ls

overbridge start <repo> <id>                      # workspace named for the item (ENG-123, gh-app-12), on its
                                          # branch, in a new tab running /loop-item; focuses an existing
                                          # one's tab, or opens it when it has none
overbridge start <repo> --task <slug> --prompt <text>  # no item yet (a ticket to file, a spike): workspace <slug>
                                          # on branch task/<slug>, its Claude starting with <text>.
                                          # (`<slug>-3f9a` or the like when the name was used: take the name `start` prints)
                                          # `overbridge start <repo> <id>` inside that workspace later
                                          # re-binds it to the item (claim moves, task branch deleted)
overbridge start <repo> <id> --here               # re-bind the current workspace from any claim, when nothing
                                          # is uncommitted or unpushed
overbridge start ... --agent claude               # the new workspace's agent: Claude Code
                                          # (default: the first config.yml agent-rules entry matching
                                          # the item, else the agent key, else claude); a workspace keeps
                                          # its agent
overbridge send <name> <text>                     # put a message in a workspace's inbox for its agent
overbridge new <name> -r <repo> [-r <repo>...]    # by hand; name it for its work item; opens its tab
overbridge tab <name> [--prompt text]             # reopen a workspace's closed tab (focuses it when open)
overbridge add <repo> --ws <name>                 # add another repo to an existing workspace
overbridge rm <name> --local                      # lists work only on this machine, with its digest
overbridge rm <name> --backup <digest>            # pushes that work to backup branches, then removes
overbridge rm <name> [--force]                    # refuses with uncommitted changes unless --force; also removes
                                          # an orphan (a workspace folder that status does not list)
overbridge cleanup [--json] [--no-fetch]          # report which workspaces and orphans can go (remove, review,
                                          # rebind, ask, keep); removes nothing. The cleanup skill acts on it
overbridge pause <name> [--prune] [--drop-worktree]    # paused: stop apps, write a handoff, close the tab; keeps queued checks and unsaved work (not with --prune or --drop-worktree); a check, review, CI or blocker inbox event resumes it (not info, message or agent-done)
overbridge icebox <name> [--prune] [--drop-worktree]   # iceboxed: the same, but also stops checks and refuses unsaved work; only thaw revives it
                                                  # --prune deletes the repo's icebox.prune paths (untracked only); --drop-worktree removes worktrees, keeps branches
overbridge wait <name> --until <condition> [--pause] # inbox event when a PR merges, breaks or passes (pr-merged:|pr-broken:|pr-passes:<pr>) an issue gets a PR, merges or closes (issue-pr:|issue-merged:|issue-closed:<issue>), main passes (main-passes:<repo>), CPU calms (cpu-below:50/10m) or a time passes (after:2h); --pause pauses it until then; a workspace with a wait is not removed by itself
overbridge block <name> --on <workspace>             # freeze like icebox until <workspace> merges; the merged-PR sweep then thaws it with a note (a blocker removed unmerged sends an inbox event that thaws it, or from the next major release leaves it iceboxed; thaw clears a block)
overbridge block <name> --on-pr <owner/name#n|url>   # freeze until that PR (anyone's) merges, or its CI fails or it conflicts on a new head; the watch reads it and thaws with a note, a PR closed unmerged included (needs watch.enabled)
overbridge thaw <name> [--prompt text]            # reopen an iceboxed workspace; its agent resumes, reads the handoff, then does --prompt (else the handoff's Next); recreates dropped worktrees
overbridge relaunch <name> [--no-code-mode] [--chrome] [--env NAME=VALUE]... [--prompt text] [--fresh] [--force] [-- args]
                                                  # write a handoff and restart the agent in its tab on /read-handoff, resuming its conversation (--fresh starts a new one)
                                                  # the flags replace the workspace's launch settings, which up, tab and thaw keep; no flags go back to config.yml's agent-launch
                                                  # refuses a mid-turn agent unless --force; an agent can relaunch its own workspace, never another; an agent may not pass --env or agent args after --
overbridge model <name> [<model>|default] [--effort <level>|default] [--fresh] [--force] [--when-idle]
                                                  # relaunch the agent on <model>, keeping its other launch settings; sticks for up, tab and thaw; default drops it
                                                  # --when-idle: no handoff or message; obd restarts the agent after its turn, any other supervisor refuses mid-turn
                                                  # no model: print the one it starts on. Agents may run it (the orchestrator for any workspace, an agent for its own)
overbridge model <name> --check                   # run the model its claude starts on through the installed claude (one real request); exit 1 on unrecognized_model
overbridge perf                                   # the Perf tab's (@perf) pane; v reaches the tool denials view, the hook latency view (p50/p95/max per hook), the check queue (K/J move a waiting check, T/B to top/bottom, d kills), the check runs, and the recent bash, repl and tool calls
overbridge worklist                               # the @work tab's pane (Work); v shows the iceboxed workspaces, z thaws one (z in a sidebar iceboxes its workspace)
overbridge explore [sync <repo>|shell <repo>]     # the @explore tab's pane: pick a repo, run its apps and editor on a default-branch checkout; sync fast-forwards it when clean
overbridge status --all

overbridge up [--fresh]                           # tmux session "workspaces": the @root tab (Claude in the
                                          # root, guarded to coordinate only), then one tab per workspace with a sidebar,
                                          # a top panel, and the agent
overbridge up <name>                              # inside the session: open (or show) one workspace's tab, same as `overbridge tab <name>`
overbridge layout                                 # print the layout `up` would use (a tmux script)
overbridge claude <name|@root>                    # run a bound Claude, or the root Claude, outside tmux

overbridge mods install <git-url|path> [--name x] # clone or link a Claude Code mod into the mods folder (root-only mods-dir in
                                          # config.yml, else mods in $CLAUDE_CONFIG_DIR or ~/.claude); runs claude plugin
                                          # validate and removes it again on failure. Each workspace Claude started after
                                          # it loads it. install, update and rm refuse under Claude (a ! command too): ask
                                          # the user to run them in a terminal outside Claude
overbridge mods update [name]                     # git pull --ff-only each cloned mod, then validate it again (a failure is reset); skips linked ones
overbridge mods ls                                # name, version, source (git remote, link target or bundled), valid or not; bundled mods load from the package
overbridge mods rm <name>                         # remove a mod; a linked mod's target is never deleted
```

## Config

Put per-repo rules in the repo's `overbridge.yml`. The README lists every key, and
`overbridge.example.yml` is a commented copy. Validate with `overbridge config check`.

Put settings that should not be committed to a repo in `<root>/config.yml`. There, `defaults` sits
under every repo's file and `repos.<name>` sits over one repo's file. `overbridge config show` prints
the merged result.

Change one value with `overbridge config set <key> <value> [--repo name]`, such as
`overbridge config set defaults.ide zed`. It keeps comments, refuses unknown keys, and validates the
file before it writes.

Global settings live in `repos.toml`: `[sidebar] width = 28` sets the tab sidebar width (12 to 80).

## Notes

- `overbridge up` attaches if the session exists. New workspaces only show after `overbridge up --fresh`.
  That kills the session, so confirm with the user first.
- `overbridge rm --force` discards uncommitted work. Confirm with the user before using it.
- Repo names: letters, digits, `-`, `_`. URL is anything `git clone` accepts.
- One branch/PR per repo can be claimed by exactly one workspace. To move work,
  `overbridge release <repo> --ws <from>` then `overbridge checkout <repo> <branch> --ws <to>`.
