# LSP-first enforcement: research notes

Status: phase 1 of the LSP system work (see [lsp-system.md](lsp-system.md) for the design that follows from it).
Written in our own words. No code or hook text from the sources is copied or paraphrased line by line; only
ideas, numbers and failure reports are recorded. Everything fetched was treated as untrusted data: read, never run.

## Sources and licence

| Source | Read | Licence / status |
| --- | --- | --- |
| [claude-code-lsp-enforcement-kit](https://github.com/nesaminua/claude-code-lsp-enforcement-kit), commit `247cdb637e4a`, release 2.6.4 | README, CHANGELOG, SECURITY, rules file, hook registration, and the hook sources for mechanism only (read through the GitHub API, nothing cloned or executed) | **MIT**, copyright 2026 DenAleksandrov. We copy no code, so no notice is required in our tree; the attribution lives here. |
| Reddit post "8 months with my LSP hooks for Claude Code" (r/ClaudeCode) | **Not readable.** The fetch tool refuses reddit.com (post and `.json` form both failed) and web search did not surface it. | Unknown. **Gap: the post and its comments are not covered.** The kit's changelog is the closest stand-in for "what went wrong over months", since the kit appears to be the post's companion. Ask the user to paste the post and comments if we want that evidence recorded. |
| [Scott Spence, "Revisiting LSP in Claude Code"](https://scottspence.com/posts/revisiting-lsp-in-claude-code) (Oct 2026) | Whole post, via a fetch subagent | Blog, quoted sparingly. The only independent measurement found, and it is **sceptical** of the kit's thesis. |

## What the kit is

A set of Node hooks around Claude Code's grep, glob, read, shell and agent-spawn tools. All of it rests on one
bet: an agent that reaches for text search to navigate code should be steered to a language server, because go to
definition, references, hover and diagnostics answer exactly and cost few tokens. It also ships a short rule file,
a state file per project, and installers.

## Rules and patterns

Each row: the problem, how it is enforced, the evidence offered, how it failed.

### 1. Symbol-shaped search goes to the language server

- **Problem:** the agent greps a name, gets many matches (comments, strings, near names), then reads several wrong files to find the definition.
- **Mechanism:** PreToolUse on Grep, Glob and Bash. A heuristic decides whether the pattern "looks like" a code symbol from its casing (camel, Pascal, snake, dotted). Env-var shouting case, keywords, CSS classes, non-code globs and paths pass. Mixed alternations (a symbol plus a literal) pass, since the server cannot search the literal half. The hint names the exact replacement call for the provider that is actually installed.
- **Evidence:** a worked example (about 9k tokens by search versus under 300 by definition lookup); a table of five tasks with 90-98% savings, all author estimates.
- **Failure modes:** the casing heuristic is language-agnostic, so it misfires on words that merely look like names. Listing-only greps (files-with-matches, count, quiet) were wrongly blocked until the 2.6.3 fix. Hints that named a call missing a required parameter (a file) could not run (2.6.2).

### 2. Nudge versus block, and the move away from blocking

- **Problem:** a hard deny teaches the agent but costs a whole turn.
- **Mechanism:** versions 1 to 2.3 blocked. 2.4 turned almost everything into a one-time hint per session (additional context, the tool still runs). Exceptions that stayed hard: shell grep for a symbol until the first LSP call of the session (capped at two refusals per session), and spawning an exploring subagent with no pre-resolved context.
- **Evidence:** the author's own change log: a blocked call burns a turn at full context, about ten times the read it protected. An advisory about reading ranges was followed 3 of 82 times; refuse-once changed that.
- **Failure modes (the key lesson):** hard blocks cost more than they saved after months of daily use. A refusal must be cheap to satisfy (one call) or be skipped.

### 3. Refuse once, then trust (deny-then-allow)

- **Problem:** whole-file reads of big files, and re-reading an unchanged file already in context.
- **Mechanism:** the first whole read of a file over 300 lines is denied with how to find the part (text search with line numbers, or a symbol lookup, then a 30-80 line ranged read). The identical call repeated right after passes. The same for the shell routes (cat, head, tail, sed ranges past a size). A ledger of reads (file, range, mtime, size) refuses an identical repeat while the file is unchanged. Ranges, pipes, copies, quoted text, small files and device files pass.
- **Evidence:** 246 of 710 reads over 40 sessions were exact repeats. Worst case of the escape hatch is one extra call.
- **Failure modes:** the ledger must be dropped on context compaction (content no longer in context). A hint attached to a refused call can burn its once-per-session key unseen, so hints on a call that will be refused are suppressed.

### 4. Progressive read gates

- **Problem:** agents read code files in bulk without ever navigating.
- **Mechanism:** five gates by read count (warm up the server, two free reads, a warning, then nudges until a couple of navigation calls have happened, then "surgical mode" with no more hints). Non-code, config and test files are never gated.
- **Evidence:** none beyond the author's usage. It was demoted from blocking to nudging in 2.4.
- **Failure modes:** state persisted a day across sessions let a new session inherit "surgical mode" and bypass everything (fixed by a session-start reset). State keyed by the shell's working directory broke on `cd`; it is now keyed by the project root.

### 5. Warm-up and cold start

- **Problem:** the first server call in a session errors or answers partially.
- **Mechanism:** gate 1 asks for a cheap file-level call first (diagnostics or outline of the file about to be read), which also primes the project. The tracker recognises the "no project" error and tells the agent the fix.
- **Evidence (independent post):** the first references call was wrong in 18 of the first 19 fresh sessions and in all 13 timed later ones, returning only the definition or one reference; waiting 30 s did not help; turning off the TypeScript server's syntax-only mode made the first call right in 12 of 12, at about 2 s instead of 0.5 s and about 200 MB less memory.
- **Failure modes:** it is an ordering and configuration problem, not a timing one.

### 6. Provider detection and silence by default

- **Problem:** hints that name tools that do not exist or that the language cannot use.
- **Mechanism:** read the agent's config to find which providers exist (the built-in LSP tool via official language plugins, or an MCP server). A plugin counts only where its project files exist and its server binary is on the PATH. With no provider the hooks say nothing.
- **Failure modes:** shipping hints for a provider that was not there (2.5, 2.6.1); plugin enabled with no server on the machine.

### 7. Deferred tool preload

- **Problem:** when tools are deferred, a hint that names one is uncallable, and the agent quietly falls back to grep.
- **Mechanism:** hints carry the one-line tool-search preload; session start can inject it.
- **Our relevance:** check whether the LSP tool is deferred in our sessions before we write hint text.

### 8. Subagents cannot reach MCP tools

- **Problem (kit's claim):** delegated agents fall back to grep and read.
- **Mechanism:** block or nudge an agent spawn that carries no pre-resolved navigation context; read-only agent kinds are exempt.
- **Our relevance:** verify before copying the idea. If subagents here can use our own MCP tools, this rule is moot. Our agent-gate already sits on the spawn hook.

### 9. Counters, state and escalation

- A tracker on LSP and tool-search results records warm-up, navigation count, read count and last tool. A health script prints the verdict. State files are private (mode 0600, under the config dir, never the shared temp dir), pruned after a day, reset on startup and clear, partly kept on compact, kept on resume.
- Escalation in the kit is count-based within a session; there is no cross-session promotion path and no measured basis for moving a rule from hint to block. That is the thing we want to add.

### 10. Hook hygiene (security notes)

Fail-open on a crashed hook was named the worst bug class; type confusion in input fields caused one. Suggested commands single-quote paths so a hostile file name stays inert. Line counting is bounded in bytes and never opens pipes or devices. The installer never rewrites a settings file it cannot parse. Zero runtime dependencies was chosen on purpose.

## Evidence summary and how far to trust it

| Claim | Source | Quality |
| --- | --- | --- |
| About 73% fewer navigation tokens over a week on two TypeScript projects (about 85k against about 320k) | Kit README | **Weak.** Counterfactual is an estimate (about 1.2k tokens per blocked grep, 1.5k per avoided read); only 39 navigation calls were observed. |
| 80% headline | Repo description | Marketing, not derived. |
| 3 of 82 advisory compliance, 246 of 710 repeated reads | Kit README | Real counts from the author's own logs; no method given. |
| Hard blocks cost about 10x the read they protect | Kit changelog | Experience over months, qualitative. |
| For usages, grep was more accurate, faster and cheaper than LSP (grep 2-3 turns, 9-15 s, 4-8 cents; LSP-only 7-12 turns, 16-29 s, 7-12 cents); LSP-only missed a mock reference in tests; diagnostics are the main win; use a type check anyway | Spence post | Small (one project, one model, three runs per cell) but independent, measured and contradicts the kit. |
| In about 650 sessions, LSP was called 32 times in 15 sessions, 12 of them empty | Spence post | Real usage: agents ignore the tool unless told. |
| A rule file lifts use (call sites 3 of 3 with, 1 of 3 without; refactor 3 of 3 against 0 of 3) | Spence post | Small sample. |
| Shell-side file changes are not seen by the server; diagnostics arrive turns later or about 30 s after an edit | Spence post | Direct failure report. |

Read together: the kit proves agents under-use navigation and that nudges beat advice. It does not prove the
savings it claims. The independent data says the **sure win is diagnostics after edit** and **exact hover and
definition**; for "find all usages" grep stays competitive and must remain available.

## Failure modes to design against

1. **Cold or partial index.** Wrong answers come back fast and look authoritative. Gate on readiness, and report "not ready" rather than an empty or partial list.
2. **Stale view after shell edits** (formatter, git checkout, generated files). Only the edit tool notifies the server in the built-in setup. Our daemon must watch the filesystem or push change notifications.
3. **False denials from a casing heuristic.** Keep denials rare, reversible in one call, and measured by a false-positive rate before any promotion.
4. **Rules that fight the agent.** A turn spent on a refusal costs more than the read. Nudge by default; deny only with a one-call fix and a per-session cap.
5. **Coverage holes.** References across file types (string references such as mocks, mixed-language files) are missed. Never present the server as complete for "can I delete this".
6. **Provider mismatch.** Hint only for tools that exist, in languages with a ready server in this worktree.
7. **State bleed across sessions and directories.** Key by workspace and project root; reset on session start.
8. **Fail-open hooks.** A crash must degrade to "no advice", never to "no enforcement" for rules that are hard, and the reverse for advice. Our guard already fails closed and has a watchdog; keep that shape.
9. **Resource cost.** A TypeScript server with its syntax companion was about 935 MB across four processes in one test. Multiply by a dozen workspaces and the memory budget is the real design constraint.

## Baseline for our own setup

See the measurement section of [lsp-system.md](lsp-system.md). Nothing in the sources substitutes for it.
