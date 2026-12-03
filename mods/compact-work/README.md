# compact-work

A Claude Code mod for overbridge workspaces.

- Above the prompt: the task's **Outcome** (the model's own `Outcome:` line, asked for through `prompt.compose`), the files it
  changed (`- Update foo.ts +23/-3`, `Created`, `Deleted`; no inline diffs) and plan progress from TodoWrite
  (`Plan 3/7 · adding a button to x/y · next: ...`). The status line shows the same progress.
- Tool rows are one line (`✓ Bash  just check`); output stays hidden unless the call failed or ctrl+o is on.
- Each file change runs `overbridge diff-focus <file>`: an open `overbridge diff-viewer` re-reads git and jumps to that file.
  In the viewer, `[` and `]` step back and forward through the recent files. A file line in the band is a button that does the same.

It ships with overbridge: every workspace Claude loads it from the installed package, so an upgrade brings the new version. To work on it, link
your checkout over it with `overbridge mods install ./mods/compact-work --name compact-work-dev` (from outside a workspace; agents cannot install
mods); a mod you install with the same plugin name overrides the bundled one.
