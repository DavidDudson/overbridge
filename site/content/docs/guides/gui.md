+++
title = "GUI"
weight = 4
+++

The native window `ob-gui` is overbridge's interface: `overbridge`, `overbridge up` and `overbridge gui` open it. The program is the one named by `OVERBRIDGE_GUI_BIN`, else `ob-gui` beside the running `overbridge`, else `ob-gui` on your PATH.

The default Nix package, Homebrew and the release archives include `ob-gui`. On Linux, the archive and Homebrew builds load the system's Wayland or X11, xkbcommon, fontconfig, freetype and Vulkan libraries. On NixOS use the Nix package (`#gui` is the window alone), which wraps them in. From source, run `cargo build --release -p ob-gui`; on macOS that needs Xcode for the Metal shader compiler. There, Cmd-Q quits, and Cmd-C and Cmd-V copy and paste in a terminal. Pasting an image sends the program Ctrl-V, so Claude Code attaches it, and a file copied in Finder pastes its path. Dropping files on a terminal pastes their paths. With a release archive, link `ob-gui` onto your PATH beside `overbridge`. An archive install upgraded from a release without the window gets it on a second `overbridge upgrade`.

### Overbridge.app on macOS

The Apple silicon archive and Homebrew install carry `Overbridge.app`. Copy it into Applications once; with Homebrew:

```sh
cp -R "$(brew --prefix overbridge)/libexec/Overbridge.app" /Applications/
```

Opening it reads your login shell's environment, starts the server if none answers and opens the window. It picks up a newer `ob-gui` by itself after an upgrade. An archive installed before the app existed gets it from the next release `overbridge upgrade` installs; run `cp -R` again if a release note says the app changed. It needs the `overbridge` install it came with, and writes to `~/Library/Logs/Overbridge.log`.

The app is not signed with an Apple developer certificate or notarized. Homebrew does not quarantine what a formula downloads, so it opens without a warning. A copy from an archive your browser downloaded is quarantined: allow it under System Settings, Privacy & Security, Open Anyway.

## Screens

The title bar lists the screens, and a bare function key opens one: Orchestrator (the orchestrator's thread), Fleet (your workspaces), Reviews (your pull requests and reviews asked of you), Work (tickets, as a list grouped by repo, with blocked ones hidden until **Show blocked** is on, as a graph, or as a Kanban board), Repos (every registered repo and its default branch CI), Running (apps), Checks (the check queue and call history), Finished (removed workspaces and what became of each step), Perf (timings, resources and failures) and Armada (each armada's remaining work and dependency order). [GUI keys](@/docs/reference/gui-keys.md) lists their keys.

The sidebar is on Fleet, Reviews and [Armada](@/docs/guides/armada.md) only. Every other screen takes the whole width. Keys for the workspace list do nothing there or on Armada.

The search field above the workspace list, which `/` focuses, filters the list by workspace name, title, branch, repo, PR or ticket as you type and marks what matched. The letters of a word need only occur in order, so `fzsr` finds "fuzzy search", and `resume` finds "Résumé". The arrows move through what is left, Enter opens the selection and Esc clears the search.

`?` lists every key, with the current screen's first. `Ctrl-K` (also `Cmd-K` on macOS) opens global search: the same actions, and a jump to a workspace. Results are grouped by kind. Before you type it lists what you picked recently and the commands. It matches the same way and lists the closest match first. An entry that can't run says why. Where a result has more than one action, `Tab` picks one and `Enter` runs it.

## Finished workspaces

The Finished screen opens with `F8` or the archive button at the foot of the sidebar. It lists removed workspaces under Today, This week and Earlier, each with its ticket, priority, repo, how it ended and its age. The find field, which `/` focuses, filters by ticket, title, repo, state, pull request title or follow-up and marks what matched. The arrows move through what is left and Esc clears it.

{{<demo name="gui-finished-search" />}}

The picked workspace opens on a summary: how it ended and who merged or closed it, its size and a link to the pull request, then **Outcome**, **What shipped** (the note the agent writes at ship time) and **What was left**. **Decisions** (answered questions, settled review findings and proposals, each with who decided and when) and **Left for later** (follow-up tickets with their links, and findings still open) come next, both open and left out when empty. **Diff**, **Cost**, **Checks** and **Steps** fold below them, each closed one showing a one-line digest; **Checks** starts open when one failed or did not run, and **Expand all** opens every section. A figure that was never recorded reads **not recorded**.

**Diff** lists the files each pull request or kept branch changed, a layer each, and says why one cannot be read. **Open the whole diff**, the size beside the title or `d` shows it all in a read-only diff, which Esc closes. It still works after the worktree is gone.

{{<demo name="gui-finished-summary" />}}

