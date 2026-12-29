# compact-work

A Claude Code mod for overbridge workspaces. It keeps the transcript short and leaves the bottom of the screen to Claude: no band above the
prompt and no status line entry.

- Tool rows are one coloured line: what the call touched and how it went, never what it printed. The verb is tinted by the kind of work
  (look, change, run, agent, other), line counts are green and red, and the glyph shows the outcome. `✓ Read  src/top.ts · L120-159 of 400`,
  `✓ Grep  TODO · 5 lines in 2 files`, `✓ Bash  Commit · committed 1a2b3c4, pushed task/x`, `✓ Agent  Find callers (Explore) · 14 tools, 2m 3s`.
  A failed call is cut to its exit code and last line (`✗ Bash  tsc · exit 1 · TS2322: ...`); a run whose output reports failed tests behind
  exit 0 is a warning (`! Bash  just test · tests failed`). Paths are relative to the cwd and cut from the front. Result blocks stay hidden;
  ctrl+o shows them.
- A REPL script's row names why it ran (its `description`, never the code) and sums up the calls it made: `✗ Run  Updating the row summary ·
  2 commands · read 1 · edited 1 +4/-1 · 1 failed - 0:14`. Its failed calls (with their first error line) and changed files draw under it;
  the rest stays behind ctrl+o. When two scripts end at once their calls cannot be told apart, so each draws its own row.
- Repeat updates of one file in a request fold into the first row (`✓ Update  a.ts +9/-3 · 3 edits`); the later ones draw nothing.
- A run of identical Read rows (polling one output file, say) folds into its first row (`✓ Read  …/tasks/b1.output · 1 line ×56`). Another
  tool row, or a read whose range or content differs, ends the run. Like the update fold, the first row shows the count when it next renders.
- The mod adds a prompt instruction asking Claude for a `description` on every REPL call, and one line of why before each call or batch; the indented row under it is the what. It is a
  request, not enforcement: a call made with no text before it still shows its row.
- It also tells Claude to keep tables and other must-read text out of the gap between a tool result and the next call. Claude Code can
  show text written there as a one-line `· summary` and keep nothing else, with or without the mod, so no render hook can bring it back.
  Such text goes in the reply that ends the turn, or as plain text in `AskUserQuestion` option descriptions.
- The same instruction covers polling (Code Mode's `Poll`, `sleep`, re-reading an output file, any wait loop): each poll gets its line of
  why, naming what Claude waits for, and polling that may last more than 1 minute in total waits on the user's permission, asked with
  `AskUserQuestion`. Since `Poll` rows are hidden, that line is often the only trace of the wait.
- The mod enforces that limit for `Poll` and sleeps only (re-reads of a file are left to the instruction). It counts the main loop's
  polling since the last prompt: a `Poll`'s whole wait, a loop that sleeps (`while …; do sleep 5; done`, `for (…) await sleep(ms)`) for its
  whole run, and for any other command only the sleeps it names (`sleep 2 && just test` counts 2 s). Calls that overlap count their shared
  time once, and a `sleep` inside quotes (a commit message, an `rg` pattern) is data, not a wait. Once the total passes 60 seconds, or a
  call names more sleep than is left, the next polling call is refused with a message telling Claude to ask. The check runs before a call,
  so one `Poll` that starts inside the budget can still wait past it.
  A `Poll` that starts while a required wait is pending is free: an `Agent` call, a background agent not yet finished (for up to
  30 minutes from launch), `review_coderabbit` or `propose_review`. Sleeps and sleep loops stay limited then. An answered `AskUserQuestion` lifts the limit until the next prompt
  when it followed a refusal or its question mentions waiting or polling. Subagents are not limited, since they cannot ask the user. Turn
  it off with the `limitPolling` option in `/config`.
- Tool rows are indented under the message they belong to. A run of calls that is not just reads and searches (shell commands, say)
  lists each call as its own row, with the command's description, instead of `Ran 6 shell commands`.
- An edit or write row names the file by folder and file name (`deep/a.ts`) and has ✎ (open in the editor, `zed://`) and ↗ (open at HEAD on
  GitHub) beside 👁, the same links replies carry (`overbridge diff open`).
