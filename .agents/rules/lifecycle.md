---
paths:
  - "crates/ob-life/**"
  - "crates/ob-ws/**"
  - "crates/ob-life/src/start_branch.rs"
  - "crates/ob-work/src/item/brief.rs"
  - "crates/ob-life/src/relaunch.rs"
  - "crates/ob-life/src/cleanup*.rs"
  - "crates/ob-life/tests/golden/cleanup*"
  - "plugin/skills/cleanup/**"
---

- Add or change a command's output only with its golden in `crates/ob-life/tests/golden/` (variants live in `world.sh`). Never hand-edit a golden to go green.
- Test each command through the `ob` binary: `cargo test -p ob` runs them. Use real git and a private tmux server, never the user's.
- Parse options with `args::parse_strict` (`parse_strict_short` when an option has a short letter), never ad hoc.
- Change workspace state only inside one `with_state` closure. Check and write a claim in the same closure.
- Never call `git worktree add` or `git worktree remove` directly. Use `ob_git::add_worktree` and `ob_git::remove_worktree`.
- `rm::remove_workspace` takes no `Ctx`, so other commands (`start`) can call it. Keep it that way.
- `rm --backup` (`rm_backup.rs`) removes nothing unless every push is confirmed by `ls-remote` and the digest is unchanged. It checks the digest twice: before the push and after the agent is stopped. It ignores stashes, still stops on a failed `pre-remove` hook, never force-pushes, and refuses orchestration, admin, iceboxed and review workspaces.
- Undo a half-made workspace with `rm::remove_workspace` (forced). A failed `start` child leaves no workspace behind.
- `start --many` runs children through `ob_spawn::capture` with the `life.start-many.*` limits. Keep the scheduling pure in `start_many.rs`, tested on a virtual clock.
- `branches` never force-deletes: keep unique unpushed work and report it. Keep claimed branches, their stack layers, checked-out branches and the default.
- `branches prune --remote` is a dry run unless `--delete`. It deletes a remote branch only when all of these hold: a merged PR's head is the branch tip; no PR of it is open; no workspace holds it; no protection rule or `--keep` glob names it; the merge is past the grace. A branch with no PR, a closed PR or commits after the merge is reported, never deleted. It re-reads the tip and PRs before each batch, deletes with a lease on that tip, and logs each deletion with its restore command. The agent tool is a dry run only. The server's `--auto` cull runs it with `--delete` only for the repos in `life.branches.remote.repos` (empty by default), and its first run only reports (`dry-run-first`).
- `admin start` refuses a bound or agent caller before it reads arguments.
- Time-bound every `gh`, git and tmux call in this crate. `life.remove` and `life.start-many` hold the limits.

- Put what several lifecycle commands share in `ob-ws`, so each command in `ob-life` stays small.
- Keep the agent-file builders (`agent_settings.rs`, `brief.rs`, `git_env.rs`) pure. File writes go in `scaffold.rs`.
- Edit `brief.md` and `orchestrator.md` only with `crates/ob-ws/tests/golden/brief-workspace.md` in the same change.
- Change `git_env.rs` only with `crates/ob-ws/tests/golden/git-env.json`, edited by hand.
- Inject the clock, liveness probe, git and mux into `verify.rs`, `keep.rs` and `precommit.rs`. Do not call them directly.
- Write the forwarding hook scripts of `git_env.rs` at 0755 in a 0700 folder.
- `hooks.rs` runs `hooks.<name>` with `sh -c` in the worktree and stops at the first failure. An unreadable config logs and passes.
- Add a workspace-key table entry in `keys.rs` only with `crates/ob-life/tests/fixtures/key-owners.json` which pins both sides.

- Keep `item brief` and `start` branch-name decisions on the same rules (`start_branch.rs`). A workspace that already holds the item keeps its name.
- Skip `isIceboxed` in any code that lists workspaces for tabs. `entries()` and `workspaceNames()` leave them out.
- Refuse `icebox` on unsaved work, stop apps and checks, write the handoff, then close the tab last.
- Keep launch settings root-only (`agent-launch.<kind>`) so `up`, `tab` and `thaw` keep them.
- Let an agent relaunch only its own workspace with `only_shorthands`. Block `--env` and `--` args.
- Stop the agent's whole process tree on relaunch.
- Record `Claim.reboundFrom` on a re-bind.

- Make `cleanup` report only. It removes nothing.
- Turn a blocker into a review and a failed read into `keep`.
- Keep the `cleanup` skill's verdict table in step with `Reason`.
- Call `git.fetchOnce` in `start`, `addWorktree` and `checkout`. Only `cleanup` fetches unconditionally.
- Never store a read recorded for a later pass.
- Keep the cleanup limits in the root-only `life.cleanup` config.
- Create every workspace under a name from `names.rs` (`Origin::Fresh`). Only the watch bringing back its own removed workspace reuses a name (`Origin::Revive`). Join an existing workspace only when it holds the same claim.
