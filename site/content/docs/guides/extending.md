+++
title = "Extend overbridge"
weight = 8
+++

A team or a person can extend overbridge without a fork.

## Extend a skill

Write the instructions in a Markdown file at `<dir>/<skill>/<phase>.md`, such as `ship-pr/pr-body.md`. Use `all/prose.md` for every skill with a `prose` phase. Keep team files in a shared folder:

```yaml
# <root>/config.yml
skill-extensions:
  - ~/team-skills/overbridge-ext
```

A repo's own `.overbridge/ext/` wins over it. `overbridge ext list` shows what is found, and the [phases](@/docs/reference/manual.md#skill-extensions) are in the manual.

## Add a command

Put an executable named `overbridge-<name>` on PATH and run it as `overbridge <name>`. A workspace's Claude may run it too, so only add commands you are happy for it to run.

## Add a mod

A mod is your own Claude Code plugin. Install one from outside Claude, such as from the workspace's terminal:

```sh
overbridge mods install <git-url|path>
overbridge mods ls
```

To stop loading a mod, switch it off on the window's Mods page under Settings, or list its name in `mods-off` in the root `config.yml`. That covers installed and bundled mods and applies at the next start or resume. What a mod draws shows only in the Claude Code view; its hooks run in both views. Only you can change the list: agents are refused.

## Decorate cards and lists

A decorator adds your facts to workspace cards and to the Work and PRs lists. These two add a re-review marker to a review request and a PR number beside a Jira key:

```yaml
# <root>/config.yml
decorators:
  - id: rereview
    run: my-prs rereview         # prints { "<url>": { "badges": [{ "text": "⟳ re-review", "color": "yellow" }] } }
    lists: [prs]
  - id: pr-of-ticket
    run: my-prs ticket-prs       # prints { "ENG-39494": { "fields": { "pr": "#4353" } } }
    lists: [tickets]
```

The first can be `jq` over the rows on stdin, marking a request whose latest review of yours is on an older commit:

```sh
jq '.viewer as $me | [.prs[] | select(.table == "reviews") | . as $p
    | ($p.reviews // [] | map(select(.author == $me)) | last) as $r
    | select($r and $r.commit and $r.commit != $p.head)
    | { key: $p.url, value: { badges: [{ text: "⟳ re-review", color: "yellow" }] } }] | from_entries'
```

Run `overbridge decorators refresh` from your own command when its output changes, so the change shows at once. Fields and limits are under [decorators](@/docs/reference/manual.md#decorators).

## Add keys, buttons and hooks

[Key bindings](@/docs/reference/manual.md#key-bindings), [header buttons](@/docs/reference/manual.md#buttons) and [hooks](@/docs/reference/manual.md#hooks) run your commands. They are read only from the root `config.yml`, so checking out a branch never runs what the branch says.
