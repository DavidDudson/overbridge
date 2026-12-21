+++
title = "The guard"
weight = 3
+++

Every workspace gets a generated `.claude/settings.json` with an `overbridge guard` PreToolUse hook. It fails closed.

- No file access in other workspaces, and no writes outside the workspace's own folder.
- No raw `git switch`, `git checkout <branch>`, `gh pr checkout` or `git worktree`.
- Only an allow list of `gh stack` commands: `init`, `add`, `up`, `down`, `top`, `bottom`, `push`, `submit`, `rebase`, `sync`, `view`.
- No workspace admin commands.

Each workspace also gets a private scratch folder, `<root>/.overbridge/tmp/<ws>`, set as its agent's `TMPDIR`.

## Adjusting it

The root `config.yml` can add to the guard for every workspace. A repo's own `overbridge.yml` cannot, so a checked-out branch can never loosen it.

```yaml
guard:
  read-paths:              # under the root, but readable from any workspace
    - ~/workspaces/.seeds
  deny:                    # more Bash commands to block
    - pattern: '\bnpm\s+publish\b'
      reason: publishing is for the user, not a workspace Claude
```

An agent that needs a rule changed files a proposal with `overbridge guard propose`; you apply it.

## Limits

<div class="callout warn" role="note"><p>The guard is a guardrail, not a sandbox. Bash is checked by pattern, so an obfuscated command can get past it. On macOS the default filesystem ignores case, which the guard's path checks do not.</p></div>

For an audit of what agents reach for, see [Sandbox](@/docs/guides/sandbox.md).
