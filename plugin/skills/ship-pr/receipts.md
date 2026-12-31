# Receipts

`ext: screenshots` (how to run the UI, the benchmarks and the CLI, and capture them).

A PR proves what it claims. Decide what it owes from the goal and the diff, record it in a manifest, capture the files, and let `overbridge pr receipts --check` decide whether it is enough. A gap it reports is unmet: it blocks the push until the evidence exists or the entry is waived (see Check).

## What a change owes

| Change | `kind` | Evidence |
| --- | --- | --- |
| New UI component or feature | `screenshot` | each state the change adds |
| Interactive flow | `recording` | GIF or video of the flow in the running app |
| Visual change to existing UI | `screenshot`, `changed` | before and after; both themes when colours changed |
| Performance | `perf` | at least three runs per side |
| Bug fix | `screenshot`, `recording` or `transcript`, `changed` | the failure, then the intended behaviour, as the user sees it |
| CLI, TUI, API, migration or query | `transcript` (`changed` when behaviour changed) | real output, request and response, dry run or query plan |
| Bundle or binary size | `transcript`, `changed` | measured sizes before and after |
| Structural change | `diagram` | Mermaid, before and after when `changed` |

One entry per thing to prove, usually one per acceptance criterion with something to see. Tests, types, config, docs and CI changes owe nothing: write no manifest and say why in the summary.

## The manifest

`receipts.json` in the scratch folder. Paths are relative to it, and every file sits in the workspace or its scratch folder. Reuse the one `loop-item` wrote.

```json
{"receipts": [
  {"id": "A", "title": "Filter panel", "kind": "screenshot", "changed": true, "before": "a-before.png", "after": "a-after.png"},
  {"id": "B", "title": "Drag to reorder", "kind": "recording", "after": "drag.gif"},
  {"id": "C", "title": "List load", "kind": "perf", "setup": "10k rows, release build", "metrics": [
    {"name": "load", "unit": "ms", "better": "lower", "target": 500, "before": [910, 930, 902], "after": [410, 399, 420]}]},
  {"id": "D", "title": "Export command", "kind": "transcript", "after": "export.txt"}
]}
```

The command computes medians, changes, charts and the report: write raw runs, never a table of your own. Before adding a chart anywhere, pick its form from `charts.md`; the default is no chart. Put each benchmark run's number in the manifest as the tool printed it.

## Capture

- Find how the repo runs: the `apps` block in `overbridge.yml`, else its `CLAUDE.md`, README or `package.json` scripts. Never invent a port; if someone else's server holds the configured one, that is a gap.
- Prefer a component catalogue story for a component; use the app for routes, layouts and flows. Record flows in the real app.
- Capture with the browser tooling you have (the `claude-in-chrome` skill and its GIF recorder, or `playwright-cli`), cropped to the change.
- A still (not a recording) shows the changed element and just enough around it to place it, never the whole window unless the layout itself changed. Screenshot the element or a clip rectangle (with `claude-in-chrome`, one `zoom` region for both sides), converting to PNG if the tool saves another format. Take `before` and `after` as PNGs of one crop rectangle at one size and zoom, or the diff page cannot highlight what changed.
- Take `before` from a throwaway `overbridge scratch-tree <repo> origin/<base>` (the stack base on a stacked PR), never by stashing or switching branches. Both sides of a benchmark use the same data, steps and kind of build.
- Start servers in the background. Never drive an SSO or MFA flow or read credentials from `.env` files; ask the user to sign in once.
- Read every transcript and image for tokens and personal data before publishing, and redact them.

## Check

```text
mcp__overbridge__pr_receipts {"repo": "<repo>", "manifest": "<scratch>/receipts.json", "check": true}
```

Every entry needs its own evidence. Two entries with the same files, and a `before` identical to its `after`, are gaps: files are compared by content, so a renamed copy counts. Capture the state each entry names.

Fix each gap by capturing what is missing or fixing the change.

When a `screenshot` or `recording` needs pointer or keyboard input that no capture tool in this session can send, waive it without asking. First move any state that can be captured into its own entry. Then set `"waived": "not captured: <the input the tool cannot send>"` on the entry. It is not unmet and does not block the push: list it in the pre-push report as waived, and name it in the PR body as `TEMPLATE.md` says (Receipts). When every entry is waived, omit the receipts marker and skip Publish.

A `transcript` or benchmark that only needs a second build (the `before`, from a scratch tree) is not a reason to ask: build it and capture it.

For any other gap, list it in the pre-push report and ask with `AskUserQuestion`. Only the user waives it: then set `"waived": "<their reason>"`. Never weaken `kind`, `changed` or a `target` to pass.

## Publish

On a public repo, capture from fixtures or isolated data only. A binary file is refused there until a person has looked at it: ask with `AskUserQuestion` for them to add the finding id to `private.allow`, then run again. Never attach the file another way.

Once the PR exists, run the same command without `--check` (the `pr_receipts` tool), with `--pr <n>` for a stack layer. It publishes the `receipts` artifact, adds `receipts-interactive` (side by side, swipe, fade and highlighted changes) for still-image pairs up to 1.5 MiB in total (the rest show both pictures in the body), links it from the body beside the new still, and puts screenshots, recordings and benchmarks at the `<!-- receipts -->` marker in the body.

When it refuses (no `pr-artifacts: true`, no `gh-pr-artifact` extension or no Pull Request Artifacts preview), remove the marker, paste the benchmark tables `--check` printed, and name the files in the summary so the user can drag them in. Keep them until then.

Stop the servers, close only the tabs you opened, and never `git add` a captured file.