The **Turn log** section, closed at first, names the number of turns and the agent time. Each turn shows the first line you typed, redacted, how long it took, the context it added, its tool calls and checks, the lines it changed and how it ended. Open one for its files and **Read the whole turn**, which reads the conversation file. Once that file is pruned the figures stay and the turn says the text is gone.

{{<demo name="gui-finished-turn-log" />}}

{{<demo name="gui-finished-decisions" />}}

For a repo whose `release` config says how it releases, the summary also says where the merged change is: released and in which release, waiting for the next one, or the steps still to run, with a button to the repo's page. The list says the same in a few words. Releasing itself stays with your CI: the screen never tags or approves. A change the latest release read no longer lists shows nothing.

{{<demo name="gui-finished-release" />}}

## Settings

The Settings button in the title bar, or Ctrl-, opens Settings. Pick a page on the left, change values and save with Save or Ctrl-S; Discard drops unsaved changes, and a page or the whole screen can be reset to defaults. A value `config.yml` sets for all repos is read-only there and, with a workspace focused, opens the file at its line; a repo can still override it. The Check queue page sets how local checks are queued. The Repos page lists registered repos with their GitHub state and the shell set in `config.yml`, and adds one from a name and clone URL. A dropped repo is removed from `repos.toml` on Save, and one that a workspace uses asks you to confirm first. Its clone stays on disk, so adding the same name again needs the same URL. The Icebox, Cleanup, Stacking, Browser, Guard, Cached results, Sandbox, Language servers, Editor and shell, GitHub and skills, and Window pages each edit a few config keys, shown under each row. On the Guard page you list patterns to block; one added there is refused with "Blocked in Settings." With Settings for all repos, emptying a text value resets it. The Everything else page points to `config.yml` and the manual for settings that have no page. The Card states page gives each workspace state your own label and colour, which cards, badges and counts show after you save. "Find a setting" above the pages (`/`) lists the settings from every page whose name, key or description matches, with their controls; Escape ends the search.

Top buttons lists the buttons `config.yml` defines. Turn one off or move it left or right; the preview shows the header as a workspace will draw it, and saving writes `button-layout`. A button without a `status` command is only in the ⋯ menu. What a button runs is set in `config.yml`, never in the app.

The **Mods** page switches each installed or bundled Claude Code mod on or off from the next start or resume, and names the workspaces whose agent still runs with the old choice. What a mod draws shows only in the Claude Code view.

Settings for, above the pages, switches between all repos and one repo, with a count of what each repo changes. For one repo only the pages it can override are listed, each value reads Same as global until you change it, and Reset to global removes the override. A global value links to the repos where it differs. If your `bindings.gui` already binds `ctrl-,`, your binding keeps the key until the next major release, and the button still opens Settings.

## Welcome

A new install, with no repo registered yet, opens a welcome that explains workspaces, the PR watch, the check queue and armadas, then offers a risk profile. A review and approval page after it sets local review, which changes wait for your approval and plan approval. A last page asks how PRs open and what merges without you. Open it again from the command palette (`Tab: @welcome`), or from the More menu of an open workspace.

| Profile | What it does |
| --- | --- |
| Careful | Local review on, you approve comments, agent files, READMEs, docs and plans, PRs open as drafts and nothing merges on its own |
| Standard | Puts every one of these settings back to its default |
| Hands-off | No approvals, plans run unasked, PRs are marked ready once green, so work in your own repos can merge with no step from you |

The page shows what each profile sets. **Next** saves the chosen one as the default for every repo (a repo with its own setting keeps it), and **Finish** on the last page saves what you picked there. **Skip** writes nothing more, and does not undo an earlier page's save. A value set in `config.yml` keeps that value. If your settings match no profile, **Keep my settings** is preselected. Change any of these later on the Lifecycle and Commenting pages of Settings.

## Screensaver

After 5 idle minutes the window is covered with a picture of your workspaces, each a craft at the planet for its stage. The moon button in the title bar, or **Start screensaver** in the command palette, shows it at once. Any key, click, scroll or pointer move brings the window back, and that input does nothing else. Terminals underneath send no frames while it shows. A software-rendered or reduced-motion window shows a still picture.

Set it in the `screensaver` section of the root `config.yml`, and restart the window to apply it:

```yaml
screensaver:
  enabled: true   # false: it starts only from the palette
  idle: 5m        # how long without input starts it
  labels: true    # false: craft carry no item id or workspace name
  races:          # pin a repo's alien race; others get one from the repo name
    app: stonekin # tallybacks, wardclaws, weavers, haulwhales, drifters, quillwings or stonekin
```

{{<demo name="gui-screensaver" />}}

