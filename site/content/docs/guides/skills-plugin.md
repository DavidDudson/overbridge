+++
title = "Skills and plugin"
weight = 2
+++

`plugin/` ships the Claude Code skills each workspace loads. The main ones:

| Skill | What it does |
|---|---|
| `workspace`, `workspace-admin` | how to work inside a workspace, and the admin commands |
| `loop-item`, `scope-item` | the work loop and its scope gate |
| `ship-pr` | commit, review, PR, stacks, green build, bot feedback |
| `pickup` | action PR review feedback; resolve bot threads |
| `merge-main` | merge or rebase the default branch in |
| `update-library`, `audit-vulns`, `audit-arch` | dependency and architecture work |
| `audit-history` | where time and context went, from recorded history |
| `whip`, `cleanup` | from the orchestrator: nudge unfinished workspaces, report what to remove |

Skills can be extended from the root `config.yml` without editing them. Bundled mods (plain JavaScript hooks) load into every workspace Claude too; `overbridge mods ls` lists them.

The agent calls overbridge through [native tools](@/docs/reference/tools.md), not shell commands.
