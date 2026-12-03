# compact-work

A Claude Code mod for overbridge workspaces. It keeps the transcript short and leaves the bottom of the screen to Claude: no band above the
prompt and no status line entry.

- Tool rows are one coloured line: what the call touched and how it went, never what it printed. The verb is tinted by the kind of work
  (look, change, run, agent, other), line counts are green and red, and the glyph shows the outcome. `✓ Read  src/top.ts · L120-159 of 400`,
  `✓ Grep  TODO · 5 lines in 2 files`, `✓ Bash  Commit · committed 1a2b3c4, pushed task/x`, `✓ Agent  Find callers (Explore) · 14 tools, 2m 3s`.
  A failed call is cut to its exit code and last line (`✗ Bash  tsc · exit 1 · TS2322: ...`); a run whose output reports failed tests behind
  exit 0 is a warning (`! Bash  just test · tests failed`). Paths are relative to the cwd and cut from the front. Result blocks stay hidden;
  ctrl+o shows them.
- A row that changed a file (an edit, or a shell command that wrote one) ends in 👁: press it to jump the diff column to that file.
- A folded run of reads and searches names what it touched (`✓ Read top.ts, sidebar.ts +3 · Grep TODO`), not only how many.
- The line that closes a turn says what the turn did: `Baked for 1m 4s · 12 tools · 1 failed · 3 files · committed 1a2b3c4`.
- A diff pasted in a reply folds to one line with its files and counts, in every view (ctrl+o does not unfold it). When it names a file
  changed in this request, 👁 jumps the diff column there; otherwise `/copy` still has the text.
- While a TodoWrite plan runs, the spinner names the step in progress in place of its random word. Code Mode's `Poll` rows are hidden
  unless one fails.
- Each file change runs `overbridge diff-focus <file>`: an open `overbridge diff-viewer` re-reads git and jumps to that file.
  In the viewer, `[` and `]` step back and forward through the recent files.

It ships with overbridge: every workspace Claude loads it from the installed package, so an upgrade brings the new version. To work on it, link
your checkout over it with `overbridge mods install ./mods/compact-work --name compact-work-dev` (from outside a workspace; agents cannot install
mods); a mod you install with the same plugin name overrides the bundled one.