An armada flies behind a mother ship, which waits beside the planet of its least advanced item, on the black hole's side. Every armada gets its own ship race: the one its first item's repo would fly when no other armada has it, else the next free one. With more than seven armadas, races are shared as evenly as possible.

{{<demo name="gui-armada-fleet" />}}

## Repos

The list on the left has **All repos** and every registered repo, with the state of its default branch and how many of its apps are running. **All repos** shows each one's branch, head commit, subject and when it was read, with **Open the failed run** on a failing one. Click a repo in the list or the table for its own page. A repo's main CI in the status bar, and `g` on one of its apps on Running, open that page too.

Each repo also shows how its last 16 commits on the default branch ended, oldest first. A red one with a pass among those commits says **Broken since #N by X** and how many merges landed on top. A history that could not be read draws nothing.

A repo's page also shows its read-only checkout of the default branch. It syncs when the page opens and every minute while it stays open, and says when it last checked. Local changes there are left alone, and the page says why the checkout did not move. **Open in** your editor opens that folder, and **New workspace from main** starts a workspace on the repo. **Run main** lists each app the repo declares, with its state, port and uptime, and **Start**, **Stop**, **Open** and **Logs**. Its apps take ports no workspace holds, and keep running when you leave the page.

A repo whose [`release` config](@/docs/guides/configure.md#how-a-repo-releases) says how it releases also shows a line under it with its latest release, how many merged PRs are not out, and the age of the oldest. **All repos** lists those PRs, oldest first, and a repo's page groups them under the next release and the latest one. A PR waiting longer than `stale-after` is marked **Stale**. A repo where every merge releases needs `released-when: deployed`. While something is merged and not out, the line ends with **Now**, such as *CI running* or *Needs your OK* (*Up to date* once everything is out), and the repo's page shows each step to release: on main, CI, tag, build, your OK, staging and production, as far as the release style has them. A step with no evidence reads **Not reached**. When the releases cannot be read, the screen says **not known**, never that everything is out.

A repo that was not read never shows as passing. It says **No GitHub repository** (its URL is not on GitHub), **No CI** (the last read found no checks) or **Not read** (no current read).

## Panes

Each side of the split is headed by the icon of what it shows. Point at the icon for the name, and click it to show something else. Alt chords move between workspaces and tabs and show each side pane. [Panes and tabs](@/docs/reference/gui-keys.md#panes-and-tabs) lists them, and [Workspace list](@/docs/reference/gui-keys.md#workspace-list) has the list's own keys.

## Browser

The globe button in the workspace header, the leader then `b`, or the palette shows the workspace's browser beside the agent, and gives the side back. It opens the workspace's running app, with back, forward, reload and an address bar, and takes clicks, the wheel and keys. Ctrl-L moves to the address bar. With no app running, type an address or start the app from the empty pane. With `browser.mode: auto` the side also opens when an app becomes ready, unless you hid it.

The size menu beside the address bar sets the page's real viewport: Fill (the side's own size), Laptop (1440 × 900), Tablet (820 × 1180) and Mobile (390 × 844), both with touch, Half (half your screen's width, its full height) and Custom (type `WIDTHxHEIGHT`, each side 1 to 10000, and press Enter). A page too big for the side is shrunk to fit, never enlarged, and a line under it shows its size and scale. The window remembers the pick.

The browser is headless, uses the workspace's own profile and draws only while its side is on screen. It closes after `browser.idle-close-minutes` hidden, and its memory is shown beside the address bar, apart from the window's. It needs `chromium` on the `PATH`, or `OVERBRIDGE_BROWSER_BIN`. Close a window from `overbridge browser open` for the same workspace first, since only one browser can hold a profile.

With `guard.browser-mcp: true` in the root `config.yml`, the window and the agent share one browser: what the agent clicks, types and opens shows in the pane, and you can use the same tab. A browser an agent is connected to stays open past the idle time. A browser that `overbridge browser open` runs headless is shared the same way.

While the agent is using that tab, the side is outlined, a banner says so and your clicks and keys do not reach the page. Under it is the list of what the agent did, with how long each step took; typed text is never listed. **Stop**, or `Esc` with the page focused, takes the browser back: every browser call of the agent is refused until you press **Let Claude carry on**, even after the browser restarts. The lock ends by itself 30 seconds after the agent's last action. **Allowed in config.yml** opens the file that lets agents in.

**Comment** beside the address bar, or `c` while the page does not have the keyboard, turns on picking: the element under the pointer is outlined, and a click on it takes what should change. Each comment gets a numbered pin on the page and a line under it, marked **Not sent**. **Send** or `Ctrl-Enter` sends the unsent ones to the workspace's agent with the page's address and size and each element's selector and text, marked as data from the page, and shows them **With the agent**. A comment turns **Done** when its element changes or goes. Comments last until the window closes.

{{<demo name="gui-page-comments" />}}

## Panels in their own window

The browser and artifacts sides each have a **Move to its own window** button, so you can put the panel on a second screen. The panel keeps its page or document and follows the workspace you have open in the main window. Its side takes other content while the window is open. The panel's button or key brings the window forward, and closing the window, or picking the panel on a side, returns it to the column. A restart opens with the panel in the column.

## Cinema and Full

The browser and artifacts sides each have **Cinema** and **Full** buttons. Cinema hides the agent and gives the panel the split. Full leaves only the panel and a small bar with the agent's state, the page's address or the artifact's file, the mode and, on artifacts, commenting. `Shift-C` and `Shift-F` do the same while no terminal or page has the keyboard, and `Esc` goes back. The agent keeps running while it is hidden. A restart opens in the normal view, and a window too narrow to split has neither.

## Diff layout

The diff header has a button each for unified, side by side and word diff, and `m` steps through them. Until you pick one, a narrow diff shows unified and a wide one side by side. Your pick applies to every diff and is kept across restarts.

{{<demo name="diff-layout" />}}

## Tasks panel

Beside the acceptance criteria icon, the review feedback icon counts the review findings (the panel's, bots' and people's) that nothing has decided, and shows a tick once all are fixed or skipped. A click shows **Feedback** across from the diff: every finding, with its source and author, its category, the recommended outcome (fix, reply, decline or ask) and the commit it was found in. A possible bug also says how to trigger it and what you see, or is marked **Unproven** when its reviewer could not say. Comments from bots and people appear once the agent has read the PR's review threads. A fixed one reads `abc1234 → def5678`, and a click shows the diff between those two commits at its line. One that is skipped or still open says why, and a click shows the change up to the commit it was found in. A decided finding says who decided it, how (as suggested or differently) and their note, and one an agent left for you reads **Needs you**. On the picked row, **Mark actioned** and **Dismiss** record your own decision.

Either side of the split can show **Tasks**, picked from its menu like the diff or Claude. A click on a workspace's tasks or acceptance criteria icon, or `Alt-K`, shows it on the side beside Claude. The panel counts what is done, marks each task's state, says what raised it (a CI failure, a merge conflict, review comments or a message), shows an inbox icon when a message you did not send opened it, and says what it waits on, and lists acceptance criteria below. It follows the workspace you switch to, and the window remembers it across restarts. Hide it with its close button or `Alt-K`, and the side shows what it did before. A window too narrow to split shows the list in place of the pane, and the same goes for **Feedback**, the inbox, CI, **Requests** and **Proposals**. If your `bindings.gui` already binds `alt-k`, your binding keeps the key until the next major release, and the icons still open the panel.

## Key changes

Either side of the split can show **Key changes**, picked from its menu. It lists the most important changes first, each with its file, lines and why it matters. Click one to highlight those lines in the diff. The list holds the risk marks of your local review, or the key changes of a review held for you, which the Reviews screen also shows in the header over the diff.

{{<demo name="gui-key-changes" />}}

## Inbox panel

`Alt-R` shows **Requests** on one side of the split: what the shown workspace's agent asks you to decide, with the card, its buttons, the queue and your earlier decisions. Again gives the side back. Either side's menu picks it too. While something waits, the PR header counts it, and a click on the count opens the pane. What no workspace owns is counted on the Orchestrator's header and listed there. Approval is offered only while the whole card is in view, so scroll or enlarge a small side first.

Claude can also hand you a command it cannot run itself, such as a sign-in. The card says why it needs you, the folder it runs in and what Claude gets back: what the command prints, never what you type. Claude is paused until you press `a` to run it or `d` to deny it. While it runs, the card shows its output, `o` opens its sign-in page and `s` stops it. A `sudo` command is only shown: run it yourself.

`Alt-P` shows **Proposals** the same way: the changes the shown workspace's agent wants you to approve, to its files or to `config.yml`, one at a time. Each is drawn like a change in the diff, with the same layouts and colours, and a click on a line writes a note on it. `J` and `K` step between the changes of a file. Approve, deny and the other buttons stay under the change. Approval is offered once every changed line has been on screen, so scroll a long change to its end first.

While the shown workspace has something pending and its diff is on screen, Requests or Proposals takes the diff's place, requests first. The keyboard stays where it was, and the first click on the pane only moves the keyboard to it. The diff returns once nothing is pending. To get it back sooner, press the diff key: the same items then leave it alone, and only a new one takes its place. Items that arrived while the diff was off screen leave it alone too. A diff you are writing a note on is left until you finish. Every other side stays as you picked it.

{{<demo name="gui-pending-takes-diff" />}}

{{<demo name="gui-proposals-pane" />}}

{{<demo name="gui-automated-marks" />}}

A click on a workspace's inbox icon, or `Alt-U`, puts what was sent to its agent on one side of the split, and again gives the side back. A window too narrow to split shows it in place of the pane. A click on a message that reached the agent also shows the turns beside it, on the turn that handled it; one that has not says **Not handled yet**. Unread messages come first, open, ordered by what they are about and then by time. **Delivered**, **Acknowledged** and **Superseded** messages follow under their own headings and stay closed until you click one. The header counts unread and handled messages. Each row says who sent it, when and how it reached the agent; opened, it shows the message, why the watch sent it and its report file. A message delivery gave up on reads **never reached it**, and **Try again** sends it once more; only a person can press it. Looking marks nothing as read. If your `bindings.gui` already binds `alt-u`, your binding keeps the key until the next major release, and the icon still opens the panel.

The line at the foot of the panel says whether the pull request is [watched](@/docs/concepts/watch.md), and for a stack names the current layer. Its button is the ⋯ menu's own: **Watch the PR**, **Pause watch** or **Resume watch**. When it cannot act, the reason is written under the line. When the watch has stopped nudging a pull request, the line reads **Stopped after 3 nudges about** what it still needs.

{{<demo name="gui-watch-line" />}}

## Artifacts

On Fleet, a workspace with artifacts has an artifacts icon in its header, above the panes. Hover it to list the workspace's plans and other artifacts, and click one to open it. `Alt-O` or a click on the icon shows what the workspace wrote for you (plans, handoffs, reviews, check results and registered content) in the side of the split that is not the agent's; `Alt-O` again puts back what was there. Artifacts are grouped. **Evidence** (the files a PR receipts manifest names), **Plans** and **Designs** (from a plan page) come first and open; **Reviews**, **Checks**, **Handoffs** and **Notes** start folded behind a count, and a click opens one. A picture shows under its text, and a recording has a play button. Each listed artifact has a tab. **Rendered**/**Source** switches how it is drawn, **This workspace**/**All workspaces** what is listed, and **Open in editor** opens its file. claude.ai artifact links that the agent published or wrote, or that you pasted, are listed under **Claude artifacts**; one shows its address with **Open in browser** and **Copy link**. **Paste an artifact link** in the panel's ⋯ menu adds the link on the clipboard. With nothing listed, **Open a file** opens the editor. A window too narrow to split shows no artifacts. The window takes `Alt-O` itself, so the agent and shell terminals never receive it.

A failed check or lint lists each place its output named, as `file:line` and message, above the last lines it printed. Click one to select that line in the diff; a file the diff does not hold opens in the editor. Only files of the worktree are listed, leaving out dependencies and build output, so output that names none shows the last lines alone. A check typed in a terminal without `--quiet`, `--tail` or `--grep` keeps neither.

**Comment** in the panel's header, or `c`, turns on picking (while an artifact is shown, `c` no longer folds a group in the workspace list; `Enter` still does): click a paragraph, heading, list item, table or code block, type what should change and press `Enter`. Each comment gets a numbered pin and a line under the document, marked **Not sent**. **Send** or `Ctrl-Enter` sends the unsent ones to the workspace's agent with the file and each quoted block, and marks them **With the agent**; a send that fails keeps them and shows under the status bar's error icon. Comments last until the window closes.

A finished command line in the SDK view opens its output where the diff is, and `ctrl+o` does the same for the newest one. A failed command opens on its errors; **Errors** and **Everything** switch between the two. **Copy** takes the lines shown. **Run again** queues a plain `overbridge check` command without telling the agent. `ctrl+o`, `esc` or the close button brings the diff back.

A plan that waits for approval in the SDK view is the document shown when you open its workspace's artifacts, unless another waiting plan is already on screen. **Approve, ask me first** (`y`) lets the agent carry on and asks before each edit; **Approve, edit freely** accepts its edits as they come. With comments not yet sent, send them first (`y` sends them too): they go back to the agent without approving, so it stays in plan mode. The document then says **Plan approved** once you approve.

{{<demo name="gui-plan-approval" />}}

The **Plan** pane is the workspace's plan on its own: the one waiting for approval, otherwise the newest. Open it with the plan button in the workspace header or **Show plan** in the command palette. It also has **Reject**, which tells the agent not to implement the plan. While a plan waits, the header shows **Plan to approve**.

{{<demo name="gui-plan-pane" />}}

## Diff colours

Added text is green and removed text red, with no background behind the line. On a changed line only the characters that differ are coloured and bold, so `123` becoming `124` shows a red `3` and a green `4`. **Highlight: words** in the ⋯ menu colours the whole line and bolds the changed words instead, as in a git word diff.

{{<demo name="gui-diff-colours" />}}

## Opening a file from the diff

**Open** on a file's heading opens that file in your IDE. A right click on a diff line offers **Open in editor** and **Open in IDE**, both at that line. The editor opens inside the window; the IDE is the one named by `IDE_EDITOR` or the workspace menu, with the workspace as its project. VS Code, Cursor, Zed, IntelliJ IDEA, PyCharm, WebStorm, GoLand, CLion and RustRover go to the line, and any other IDE opens the file. It works in the workspace diff, the agent's diff panel and the Reviews screen, where the pull request's review workspace must be open with the file checked out. A deleted file has nothing to open.

{{<demo name="gui-diff-open" />}}

## Diff header

The diff header switches the layout. **Churn** shows how many files and hunks are hidden; press it to show everything, each hidden file and hunk labelled with why, and again to hide them. **Matters**, off until you press it, also leaves out the changes an agent judged routine, counts them, and labels each hunk with the rule that says why it matters and whether syntax or an agent decided; a change not judged yet is never left out. Press it again, or **Churn**, to see them. Its ⋯ menu switches what is compared (branch, uncommitted or last turn) and holds context lines, turn and edit, follow, threads, folds, signatures, highlight and item names; the header names the compared scope when it is not the branch. **Signatures** picks which function, type and impl lines show beyond the diff's own: changed only (the default) names what holds a change, all names every one, none adds none; a changed function under 200 lines is drawn whole either way. Item names, off until you turn it on, lists each file's changed functions and types under its header and names them on hunks. What a narrow column cannot fit is also in that menu. Refresh in that menu, or `r` off a review thread, rereads the diff after a change the window did not see, such as a hand edit. The view, context, thread, follow, signature, highlight and item name choices stay after a restart.

{{<demo name="gui-matters" />}}

{{<demo name="gui-diff-menu" />}}

## Your pull requests

The Reviews screen's sidebar lists the reviews asked of you, and the PRs screen (`F12`) lists your own pull requests, as cards in folding sections. Your card shows its CI mark, and pointing at or pressing it shows the job graph. A card shows the selected pull request's change beside the sidebar, and its menu holds the actions of the pull request and of its workspace. Review workspaces that no listed pull request names follow under **Other reviews**. On your list, `enter` opens its workspace, or the pull request when it has none, `x` silences it or brings it back, `space` unfolds or folds a stack or section and `r` reads the list again. A silenced card is muted, and an action that fails stays on screen until the next one.

{{<demo name="gui-review-sidebar" />}}

Beside the diff of a PR with a review workspace, a **Claude** panel holds that workspace's session. Click it to type. It attaches to a session that already runs; otherwise press **Start agent**. A window too narrow for both shows no panel: press `enter` on the PR to open its workspace. The session loads nothing from the pull request's checkout.

{{<demo name="gui-review-agent" />}}

{{<demo name="gui-pr-list" />}}

In the diff of a review, the **Viewed** button or `V` marks the hunk under the cursor, or the whole file from its heading, and folds it. **Since last view** or `L` shows only what is not marked, plus any marked hunk with an unresolved thread or a flagged risk. A mark stays after a restart or a rebase, and drops only when the hunk's added or removed lines change. A local review works the same way, chunk by chunk, with `V` and `L`.

{{<demo name="gui-viewed" />}}

The buttons under the list act on the selected pull request, with or without a workspace: merge, mark ready, update the branch, rerun failed checks and auto-merge, as far as its state allows. Merging takes two presses, and so does auto-merge on a ready pull request. A pull request higher in a stack can't merge before the ones below it. Watch or pause and wake act only on pull requests overbridge already watches.

{{<demo name="gui-pr-actions" />}}

The columns and badges your root config's decorators add to pull requests show beside each row. When a decorator fails, the status bar's error icon says so.

{{<demo name="gui-pr-decorators" />}}

Pick a held review finding on the Reviews screen and the diff scrolls to its lines and selects them. When the diff does not hold them, it says so.

{{<demo name="gui-diff-focus" />}}

Each held finding sits under its line as a card with its detail and **Keep** or **Drop** and **Comment** buttons. Your draft comments have **Edit** and **Discard**. Findings on lines the diff does not hold are listed above it.

{{<demo name="gui-review-cards" />}}

The bar under the diff shows what will be sent and the overall comment, with **Write it for me**. **Comment**, **Approve**, **Request changes** and **Dismiss** ask before they send.

{{<demo name="gui-review-finish" />}}

Progress, your questions, the agent's checks and the key changes are in a header over the diff. Click its first line to fold it.

{{<demo name="gui-review-header" />}}

## Findings

Pick **Findings** from either side's menu, or **Open the findings panel** in the command palette, to read a review's held findings as a table: severity, file and line, summary and state. Click a heading to sort. Picking a row, by click or with `j` and `k`, scrolls the diff to its lines and highlights them, and puts the diff on the other side if neither shows it. `Space` keeps or drops the finding, `a` all of them, `Enter` hands the keyboard to the diff and `Esc` to the agent. A window too narrow to split says to widen it.

{{<demo name="gui-findings-table" />}}

## Refused checks

A check refused as too broad never runs. The Checks step on the workspace's hover card shows it with the **Refused: too broad to run** icon, until a later run of the same check in that repo passes. It does not move the progress bar.

{{<demo name="gui-refused-checks" />}}

## When CI will finish

The job graph behind a pull request's CI mark, and the graph on a workspace's hover card, say about how long CI has left: **about 4m10s left**. The time comes from how long the same jobs took before, following what each job needs, including the jobs GitHub has not listed yet. It reads **finish time unknown** until every unfinished job has passed once, or while a job is held by a gate, and **due any moment** once the jobs are past their usual time. A job that may be skipped counts as if it runs, unless it has only ever been skipped. Jobs inside a reusable workflow that GitHub has not listed yet are not counted, and a pending commit status reads unknown.

{{<demo name="gui-ci-estimate" />}}

## Running and queued checks

While a workspace has checks running or queued, the header above its agent names up to three of the running ones beside their icons, local checks first and then CI jobs (**CI test**), with **+N** for the rest and **N queued** for those still waiting. **ETA ~14:32** is when all of them should be done, across local checks and the CI of every open pull request. It reads **ETA unknown** while any of them has no usual time or is held by a gate, and **ETA due** once they are past it.

{{<demo name="gui-header-names" />}}

While local checks run or wait, hover the header's list, or press it to pin the panel, to see how long each has waited, when a queued one should start and finish, and the latest runs with how long ago they ended. A `~` marks an estimate taken from similar commands. The times are read when the panel draws.

{{<demo name="gui-header-checks" />}}

## CI panel

The CI popover in the PR header lists only the failed jobs and how many passed. **Open CI panel** there, or **Show CI panel** in the command palette, shows **CI** on one side of the split, with the job graph and jobs grouped by workflow and laid out by what they need. A workflow whose jobs all passed or were skipped starts collapsed; click its name to open or close it. Either side's menu picks **CI** too. Its close button gives the side back. A repo's page on the Repos screen shows the same graph for its default branch.

{{<demo name="gui-ci-panel" />}}

The PR header's details panel opens a reviewer's review and offers **Mark ready** or **Convert to draft** and **Merge** for every PR of the workspace. A [button](@/docs/reference/manual.md#buttons) with `side: left` sits before the lineage chips in the header row, and **Rerun button status** in the ⋯ menu and the command palette runs every status command again.

{{<demo name="gui-header-parity" />}}

## Checks, Perf and Running

- **Checks** has Queue, Check runs, Targets, By command, Bash calls, REPL calls and Tool calls views. `v` changes view and `w` the time window. The Queue and Check runs views graph check runs over the window, including CPU and memory use. A GPU graph joins them when a run has a reading, which needs Linux and an NVIDIA or amdgpu card. The GPU figures of workspaces, processes and apps are read from NVIDIA cards, amdgpu and Apple GPUs on macOS, for the processes you may read without root; elsewhere they are left out. **By command** lists each command's mean, median, p90 and p95 run time, failure rate and the machine load it ran under, with the picked command's times over the window and their spread. `b` groups it by the exact command, by the command with its flags dropped, or by target. In the queue, sorted by queue order, `K`, `J`, `T` and `B` move a waiting check and `d` then `y` kills one.
- **Perf** starts on a dashboard; `enter` opens a card's table, sorted by what matters. `v` steps through the views, `w` changes the window, `/` filters and `x` shows problems only.
- **Perf → obd process**, **obd requests** and **CLI commands** show overbridge itself. The first graphs the daemon's CPU and memory over the window, with its threads, open files and uptime. The other two list each daemon route and each CLI command with its runs, failures, and total, mean, p50, p95 and worst time. Over all time, commands have no p50 or p95. Commands an agent runs through MCP are counted with those run in a shell. Hook calls and the long-running panes are not among the commands.
- **Perf → Button use** lists every button and control with its clicks in the window, the screen it was clicked on and when it was last used (over all time). The least used come first, so controls never clicked head the list with 0. `/` filters by name or screen.
- Every graph in the window has a labelled y axis and, over time or buckets, x labels, except the small ones in the agent usage popover. A bucket with no data leaves a gap in a line. Hovering a graph marks the nearest bucket and reads each series' value there.
- **Perf → Cycle time** graphs, above its table, the mean time per workspace to its PR, from the PR to the merge and in total, bucketed by when the PR opened or merged. **Perf → Lifecycle stages** stacks the mean time each ended workspace spent in each stage: the four stages with the most time by name and the rest as Other. Both narrow to one repo from the header, and the stages view to one stage. A workspace with PRs in several repos counts in each, and time in a stage runs until the next one starts, or until the workspace ends.
- **Perf → Spawns** graphs processes started per minute, with the now, average and peak rate, above a table of them by program, subcommand, caller and bucket. It says when only some of overbridge's own spawns were counted, because the system gives no process events, and how many times the kernel dropped events.
- **Perf → Trends** graphs check runtime and queue wait per finished workspace over the window; `b` splits it by repo, and hovering a point shows its date, median and count. A workspace counts once, when it ended. A third graph shows mean turns per merged PR, or per finished workspace with `p`. A PR counts when it merged, with the turns the PRs view shows for that window. A workspace counts all its turns, with a PR or not. Those without a recorded turn are left out, and the workspace graph is not split by repo. Below the graphs, one graph per lifecycle stage shows how long workspaces took to first reach it; a button per stage hides or shows its graph, and a workspace that skipped a stage is left out of it. The time runs from the workspace's oldest record still kept, so a history trimmed for size reads shorter. These graphs cover all repos and are hidden while split by repo. Stacked bars show feedback loops (entries into a check, review, CI, AI or human fix stage) per merged PR and per finished workspace, coloured by stage; by repo, only per merged PR. Re-entering a stage within 30 seconds of leaving it is the same loop. Each PR row shows its total. Three more graphs show check runs, failed runs and reruns per merged PR, bucketed by merge date, with the mean drawn over a muted median.
- **Running** lists apps. `enter` opens an app's address, `s` starts or stops it, `r` restarts it, `l` opens its log, `g` goes to its workspace or repo and `x` stops leftover apps. `1` to `6` toggle the filters: Problems, From workspaces, From main, Started by you, Started by Claude, Stopped.

## Idle draft workspaces

With `icebox.idle-days` set, a workspace card says how long its pull requests have been idle once they are all drafts and nothing has happened for longer than that: no commit, pull request update or agent activity. Nothing is iceboxed for you; use the card's menu or `overbridge icebox <name>`.

## Pick up next

The Work screen suggests the tickets with nothing in the way. **Loop** on a suggestion, or **Loop through all**, queues them as a [loop](@/docs/guides/armada.md) that runs one to three at once. The panel shows what is running, left, waiting on you, blocked or stalled, and **Stop after these** starts no more.

## Starting work

An agent pane with no session has a **Start agent** button: the server starts the agent, resuming the workspace's conversation, and the pane attaches. **New workspace…** in the command palette asks for a name and, optionally, a repository, then creates the workspace. The Work screen starts a ticket. **Start work item** in the palette takes an item id, an optional repository and an optional first prompt. With no repository it uses the one the focused workspace holds, and otherwise asks. With no prompt the agent runs the item loop.

The ⋯ menu and the command palette also hold the selected workspace until another workspace or a PR (`owner/name#number` or its URL) lets it go, and add a repository to it. **New admin workspace…** in the palette takes an optional name and repositories. The drop control on a local-review row of the Reviews screen clears the mark.

`overbridge go <n>|<name>` and `overbridge next` move the open window.

## Needs you

The bell in the title bar counts what waits on you: agents, pull requests to merge and reviews asked of you. Click it for the list, or press `Alt-Space` to open each in turn. It lights while the list has items and flashes when one arrives.

## Milestones

A new milestone widens the signpost button across the title bar's free space: it says what happened, then which item, such as `PR opened` then `app#123`, and narrows again. Several play in turn, the five newest at most. Press it then to open that item. Reduced motion changes the width at once.

The signpost button beside the bell opens a timestamped log across workspaces: a pull request of yours opened, merged or approved by a reviewer, and a review asked of you. Click an entry to open its workspace, or the pull request once the workspace is removed. The server records an entry when a refresh of the pull request lists shows the change, so one that comes and goes between two refreshes is missed. It keeps the newest 500, with the pull request's title and no prompt or command text.

## Held workspaces

A banner above a held workspace's pane says why it is held, what it waits on and what thaws it. Click a wait to open it. The Thaw button reopens it.

## More menu

The `…` button in the pane header, or `Ctrl-Space .`, opens: editor, external terminal, work item, your [buttons](@/docs/reference/manual.md#buttons), model and effort, agent restart, draft or ready for review, pull request actions, rerun button status, icebox or thaw, and Clean up (press twice within five seconds). `Ctrl-Space` is the leader; `[keys] leader` in `repos.toml` changes it.

To change the window, see [GUI development](@/docs/guides/gui-development.md).

If the window opens blank, see [Troubleshooting](@/docs/project/faq.md).
