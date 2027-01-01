# overbridge

**One agent per task, each in its own workspace.** overbridge gives every issue or ticket its own git worktree and Claude Code session, and the session cannot touch any other workspace.

[Manual](https://daviddudson.github.io/overbridge/docs/) · [Install](https://daviddudson.github.io/overbridge/hangar/) · [Changelog](https://daviddudson.github.io/overbridge/changelog/)

## Why

- **Parallel without collisions.** Repos are cloned once, bare. Each workspace is a worktree of that clone, and each claims the branch or PR it is on, so two agents never work the same branch or issue.
- **A guard around every agent.** A PreToolUse hook blocks file access in other workspaces, writes outside the workspace, raw branch switching and admin commands. It fails closed.
- **Questions wait for you.** An agent's question does not time out (root `config.yml` `question-timeout`: `never` by default, or `60s`, `5m`, `10m`). While one is unanswered, the agent cannot commit, push or open a PR.
- **Approvals you pick.** `agent.approvals` in the root `config.yml` says which changes wait for your approval: `agent-files`, `readmes`, `docs` and `comments` (on by default, the rest off).
- **Comments you allow.** `comments.mode` under `repos.<name>`, `owners.<owner>` or `defaults` in the root `config.yml` rules agent comments on GitHub and Jira. `proposal` makes agents draft them in Proposals, and only your approval posts them. A PR with a waiting draft does not merge. `none` stops them. The default is `all`, and `proposal` from the next major release. Settings > Commenting edits it, globally and per repo.
- **Local review where it matters.** Finished work waits for your review before it ships, except on repos where your GitHub role is ADMIN (owner). `agent.local-review` under `repos.<name>`, `owners.<owner>` or `defaults` in the root `config.yml`, or `watch.local-review` for every repo, overrides that.
- **Your editor and IDE.** Simple edits open in `editor` from the root `config.yml`, else `hx`, `$VISUAL` or `$EDITOR`. The IDE is a repo's or `defaults`' `ide`, else `$OVERBRIDGE_IDE` or `$IDE_EDITOR`, else `$EDITOR`. From the next major release `$VISUAL` and `$EDITOR` come before `hx`, and the IDE ignores `$EDITOR`.
- **Top buttons in your order.** `button-layout` under `repos.<name>`, `owners.<owner>` or `defaults` in the root `config.yml` orders and hides the configured `buttons`, and Settings > Top buttons edits it.
- **Mods off.** `mods-off` in the root `config.yml` lists Claude Code mods, installed or bundled, that no workspace loads from its next start or resume. Settings > Mods edits it; agents cannot.
- **Settings the app saves.** `app-settings.json`, beside the root `config.yml`, takes the same keys except `owners`, and of `hooks` only `enabled`, so it never adds a command. `hooks.enabled.<hook>: false` switches a hook off; every hook is on by default. `config.yml` wins key by key, except that `repos.<name>` in the app file also beats that repo's `overbridge.yml` and the `defaults` and `owners` lines. Agents cannot write it, and `config check` validates it.
- **A loop you approve.** The agent plans, you approve, it implements, reviews its own diff and opens the PR. The watch wakes it when CI fails, a conflict appears, a review bot comments or its stack parent merged under it. A wake resumes the last conversation unless it is both cold and large, then starts fresh (`watch.session`, default `auto` per wake type; `watch.auto-idle-minutes`, `watch.auto-context-tokens`); `watch.auto-sync` and `hooks.sync-conflict` settle what needs no agent. A session killed mid-turn, by a signal or a reboot, is reopened on its conversation and told which calls, question, checks, waits and tasks it left behind. On repos you own, a ready PR merges by itself (`watch.automerge`).
- **Auto-merge.** `agent.auto-merge: true` under `repos.<name>`, `owners.<owner>` or `defaults` in the root `config.yml` turns on GitHub auto-merge for every open PR you authored against the default branch of a registered repo, claimed or not, once it is not a draft and nothing is stacked on it. It needs the watch on and **Allow auto-merge** in the repo's GitHub settings; where that is off, the automation log says so. GitHub does the merging: overbridge never merges a PR for this setting. Off by default.
- **Cron schedules.** `schedules.jobs.<name>` in the root `config.yml` takes a `cron` expression, a registered `repo` and a `task`, read in `schedules.time-zone` (default `UTC`). A skipped local time runs that much later and a repeated one runs once. None are set by default and `config check` reports a bad one. obd starts a due task in a workspace of its own, never twice at once, runs missed times once, and holds at `max-workspaces`. No spend limit is enforced: see the configure guide.
- **Ready or draft.** `agent.pr-open` under `repos.<name>`, `owners.<owner>` or `defaults` in the root `config.yml` opens PRs as `draft` (default), `ready`, or `ready-on-green`: a draft whose body carries `<!-- ready-on-green -->`, which the server marks ready once its checks pass. It needs the watch on and acts only on your own PRs that a workspace claims or watches. A PR with no checks stays a draft, as does one with no marker or whose ready or draft state was ever changed. Do not use it where CI skips drafts: skipped checks can read as passed.
- **Your commit convention.** `agent.commit-subject: "{type}({scope}): {id} {summary}"` sets the commit subject and PR title, and `agent.attribution: false` leaves attribution lines out. Set them in a repo's `overbridge.yml`, or under `repos.<name>`, `owners.<owner>` or `defaults` in the root `config.yml`.
- **Model and effort per role.** `agent-roles.<role>.model` and `.effort` in the root `config.yml` set what each kind of agent starts with. `repos.<name>.agent-roles` overrides them for one repo, the orchestrator excepted. Settings, Agents edits both.
- **PR writes through overbridge.** Agents create, edit, ready and merge PRs with `overbridge gh pr` or the `gh_pr_*` tools: each call is metered, guarded and recorded.
- **One window.** A native GUI with the workspace list, agent, diff and turns, backed by a daemon (`obd`) and MCP tools for agents. Left idle, it shows your workspaces as a screensaver; the `screensaver` section of `config.yml` (`enabled`, `idle`, `labels`, `races`) sets it. State icons, and the inbox, task and criteria icons, are ship and engineering drawings that move while a machine is at work; `gui-views.animate: false` holds them still. `gui-chat.sessions: true` (off by default) lets `obd` run a workspace's agent as a message stream instead of a terminal; with `gui-chat.enabled` too, the agent pane heading switches a workspace between the two, between turns, and the SDK view answers the agent's questions together.
- **Local-dir workspaces.** `guard.local-dirs` in the root `config.yml` lists folders below `~` that only a workspace started with `start --local-dir` reads, a start you run yourself or approve through `overbridge request`.
- **Observable.** History and stats never store prompt text or secrets. An observe-mode sandbox, on by default, logs what agents would have been refused, including Claude in Chrome tool calls unless `sandbox.allow-mcp` lists `claude-in-chrome`.

## PR labels from work items

Root `config.yml` rules label a PR from its work item when it is created. Each layer of a stack uses its own item, and every matching rule adds its labels:

```yaml
pr-label-rules:
  - add: [team-payments]
    fields: { customfield_10001: [Payments] } # also: labels, priority, parent
```

## Providers

overbridge detects the languages, build tools, reviewers, CI and trackers of each repo from its files, its origin and its config. `overbridge providers ls [path]` shows which are active and why. Override one by name under `providers` (`providers: { nx: { enabled: false } }`), in the repo file or in `config.yml` under `defaults`, `owners.<owner>` or `repos.<name>`: the root config wins over the repo file, the repo file over detection, and a declared `project-management.name` decides the tracker. A repo file cannot disable a review, CI or ticket provider. The result narrows what is offered and never refuses a call: a workspace's MCP tool list leaves out tools whose provider no checkout has (CI rerun and logs without GitHub Actions), and the review panel skips the personas of a provider the config turns off. Detection runs nothing the repo chose and never loosens a guard rule.

## Tracker sync

`project-management.sync` in a repo's `overbridge.yml` keeps the items workspaces claim in step: `assign: true` assigns an unassigned one to you, and `status` names what each stage (`todo`, `in-progress`, `in-review`, `done`) writes. On GitHub, `status.project` names the Projects board.

On Jira, overbridge calls the REST API of the server in jira-cli's config (`jira init`) with `JIRA_API_TOKEN` from the server's environment; a token kept in the keychain or netrc is not read. The server must be `https`, or `http` on this machine. `status` takes Jira status names and no `project`: a block that names one is ignored, so a Jira repo that inherits one sets `project: null`. A ticket at or past a stage's status, or done, is not moved. Where no single transition reaches the target, overbridge takes the shortest route it has learned: it saves the status names each ticket offers (never transition ids) in `jira-transitions.json`, so a longer route works once tickets have been seen along it. No route passes through a done status.

On Jira, `fields` maps a field id to the value a blank field takes when a ticket is claimed or filed (`active-sprint` is the board's active sprint), and `labels` are added to it. A set field is never overwritten; a field Jira refuses is skipped and reported. `estimate-field` names the field `scope-item` writes its estimate to (`item edit --estimate`), again only when blank.

## Quick start

```sh
overbridge init
overbridge repo add app git@github.com:you/app.git
overbridge up
overbridge start app 12    # workspace gh-app-12 on issue 12
```
## Install

You need Claude Code 2.1.139 or later, `git` and `gh` on your PATH, and a desktop to show the window.

```sh
nix profile install github:DavidDudson/overbridge   # home-manager: homeManagerModules.default, see docs/manual.md
```

That compiles from source. For prebuilt `ob`, `obd`, `ob-hook` and `ob-gui` on x86_64 and aarch64 Linux, use the `release` branch, which follows the latest stable release: `github:DavidDudson/overbridge/release`.

Or `brew install DavidDudson/tap/overbridge`, or unpack a [release archive](https://github.com/DavidDudson/overbridge/releases) and link its `ob` as `overbridge`, and its `ob-gui`, from a folder on your PATH. Linux (x86_64, aarch64) and macOS (Apple silicon). More in the [install guide](https://daviddudson.github.io/overbridge/hangar/).

## Releases

Versions are CalVer, `YYYY.M.PATCH`, in stable and nightly [channels](docs/manual.md#release-binaries). overbridge has had three epochs: 1 was the Bun version, 2 is the TUI and 3 is the GUI. They are names only and do not appear in the version number.

## Documentation

| | |
|---|---|
| [Start](https://daviddudson.github.io/overbridge/hangar/) | install, first workspace |
| [Concepts](https://daviddudson.github.io/overbridge/docs/concepts/) | workspaces and claims, orchestrator, guard, watch, daemon |
| [Guides](https://daviddudson.github.io/overbridge/docs/guides/) | work loop, skills, GUI, [GUI development](https://daviddudson.github.io/overbridge/docs/guides/gui-development/), sandbox, stats export |
| [Reference](https://daviddudson.github.io/overbridge/docs/reference/) | CLI, tools, configuration (including how each repo releases, the `release` block and its `staging-environment`), environment |
| [Full manual](docs/manual.md) | every screen and command in one file, including keys such as `project-management.pr-scope` (`owner` finds an item's open PRs in your other repos) |

## Contributing

`just check` runs the local gates; CI adds the GUI, docs-site, macOS clippy and Nix jobs. `just docs` builds the docs site. See the [contributing guide](https://daviddudson.github.io/overbridge/docs/project/contributing/).

## Licence

Licensed under the [GNU General Public License v3.0 or later](LICENSE) (`GPL-3.0-or-later`).

Code contributed before the relicense was released under the MIT licence, kept in [LICENSE-MIT](LICENSE-MIT); the combined work is distributed under the GPL.
