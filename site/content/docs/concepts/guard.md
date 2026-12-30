+++
title = "The guard"
weight = 3
+++

Every workspace gets a generated `.claude/settings.json` with an `overbridge guard` PreToolUse hook. It fails closed.

- No file access in other workspaces, and no writes outside the workspace's own folder.
- No raw `git switch`, `git checkout <branch>`, `gh pr checkout` or `git worktree`.
- Only an allow list of `gh stack` commands: `init`, `add`, `up`, `down`, `top`, `bottom`, `push`, `submit`, `rebase`, `sync`, `view`.
- No workspace admin commands.
- From the next major release, no `gh pr`, `gh issue`, `gh run`, `gh search` or `gh api` and no request to `api.github.com`. The refusal names the overbridge command to use. `OVERBRIDGE_NEXT=1` turns it on now.
- No waiting with `sleep`. A sleep in a waiting loop, or a sleep of 30 seconds or more, is refused, and the refusal names what to use instead, such as `overbridge wait`. A short pause is allowed. `check-wake: false` turns this off.

Each workspace also gets a private scratch folder, `<root>/.overbridge/tmp/<ws>`, set as its agent's `TMPDIR`.

## Adjusting it

The root `config.yml` can add to the guard for every workspace. A repo's own `overbridge.yml` cannot, so a checked-out branch can never loosen it.

```yaml
guard:
  read-paths:              # under the root, but readable from any workspace
    - ~/workspaces/.seeds
  local-dirs:              # readable only by a local-dir workspace
    - ~/.claude/projects
  deny:                    # more Bash commands to block
    - pattern: '\bnpm\s+publish\b'
      reason: publishing is for the user, not a workspace Claude
```

An agent that needs a rule changed files a proposal with `overbridge guard propose`; you apply it.

A command the guard blocks can still be run once: the agent asks with `overbridge request`, you decide, and no model decides anything. The agent cannot approve, list or edit its own requests. A turn that read outside text, such as GitHub or the web, marks its request as tainted, which is a flag for you to read the command closely. See [requests](@/docs/reference/manual.md#requests).

## Local-dir workspaces

The folders in `local-dirs` are refused to every workspace, apart from its own saved tool results. A workspace started with `overbridge start <repo> <id> --local-dir` (or `--task`) reads them with its Read, Grep and Glob tools. An agent cannot run that itself: it asks with `overbridge request` and you approve. No workspace reaches the folders through Bash, and writes go through `overbridge request` too.

## Limits

<div class="callout warn" role="note"><p>The guard is a guardrail, not a sandbox. Bash is checked by pattern, so an obfuscated command can get past it. On macOS the default filesystem ignores case, which the guard's path checks do not.</p></div>

To audit what agents reach for, see [Sandbox](@/docs/guides/sandbox.md).
