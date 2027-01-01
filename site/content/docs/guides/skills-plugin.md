+++
title = "Skills and plugin"
weight = 6
+++

Every workspace and orchestrator Claude loads two plugins: `overbridge` (`plugin/`) and `overbridge-review` (`plugin-review/`). You don't install them. Run a skill as a slash command. Some, such as `loop-item` and `mob-review`, also run when you ask in your own words. [Skills](@/docs/reference/skills.md) describes each one.

## `overbridge`

| To | Skills |
|---|---|
| run a work item | `loop-item`, `scope-item`, `plan` |
| run many items in order | `armada` |
| ship and keep a branch current | `ship-pr`, `pickup`, `merge-main` |
| approve changes before they land | `propose-changes` |
| resume earlier work | `read-handoff` |
| work inside and across workspaces | `workspace`, `workspace-admin` |
| drive from the orchestrator | `whip`, `cleanup` |
| maintain dependencies and architecture | `update-library`, `audit-vulns`, `audit-arch` |
| speed up and cheapen CI | `audit-ci` |
| learn from recorded history | `audit-history` |
| check everything at once | `audit-everything` |
| write and shorten text | `writing`, `distill` |

## `overbridge-review`

`mob-review` runs a panel of `persona-*` reviewers over a pull request or branch. `update-personas` lints them and checks their pinned versions. Add your own personas per repo or for all repos: see the [Claude Code plugin](@/docs/reference/manual.md#claude-code-plugin) reference.

## Extending

The root `config.yml` can [extend skills](@/docs/reference/manual.md#skill-extensions) without editing them. Workspace Claudes also load the bundled mods (plain JavaScript hooks); `overbridge mods ls` lists them. The `keep-question` and `keep-question-form` mods keep a question asked from a Code Mode script open past the script's time limit: it stays on screen until you answer, and the answer arrives as a prompt.

The agent calls overbridge through [native tools](@/docs/reference/tools.md), not shell commands.