- A row that changed a file (an edit, or a shell command that wrote one) ends in 👁: press it to open a targeted panel in the diff column
  with only that change. It runs `overbridge diff panel toggle --edit <tool call id> --path <file> --turn-at <turn start>`: an Edit, Write or
  MultiEdit shows exactly that call's hunk; a file a shell command wrote shows its change in the turn the row belongs to. The panel takes the
  diff column in every scope (the branch scope's `less` is swapped for the viewer while it is open), nothing in the main diff moves or
  expands, and Esc, `q`, 👁 again or 30 seconds with no key puts the previous view back.
- A folded run of reads and searches names what it touched (`✓ Read top.ts, sidebar.ts +3 · Grep TODO`), not only how many.
- Only the current turn is drawn in full. Each earlier turn collapses to two lines: its prompt's first line, then what it used, its
  line counts, failures, git work and its time (`Read ×15, Bash ×10 +10/-20 · committed 1a2b3c4 👁 2:31`). 👁 opens that turn's
  diff, as on the closing line below. Its tool rows and results draw nothing; ctrl+o still shows prompts and tool rows in
  full. Replies are never collapsed, so text meant for the user stays readable, and an `AskUserQuestion` row and its answer always draw in full
  (the engine's own view, never the one-line row), in any turn; the other calls of a group holding a question keep their rows. A run of tool calls hides only the calls of past turns, so calls after a `Poll` that began a new turn still draw. A turn starts at each prompt, and at each turn the engine starts with no
  prompt (a background task's notice, say); a prompt typed while a turn runs waits for that turn to end. Turn it off with the
  `collapsePastTurns` option in `/config`. Rows are tagged with their turn as they are added, so
  rows drawn before the mod loaded (a resume, a reload) stay in full, and outside fullscreen a row that has scrolled away keeps
  what it drew.
- A finished call's row ends in its time in grey (`✓ Bash  just test · 3 lines - 2:31`), from when it was allowed, so a
  permission prompt's wait is not counted; calls under a second show none. A folded group shows the sum of its calls.
- The line that closes a turn says what the turn did: `Baked for 1m 4s · 12 tools · 1 failed · 3 files · committed 1a2b3c4`. When the
  turn changed files it ends in 👁 too: it opens the panel on exactly that turn's files and hunks (its start tree against its end tree, from
  overbridge's per-turn ring of the last 20), however many turns came after.
- A diff pasted in a reply folds to one line with its files and counts, in every view (ctrl+o does not unfold it). When it names a file
  changed in this request, 👁 opens the panel on the turn that is running (or ran last), filtered to that file; otherwise `/copy` still has the text.
- While a TodoWrite plan runs, the spinner names the step in progress in place of its random word. Code Mode's `Poll` rows that came back empty, and a REPL call whose
  work is only the tools it calls (`tools.Skill`, `tools.AskUserQuestion`, `tools.mcp__…`: each draws its own row), are hidden unless one fails.
  A `Poll` that delivered an event (a script's result, a notification) draws, since it is where that output shows. A script that also runs a
  shell (`$`, `tools.Bash`, `tools.Monitor`) or the file helpers, or plain JS with no tool call, keeps its `Run` row.
- Each file change runs `overbridge diff focus <file>`: an open `overbridge diff viewer` re-reads git and jumps to that file (held while a
  targeted panel is open, applied when it closes). In the viewer, `[` and `]` step back and forward through the recent files.

It ships with overbridge: every workspace Claude loads it from the installed package, so an upgrade brings the new version. To work on it, link
your checkout over it with `overbridge mods install ./mods/compact-work --name compact-work-dev` (from outside a workspace; agents cannot install
mods); a mod you install with the same plugin name overrides the bundled one.

The mod is plain JavaScript (`hooks/*.mjs`, `hooks/register.jsx`), with no build step. `just test-mods` runs its specs on node's test runner.
