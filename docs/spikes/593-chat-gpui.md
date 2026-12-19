# #593: chat transcript and composer in GPUI

Spike for [#593 spike(gui): chat transcript and composer rendering in GPUI](https://github.com/DavidDudson/overbridge/issues/593), under the GUI epic [#590](https://github.com/DavidDudson/overbridge/issues/590). Companion to [#592](592-agent-sdk-sidecar.md), which fixes the event stream this renders.
Measured 2026-12-19 on Linux (Wayland, 60 Hz, 1280x760 window), release profile, `gpui 0.3.0`, other workspaces' checks running on the same box.
Harness: [593-chat-gpui/](593-chat-gpui/) (own workspace, not a member of ours). `cargo build --release --manifest-path docs/spikes/593-chat-gpui/Cargo.toml`, then run `target/release/chat`; `OB_ENTRIES` (default 10000) and `OB_IDLE_SECS` (default 10) are the only knobs.

**Decision: build the chat pane on GPUI with our own renderers; the frame budget is not the risk.** A 10,000-entry transcript with streaming markdown, highlighted code, tool cards and a multi-line composer held vsync in every phase (no frame over 25 ms, worst 24.5 ms), cost 0.5 to 3.9 ms of CPU per frame, and idled at 0.0 to 0.1 % CPU. The cost is elsewhere: GPUI gives no selectable text, no multi-line input and no markdown, and the process sits at the epic's memory budget before the transcript is counted. Build on `ListState` (variable-height, bottom-aligned, tail-following), not `uniform_list`. Add no widget crate ([#1082](1082-gpui-component.md) stands).

## What the harness is

- 10,000 deterministic entries in a three-step cycle: a user turn, an assistant answer (a heading, one to three paragraphs with inline code and bold, up to three bullets and, one answer in three, a 6 to 19 line Rust block) and a tool card (header, six output lines and a "N more lines" footer). 16,132 markdown blocks in all.
- Transcript: `gpui::list` over a `ListState::new(count, ListAlignment::Bottom, px(600.))`. Markdown is parsed once per entry into blocks; text is `StyledText::with_highlights`. The parser (`transcript.rs`, about 100 lines) and the tokenizer (keywords, comments, numbers) are ours.
- Composer (`composer.rs`): an `EntityInputHandler` over a string, one `ShapedLine` per logical line, selection, cursor, up/down/home/end, cut/copy/paste, mouse selection, marked text for an IME. Adapted from GPUI's single-line `input` example.
- A scripted run, one phase after another, each frame driven by `window.on_next_frame` plus `window.refresh()`: **scroll** (240 frames of 60 px, up through the history then back), **jump** (59 random items), **resize** (1280 and 960 px wide every two frames), **stream** (three words and a bullet now and then appended to the last answer every frame, re-parsed and re-measured, tail following on), **type** (299 keystrokes, a newline every 40, plus a scripted composition), **paste** (250 lines, 20 KB, in one frame), **idle** (10 s, or 60 s with `OB_IDLE_SECS=60`, with nothing scheduled).

## Numbers

Three runs at 10,000 entries (a, b, c), one with a single entry (the GPUI floor for this harness) and one at 50,000. Frame intervals sit on the 16.7 ms vsync, so the middle column is the cost that matters: CPU per frame, user plus system, of this process.

| Phase | Interval p50 | Interval p99 | Worst frame | Missed vsync (over 25 ms) | CPU per frame, 10k (3 runs) | CPU per frame, 1 entry | CPU per frame, 50k |
| --- | --- | --- | --- | --- | --- | --- | --- |
| scroll | 16.66 ms | 18.1 to 19.1 ms | 21.3 ms | 0 | 0.88 to 1.00 ms | 0.50 ms | 0.88 ms |
| jump | 16.66 to 16.70 ms | 20.5 to 21.5 ms | 21.5 ms | 0 | 2.03 to 2.54 ms | 0.34 ms | 2.71 ms |
| resize | 16.5 to 17.6 ms | 20.4 to 24.5 ms | 24.5 ms | 0 | 3.73 to 3.90 ms | 3.39 ms | 3.90 ms |
| stream | 16.63 to 16.89 ms | 20.8 to 23.1 ms | 23.4 ms | 0 | 0.88 to 0.92 ms | 0.79 ms | 0.84 ms |
| type | 16.4 to 17.7 ms | 22.8 to 23.2 ms | 23.8 ms | 0 | 0.70 to 1.00 ms | 0.77 ms | 0.77 ms |
| paste (250 lines) | 16.1 to 17.5 ms | 19.9 to 23.0 ms | 23.0 ms | 0 | 1.05 to 2.11 ms | 1.05 ms | 1.58 ms |

| Other | 10,000 entries | 1 entry | 50,000 |
| --- | --- | --- | --- |
| Model build and markdown parse | 18 to 27 ms | 0 ms | 90 ms |
| First frame, from `main()` | 194 to 263 ms | 232 ms | 307 ms |
| Idle, 10 s: CPU / renders after the phase switch | 0.00 to 0.10 % / 0 | 0.20 % / 0 | 0.10 % / 0 |
| Idle, 60 s (the budget window), one run | 0.08 % / 0 | not run | not run |
| PSS at the end | 161.5 to 161.8 MB | 143.0 MB | 231.8 MB |
| RSS at the end | 180.5 to 180.7 MB | 161.9 MB | 250.9 MB |

(The idle line counts one render, the one that switched phases; nothing rendered after it.)

What it says:

- **Frames.** Nothing missed a vsync in any of the 30 phase runs. The p99 of 18 to 24 ms is one frame of jitter on a compositor that was also running other work, not a slow frame. The first run after the build, discarded, had a 1,070 ms first frame (cold disk and shader caches) and one 91 ms scroll frame; rerun it after any rebuild.
- **The list is not the cost.** Scroll costs 0.4 ms more than the one-entry run, stream 0.1 ms more, and 50,000 entries cost the same per frame as 10,000. Jump costs about 2 ms because it measures the items it lands on. Resize is 3.4 to 3.9 ms with one entry too, so it is the window system's relayout, not ours.
- **Streaming is cheap.** Re-parsing the whole answer and splicing it into the list on every delta added 0.1 ms per frame. No incremental parser is needed at this size; revisit if an answer passes about 50 KB.
- **Idle is zero.** With no animation timer scheduled, the window rendered nothing for 10 s. The harness draws a solid cursor on purpose: a blink needs a timer, and a timer is the idle budget.
- **Memory.** The transcript costs about 1.9 KB per entry (18.6 MB at 10,000, 89 MB at 50,000). The floor is the problem: 143 MB with one entry (window, fonts, GPU stack), against the epic's 150 MB for the whole GUI. Keep the resident model small (the newest 1,000 to 2,000 entries, about 2 to 4 MB, older ones paged from the session file) and treat the floor as an epic-level issue, not a chat one.
- **First frame** is the window, not the transcript: 232 ms with one entry, 194 to 263 ms with 10,000, over the 150 ms budget for an empty window.
- **IME.** The scripted composition (`n`, `ni`, then `你` marked, then committed through `replace_text_in_range`) ends with no marked range and `你` in the buffer, in all five runs. That checks our handler, not an input method.

## GPUI gaps

Found while building the harness; each is something we write or live without.

1. **No selectable text.** `StyledText` has no selection and gpui 0.3.0 has no selectable text element. Selecting and copying from the transcript needs our own hit test over shaped lines and a selection model across items. Not built, not measured.
2. **No multi-line text input.** Only the single-line `input` example exists, and it depends on `unicode-segmentation` for grapheme movement. The composer shapes one `ShapedLine` per logical line (`shape_line` rejects a newline), so there is no soft wrap, no word movement and no undo. The box shows eight lines and scrolls to keep the cursor line in view; every line is still shaped each frame, so the paste numbers include shaping all 250. `shape_text` and `WrappedLine` can wrap; wiring them is the next step.
3. **No markdown or highlighting element.** We wrote a block parser and a toy tokenizer. Tables, links, images, nested lists and real grammars (tree-sitter) are not covered and not measured.
4. **No scrollbar for `list`.** The `list_example` draws its own, and its own readout flags a thumb that can pass the track end. Ours is not drawn here.
5. **Real input methods and clipboard.** No IME daemon was available and the harness fed keystrokes and the paste through the handler, so `bounds_for_range` (the candidate window anchor), the clipboard `Paste` action and key bindings are untested in a live session.
6. **Fonts.** The monospace name is hard-coded (`DejaVu Sans Mono`); there is no generic family fallback to lean on.

## Not measured

GPU time per frame; tool cards that expand and collapse; images; a streaming answer past 50 KB; the composer with soft wrap; a real IME and clipboard; macOS and X11; the pane inside the real shell (`ob-gui`) with its own frame loop.

## What follows

- The chat pane crate builds on `ListState` with `ListAlignment::Bottom` and `FollowMode::Tail`, takes `ChatEvent`s from the [#592](592-agent-sdk-sidecar.md) schema, and keeps its tunables (resident entries, overdraw, visible composer lines) in the crate's own config section.
- First work items, in order: selection and copy over rendered text, soft wrap in the composer, a real scroll bar, resident-window paging for the model.
- Re-run this harness against the real pane for the budget numbers in its PR; the harness stays as the comparison.
