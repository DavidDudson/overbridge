# GUI mode: can we start now?

> **Status on main (2026-12-19).** Written against `a623f53e`. Since then the window (`crates/ob-gui`, the `overbridge gui` launcher), the `ptyd` daemon, the reattach decision ([docs/gui/terminal-reattach.md](../gui/terminal-reattach.md)), `just gui-bench` in CI and the tmux-parity gate ([docs/gui/cutover.md](../gui/cutover.md)) have landed, so the "not landed" rows below for the scaffold, `ptyd` and the budget gate are out of date. The spike measurements and the open risks (terminal input fidelity with a real `claude`, idle wakeups, macOS and X11) are unchanged.

Spike for [#590 epic: GUI mode (native, fast, low CPU)](https://github.com/DavidDudson/overbridge/issues/590), and the decision record [#596 docs(gui): spike decision record](https://github.com/DavidDudson/overbridge/issues/596) asks for.
Measured 2026-12-18 on `origin/main` a623f53e. Experiment code: branch
[spike/gui-gpui-590](https://github.com/DavidDudson/overbridge/tree/spike/gui-gpui-590) (commit 68d13e01, crate `crates/ob-gui-spike`, never merged).

**Decision: conditional go.** Start the two gate items now (the terminal spike on obd's session host, and the crate and gate layout). Do not start any feature story
until the terminal spike passes and the idle-wakeup and startup numbers below are explained. GPUI builds, packages under Nix and runs on this machine; the
epic's budget is nearly met by a trivial window, which leaves little room for what comes next.

## What was run

A throwaway crate with `gpui 0.3.0` and `gpui_platform` (Wayland and X11), one window, a virtualized `uniform_list` of 200 rows built by
`ob_view::worklist::worklist` from the checked-in fixture `proto/fixtures/gui-input/gui-worklist.full.json`. The list is not read from a live server: no
reader or route is wired to `ob-view` yet. The window renders (Hyprland, Wayland, NVIDIA RTX 4090 over Vulkan, 3440x1440). Release profile of the repo
(`lto = "thin"`, `codegen-units = 1`, `strip = "symbols"`), 24.6 MB binary.

| Metric | Budget (epic) | Measured | Verdict |
| --- | --- | --- | --- |
| First frame, from `main()` to the next-frame callback, 20 runs | under 150 ms | p50 166 ms, min 150, p95 462 (the first run; the next four were 152 to 183) | miss by 16 ms at p50 on a window with nothing in it |
| Model ready (200 rows) | under 300 ms | 0.4 to 1.7 ms | pass |
| Idle CPU, 60 s after a 5 s settle | under 0.5 % of a core | 8 ticks in 60 s, 0.13 % | pass |
| Idle wakeups | no timer wakeups | about 107 voluntary context switches a second | **fail** |
| GUI memory after 65 s | under 150 MB | PSS 136 MB (Rss 147, peak 159); anonymous 31 MB, file-backed 104 MB, 44 threads | pass with 14 MB of headroom |
| Clean release build of the spike | none | 71 s on 28 threads | informational |

The wakeups come from one background thread in a 10 ms timed futex loop that wakes a peer. It is not the NVIDIA driver (software Vulkan, lavapipe, was worse at
331 a second) and not GPUI's hang monitor, which is opt-in (`App::start_hang_monitor`) and was not started. I could not attribute it further: `ptrace` is
refused (`yama.ptrace_scope = 1`). CPU cost is small, but the epic promises "no timer wakeups", so this is the first thing the real spike must explain
or the budget row must change.

Not measured: keystroke to paint, scroll and resize frame times, vtebench, the 5,000-line diff first paint, macOS, X11, fractional scaling, IME. No terminal widget was built.

## Prerequisites on `origin/main`

| Needed by the GUI | State | Evidence |
| --- | --- | --- |
| Cargo workspace, strict lints, `ob-proto`, Nix build | landed | [#624 chore(rust): cargo workspace, ob-proto skeleton and Nix build](https://github.com/DavidDudson/overbridge/issues/624) and [#675 chore(rust): workspace lint, fmt, deny and machete config plus CI gates](https://github.com/DavidDudson/overbridge/issues/675) closed |
| View-model schemas, fixtures, `GET /view/*`, SSE `hello` and `changed` | landed, served by the Bun server | [#597 feat(server): JSON view-model endpoints and SSE for GUI panes](https://github.com/DavidDudson/overbridge/issues/597) closed; `src/server.ts` answers `/view/`; obd's `/events` hub sends `hello` |
| View-model builders in Rust | landed, not wired | `crates/ob-view`: sidebar, agent, top, worklist, prs, turns, requests, review (stats and perf are not there yet); no reader or route calls it |
| Agent session host (spawn, attach with replay, input, resize, signal, reap) | landed | `crates/ob-pty` and obd `/session/*`, PR [#825 feat(rust): obd hosts and supervises agent sessions](https://github.com/DavidDudson/overbridge/pull/825); opt-in via `OVERBRIDGE_SESSION_HOST` |
| HTTP over `server.sock` with the version handshake | landed | `crates/obd-client` (`call`, `start_server`); no SSE reader |
| Diff analysis | partly | `crates/ob-diff` has the focus rules; `overbridge diff-viewer` is still TypeScript (`src/diff-viewer*.ts`) |
| Spawn spec for a GUI-launched agent | **not landed** | no `spawn/agent` route anywhere; settings builders landed in the lifecycle stack ([#992 feat(ws): add the handoff, hooks, item-id and agent libraries](https://github.com/DavidDudson/overbridge/pull/992), [#994 feat(ws): add the plugin settings and agent settings builders](https://github.com/DavidDudson/overbridge/pull/994)) |
| `obd` serving `/view/*` itself (port M8) | not landed | obd answers `/status`, `/events`, `/session/*` and proxies the rest to Bun |
| Key table for key parity | TypeScript only | `src/keys.ts` |

In flight: about seven stack workspaces and the 2.x cut. Open PRs today are the lifecycle stack (relaunch, block, icebox), the TS `mcp` command removal, item-ship, server-watch passes
and the panes-data layer; `hard-cut-2x-cleanup` is removing `WS_*` variables. None of it changes the GUI contract, which is the `proto/` schema. The Bun server is
still on the path for views until M8, and that is fine for a first slice. Still TypeScript and relevant: `src/diff-viewer*.ts`, `src/keys.ts`, `src/top.ts`,
`claude()` in `src/commands.ts`.

## GPUI viability

- **Toolchain.** Builds on the pinned stable 1.100.0. The epic says "pin a Zed revision"; `gpui 0.3.0` is on crates.io (Apache-2.0), so pin the crate version instead.
  Two 0.3 differences cost time: the platform lives in `gpui_platform` (`gpui_platform::application()`), and `open_window` returns a task that is cancelled if dropped.
- **Nix and Wayland.** `nix-shell` with wayland, libxkbcommon, vulkan-loader, fontconfig, freetype, libxcb, libx11 and pkg-config builds it (list in
  `crates/ob-gui-spike/bench/gui-shell.nix`; not bisected to a minimum). The release binary `dlopen`s wayland, xkbcommon and vulkan, so it **panics without
  `LD_LIBRARY_PATH`** ("The wayland library could not be loaded"): the package needs an rpath or `wrapProgram`. The Vulkan driver came from `/run/opengl-driver`.
  Hyprland maps the window; no flake output was written, so the three-platform build is unverified.
- **Licence.** `cargo deny check licenses sources` passes. `bans` fails.
- **Compile and dependency gate ([#678 chore(rust): compile-time and dependency budget gate](https://github.com/DavidDudson/overbridge/issues/678)).** One GUI crate takes the workspace from 263 to **578** unique crates (cap 270), adds **26**
  proc-macro crates outside the allow-list, and a clean `cargo check --workspace --all-targets` goes from 7.9 s to 26.9 s (limit 45 s). `deny` bans five crates the graph needs
  (`async-trait`, `itertools`, `lazy_static`, `once_cell` and one more) and flags 30 duplicate-version groups. The gate is report-only until 2026-12-29; blocking would fail every
  server PR once the GUI crate is a workspace member.
- **Strict lints.** About 100 lines of spike code produced 13 clippy errors (`indexing_slicing`, `print_stderr`, `exit`, `excessive_nesting`, `arithmetic_side_effects`,
  `redundant_imports`). None comes from GPUI idioms (`div()` chains, `Render`, `uniform_list`, closures with two-letter names); `min_ident_chars` never fired. GPUI macros
  (`actions!`, derives) were not exercised, so `allow_attributes` is untested against them. `cargo xtask arch` needs a layer entry (`layer-unmapped`); fan-out was 2 of the default 3. This answers
  [#674 spike(rust): strict lint trial on the GPUI prototype](https://github.com/DavidDudson/overbridge/issues/674).
  Re-run on main (2026-12-19) over `ob-gui`, `ob-terminal-gpui` and `ob-gui-diff-gpui`, which inherit `[workspace.lints]` unchanged:
  - `just gui-clippy` (`-D warnings`, the full workspace set) passes with **0** `#[expect]` and **0** `#[allow]` in the three crates. `IntoElement`, `actions!` and the `Render` impls fire no lint, so `allow_attributes` holds against GPUI macros.
  - `just gui-deny` passes (the 4 ignored advisories name the zbus and ttf-parser stacks). `allow-git` is moot: `gpui 0.3.0` is on crates.io, so `allow-git = []` and `unknown-git = "deny"` hold.
  - Rust version: `gpui 0.3.0` is edition 2024 and declares no `rust-version`; there is no Zed pin to track. The toolchain stays 1.100.0 in `rust-toolchain.toml`.
  - Clippy wall time: a cold `gui-clippy` including all GPUI dependencies finished in 22 s on a shared, loaded machine. A with/without-lints comparison was not measured: the check queue shares the CPU, so the numbers would be noise, and the GUI crates carry no lint-specific cost beyond the dependency graph (`rust-budget` tracks that).
  - Decision: **go** on `ob-gui` as a thin shell under the full lint set and the core/shell `clippy.toml` split. The core crates carry `clippy.core.toml`; the GUI crates use the root `clippy.toml`.

## The cheaper paths

| Path | Retired | Still open |
| --- | --- | --- |
| Sessions outlive the GUI, no tmux | The host exists in obd. 17 idle `cat` sessions: +1.5 MB host RSS (89 KB each) and 0 CPU ticks in 10 s, with a 256 KiB ring each (`ob-pty` bench) | A streaming real `claude` was not run |
| Terminal parser `alacritty_terminal 0.26` | Adds 8 crates. 160 MB/s on an 81 MB truecolor stream. A `Term` costs **47.8 MB** at 10,000 lines by 200 columns | No GPUI terminal element, so no keystroke latency, kitty keyboard, IME, mouse or OSC 52 results |
| Reattach by byte-ring replay | A relative-move inline redraw replays identically from rings of 256 KiB, 4 KiB and 777 bytes; it breaks at 100 bytes (cut mid-escape) | Modes set once at startup (bracketed paste, kitty keyboard, mouse) fall out of the ring by construction; a real Claude screen was not replayed |
| CDP screencast into a texture | Headless Chromium 1200x900, 10 Hz page: 22 ms to first frame, 10.1 fps, 191 KB/s JPEG q70. 13 processes, 470 MB PSS idle | CPU is 19 % of a core across the tree while streaming (3.1 % idle), against [#681 epic(gui): browser panel that replaces the diff pane when an app launches](https://github.com/DavidDudson/overbridge/issues/681)'s 6 % budget; the image never reached GPUI |
| Chromium `--app` window | Not re-run; [#681 epic(gui): browser panel that replaces the diff pane when an app launches](https://github.com/DavidDudson/overbridge/issues/681) measured it | Placement over the diff column and Claude in Chrome in a managed profile |

Consequences: a hidden terminal cannot keep a `Term` (25 of them is 1.2 GB), so only the visible one is parsed and the rest stay as rings; replay needs a mode snapshot or
a parsed grid in the host, which is the decision [#615 spike(gui): PTY host daemon, reattach and scrollback memory](https://github.com/DavidDudson/overbridge/issues/615) was meant to make; and the screencast path stays a gated spike behind the `--app` window.

## Follow-up: terminal, diff and Chromium panes in GPUI

Question: can GPUI host the three hard panes (terminal, Zed-style diff, Chromium tab)? Built all three as tabs of one window, `src/bin/panes/` on [spike/gui-gpui-590](https://github.com/DavidDudson/overbridge/tree/spike/gui-gpui-590) at 18370d15. Same machine and release profile as above. About 800 lines of spike code, no lint pass.

| Pane | Built on | Result |
| --- | --- | --- |
| Terminal | `alacritty_terminal` 0.26 (grid, parser, PTY loop), rows drawn as GPUI divs | Colours (16, 256, truecolor), inverse, cursor, wide CJK, resize and a PTY child render correctly. Write to next frame 2.5 to 7 ms (6 samples, 120 ms apart). |
| Diff | `git diff` parsed into a split view, `similar` word emphasis, `uniform_list` | 106,742 diff lines became 96,354 rows in 103 to 147 ms. Auto-scroll through all of it at 6 rows a frame: p50 16.7 ms, p99 17.2 to 20.5 ms, worst 25 ms (display is 60 Hz, so vsync bound). |
| Chromium | Headless Chromium, CDP `Page.startScreencast` JPEG frames decoded to a GPUI image, mouse, wheel and keys sent back | Renders real pages. An animated page ran at 60.2 fps. GPUI process 24 % of a core, Chromium browser process 24 % (renderer and GPU helpers not counted), 466 MB total PSS. |

Verdict: feasible, none of the three blocks the GUI. They are not equally finished.

**Zed's own diff library is not usable.** `buffer_diff`, `editor`, `multi_buffer`, `terminal`, `terminal_view`, `git_ui`, `project`, `language`, `text` and `rope` are all GPL-3.0-or-later and none is on crates.io, so they would be a git dependency on the whole Zed workspace (240 members, 1,845 locked packages; `editor` alone declares 70 direct dependencies). Zed's `gpui` is Apache-2.0 and is what we already use. Overbridge's licence would have to become GPL, and the 270-crate gate is gone. Not tried to build, for those two reasons. Keep `ob-diff` as the model and render the Zed-style view ourselves, as the spike does. The remaining work is syntax highlighting (tree-sitter, or terminal-run `delta` for v0 as [#621](https://github.com/DavidDudson/overbridge/issues/621) proposes), collapsed context, inline comments and staging.

**Terminal.** The crates.io GPUI terminals (`gpui-terminal`, `boltz-terminal`) target gpui 0.2, so nothing off the shelf matches 0.3. Writing our own element on `alacritty_terminal` took one file. Still to do: selection and copy, mouse reporting, scrollback and scroll, bracketed paste and kitty keyboard protocol, IME, and a glyph fallback (the box-drawing sample rendered as a stub). The cell renderer should paint quads and glyph runs directly instead of divs. Not tested: real key events (synthetic key injection through `hyprctl` did not reach the window, so input was fed in-process), and claude's TUI under load.

**Chromium.** CDP screencast works and gives a real Chromium page, but costs about half a core at 60 fps on a moving page, and decoding full JPEG frames on the UI side is the larger half. Cuts: only stream while the tab is visible, `everyNthFrame`, damage-only frames, a dedicated decode thread. `wry` (WebKitGTK on Linux) is not Chromium. CEF off-screen rendering is the way to a shared-texture path but needs a large native dependency; try it only if screencast is too slow. The `--app` window beside the GUI stays the low-cost primary, as the earlier section says. Two environment traps found: nix-shell's long `TMPDIR` makes Chromium abort (`Socket path too long`, set `TMPDIR=/tmp` on the child), and Chromium's DevTools HTTP endpoint ignores HTTP/1.0 requests.

Change to the risk list: risk 1 (terminal widget unproven) is retired for rendering and PTY, open for input fidelity. A new risk replaces the diff library: highlighting and the Zed-level diff UI are ours to build.

## Dependency order and the first slice

1. **Gates, in parallel.** The terminal spike on obd's `/session/*` with a real `claude` ([#595 spike(gui): terminal pane for shell and claude TUI escape hatch](https://github.com/DavidDudson/overbridge/issues/595), absorbing the open part of [#615 spike(gui): PTY host daemon, reattach and scrollback memory](https://github.com/DavidDudson/overbridge/issues/615)),
   and the crate and gate layout ([#599 feat(gui): crate scaffold, Nix package and `overbridge gui` launcher](https://github.com/DavidDudson/overbridge/issues/599)).
2. **[#613 chore(gui): CI perf budget gate](https://github.com/DavidDudson/overbridge/issues/613)**, CPU-side A/B only, so budgets bind from the first feature.
3. **Slice 0, read-only sidebar** (about 3 PRs, my estimate: scaffold, a view client over `obd-client` with an SSE reader, the list). A window shows `GET /view/sidebar`, re-reads on
   `changed`, and selects a workspace. It proves the contract, the launcher and the gates with no terminal. It replaces nothing yet.
4. **Slice 1, Claude pane** (large, gated by step 1): the `claude` TUI over `/session/<id>/attach`, visible terminal only. This is the first slice worth switching to.
5. Then the panels (each reads an existing `ob-view` model), the diff v0 terminal, shell pane, palette, docs, cutover.

Layout decision for the gates: keep the GUI out of the server's default workspace (own `Cargo.lock`, own `deny.toml` exceptions and budget, `ob-proto` and `ob-view` as path
dependencies). Otherwise every server PR pays +19 s of check time and the dependency caps lose meaning. This overrides the epic's "`crates/ob-gui` in the Cargo workspace".

## Issues: obsolete, rewrite, keep

| Issue | Call | Why |
| --- | --- | --- |
| [#618 feat(gui): PTY host daemon (production)](https://github.com/DavidDudson/overbridge/issues/618) | obsolete | obd hosts `ob-pty` sessions (PR #825). A separate `overbridge-ptyd` is not needed; the scrollback cap from config is the only leftover |
| [#598 [deferred] feat(server): agent session host](https://github.com/DavidDudson/overbridge/issues/598) | obsolete | the host exists in obd; only the Agent SDK variant was deferred, and that stays under [#592 [deferred] spike(gui): Agent SDK sidecar and structured chat protocol](https://github.com/DavidDudson/overbridge/issues/592) |
| [#615 spike(gui): PTY host daemon, reattach and scrollback memory](https://github.com/DavidDudson/overbridge/issues/615) | merge into [#595 spike(gui): terminal pane for shell and claude TUI escape hatch](https://github.com/DavidDudson/overbridge/issues/595) | protocol, host and bench exist; the open question is mode loss on replay |
| [#617 feat(server): agent spawn spec endpoint for GUI-hosted sessions](https://github.com/DavidDudson/overbridge/issues/617) | rewrite | the endpoint is TypeScript in the epic. With the settings builders landed in Rust, obd can build the spec itself once `claude()` is ported; ask the lifecycle stack owner |
| [#599 feat(gui): crate scaffold, Nix package and `overbridge gui` launcher](https://github.com/DavidDudson/overbridge/issues/599) | rewrite | drop the closed dependencies; add the separate workspace, `LD_LIBRARY_PATH` wrapper, deny exceptions, a layer entry |
| [#591 spike(gui): GPUI window and perf budget harness](https://github.com/DavidDudson/overbridge/issues/591) | narrow | numbers above cover Linux/Wayland; left: macOS, X11, the wakeup cause, `just gui-bench` |
| [#595 spike(gui): terminal pane for shell and claude TUI escape hatch](https://github.com/DavidDudson/overbridge/issues/595) | keep, now first | add the mode-loss test, real `claude`, kitty keyboard, p99 latency |
| [#606 feat(gui): shell terminal pane and claude TUI escape hatch](https://github.com/DavidDudson/overbridge/issues/606), [#620 feat(gui): top panel view (worklist, ticket lineage, buttons)](https://github.com/DavidDudson/overbridge/issues/620) and the other panel stories | rewrite acceptance | parity is against `src/top.ts` and the other TS panes, which the port deletes; point them at the `proto/fixtures/gui/*` fixtures |
| [#621 feat(gui): diff pane v0 as a terminal running the existing diff viewer](https://github.com/DavidDudson/overbridge/issues/621) | check | its baseline is a TypeScript command; confirm the diff viewer survives the port |
| [#600 feat(gui): workspace list and tab model](https://github.com/DavidDudson/overbridge/issues/600) | keep | needs a key table export (`src/keys.ts`) |
| [#674 spike(rust): strict lint trial on the GPUI prototype](https://github.com/DavidDudson/overbridge/issues/674) | done by this spike | see "Strict lints" |
| the epic body ([#590 epic: GUI mode (native, fast, low CPU)](https://github.com/DavidDudson/overbridge/issues/590)) | update | Zed revision to crate version, `ptyd` row to obd, port table, workspace layout, budget rows |
| the chat stories, [#592 [deferred] spike(gui): Agent SDK sidecar and structured chat protocol](https://github.com/DavidDudson/overbridge/issues/592) to [#604 [deferred] feat(gui): tool-call cards with inline diffs](https://github.com/DavidDudson/overbridge/issues/604) | leave deferred | no change |

## Proposed child order

Nothing is created or closed by this record; this is the list to approve.

| Step | Issues | Note |
| --- | --- | --- |
| 1 (gates, parallel) | [#595 spike(gui): terminal pane for shell and claude TUI escape hatch](https://github.com/DavidDudson/overbridge/issues/595) (with [#615 spike(gui): PTY host daemon, reattach and scrollback memory](https://github.com/DavidDudson/overbridge/issues/615) merged in), [#599 feat(gui): crate scaffold, Nix package and `overbridge gui` launcher](https://github.com/DavidDudson/overbridge/issues/599) (rewritten), [#596 docs(gui): spike decision record](https://github.com/DavidDudson/overbridge/issues/596) (this file) | [#591 spike(gui): GPUI window and perf budget harness](https://github.com/DavidDudson/overbridge/issues/591) narrowed to macOS, X11, the wakeup cause and `just gui-bench` |
| 2 | [#613 chore(gui): CI perf budget gate](https://github.com/DavidDudson/overbridge/issues/613) | CPU-side A/B only |
| 3 (slice 0) | [#600 feat(gui): workspace list and tab model](https://github.com/DavidDudson/overbridge/issues/600) | read-only sidebar over `GET /view/sidebar` and SSE |
| 4 (slice 1) | [#617 feat(server): agent spawn spec endpoint for GUI-hosted sessions](https://github.com/DavidDudson/overbridge/issues/617) (rewritten, may be obd-side), [#619 feat(gui): Claude pane (real claude TUI in the embedded terminal)](https://github.com/DavidDudson/overbridge/issues/619) | first slice worth switching to |
| 5 | [#621 feat(gui): diff pane v0 as a terminal running the existing diff viewer](https://github.com/DavidDudson/overbridge/issues/621), [#606 feat(gui): shell terminal pane and claude TUI escape hatch](https://github.com/DavidDudson/overbridge/issues/606), [#620 feat(gui): top panel view (worklist, ticket lineage, buttons)](https://github.com/DavidDudson/overbridge/issues/620) | acceptance rewritten against the fixtures |
| 6 | [#608 feat(gui): turns view](https://github.com/DavidDudson/overbridge/issues/608), [#607 feat(gui): PR triage view](https://github.com/DavidDudson/overbridge/issues/607), [#609 feat(gui): requests view](https://github.com/DavidDudson/overbridge/issues/609), [#610 feat(gui): local review pane](https://github.com/DavidDudson/overbridge/issues/610), [#611 feat(gui): stats and perf views](https://github.com/DavidDudson/overbridge/issues/611), [#605 feat(gui): diff pane](https://github.com/DavidDudson/overbridge/issues/605) (gated by [#594 spike(gui): native diff pane vs CLI diff tool](https://github.com/DavidDudson/overbridge/issues/594)) | any order |
| 7 | [#612 feat(gui): command palette, key parity and top-panel buttons](https://github.com/DavidDudson/overbridge/issues/612), [#614 docs(gui): architecture entry, README section, config schema and skills](https://github.com/DavidDudson/overbridge/issues/614), [#622 chore(gui): cutover checklist and tmux-parity gate](https://github.com/DavidDudson/overbridge/issues/622) | |
| Separate | [#681 epic(gui): browser panel that replaces the diff pane when an app launches](https://github.com/DavidDudson/overbridge/issues/681) | `--app` window first |
| Deferred | [#592 [deferred] spike(gui): Agent SDK sidecar and structured chat protocol](https://github.com/DavidDudson/overbridge/issues/592), [#593 [deferred] spike(gui): chat transcript and composer rendering in GPUI](https://github.com/DavidDudson/overbridge/issues/593), [#601 [deferred] feat(gui): chat transcript pane](https://github.com/DavidDudson/overbridge/issues/601), [#602 [deferred] feat(gui): chat composer](https://github.com/DavidDudson/overbridge/issues/602), [#603 [deferred] feat(gui): permission, AskUserQuestion and plan-approval prompts](https://github.com/DavidDudson/overbridge/issues/603), [#604 [deferred] feat(gui): tool-call cards with inline diffs](https://github.com/DavidDudson/overbridge/issues/604) | unchanged |
| Obsolete (propose closing) | [#618 feat(gui): PTY host daemon (production)](https://github.com/DavidDudson/overbridge/issues/618), [#598 [deferred] feat(server): agent session host](https://github.com/DavidDudson/overbridge/issues/598) | obd already hosts sessions |

## Top risks and what would change the answer

1. **Terminal on GPUI is unproven.** It carries the Claude pane, the shell pane and diff v0. If kitty keyboard with Claude Code fails, key-to-paint p99 is over 8 ms, or replay cannot restore modes
   without a parsed grid in the host, the epic's own fallback (Tauri with xterm.js) comes back on the table.
2. **The budget has no headroom.** A trivial window already sits at 166 ms to first frame, 107 wakeups a second and 136 MB. If the wakeup source is inside GPUI and cannot be turned off, the "no timer
   wakeups" row has to become a number, and the 150 MB row needs a rule for file-backed library pages.
3. **Build and gate cost.** +315 crates, 26 proc-macro crates, five banned crates, 3.4x clean check time, a young `gpui` API (two breaking differences found in an hour) and an unwritten Nix wrapper.
   macOS and aarch64 are unverified, and they are required by the epic.

Would flip to no-go: a terminal p99 over budget with no fix, or a wakeup source that cannot be removed. Would make it a firm go: the terminal spike passing with a real `claude`, and the first-frame time reproduced under 150 ms once the window is warm.