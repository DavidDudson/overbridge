# #594: native diff pane vs CLI diff tool

Verdict: **ship the native pane** (#605). It is two to three orders of magnitude faster than the CLI tools on first paint, and scroll costs nothing measurable. The fallback (a terminal pane that runs `overbridge diff-viewer`) is not needed.

## Method

A 5,490-line `git diff` (10 files, 400 lines each, a changed line every 4th line and an added line every 9th) in a scratch repo. One machine, other checks running, so read the CLI numbers as upper bounds. Native: `cargo run --release -p ob-gui-diff --example spike -- <file.diff>` (p50 and p99 of 200 runs). CLI: `hyperfine -N`, output to `/dev/null`.

## Numbers

| What | Time |
|---|---|
| `ob-gui-diff`: parse the diff text | 0.74 ms p50, 6.8 ms p99 |
| `ob-gui-diff`: first paint, split (4,460 rows: state plus first window) | 0.21 ms p50, 0.40 ms p99 |
| `ob-gui-diff`: first paint, inline (5,460 rows) | 0.17 ms p50, 0.38 ms p99 |
| `ob-gui-diff`: scroll 3 rows and take the window | under 0.001 ms |
| `git diff \| delta --paging=never` | 1.02 s mean, 0.56 s best (10 runs) |
| `git` with `difft` as external diff | 0.62 s mean, 0.45 s best (10 runs) |
| `overbridge diff-viewer` data path, focused: load, then `buildDoc` | 428 ms, then 9 ms |
| `overbridge diff-viewer` data path, full (difft per file): load, then `buildDoc` | 408 ms, then 489 ms |
| plain `git diff` (floor) | 5 ms |

The native first paint adds about 1 ms to the `git diff` it reads. The viewer's own scroll is a redraw of a prebuilt line list; its cost is the tty write, which this spike did not time. The 96,400-row bench in `docs/architecture.md` shows the native pane holds the frame at 20 times the size.

## difft facts

`DFT_UNSTABLE=yes difft --display json old new` gives `aligned_lines`, `chunks`, `language`, `path` and `status` per file. That is enough for the focused-noise rules (what is a moved, comment-only or whitespace change), which `src/difft-facts.ts` already reads. Costs about one `difft` run per file; the native pane should call it off the first-paint path.

## Not measured

- Paint time of the GPUI window (needs a display and GPU; the element build is 1.08 ms, see `ob-gui-diff-gpui` in the architecture notes).
- tty write and scroll of `overbridge diff-viewer` in a real terminal.
- Anything on macOS.
