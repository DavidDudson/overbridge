# ob-gui-spike (throwaway)

Spike for #590, never merged. A GPUI window with a virtualized list fed by `ob_view::worklist`, plus `term_bench`
(alacritty_terminal throughput, memory and byte-ring replay). Numbers and conclusions: `docs/spikes/gui-mode.md`
on branch `task/spike-gui-start-now`.

Run (needs the libraries in `bench/gui-shell.nix`):

    nix-shell crates/ob-gui-spike/bench/gui-shell.nix --run "cargo build -p ob-gui-spike --release"
    LD_LIBRARY_PATH=... OB_GUI_EXIT=1 target/release/ob-gui-spike     # prints first_frame_ms
    bench/idle.sh target/release/ob-gui-spike 200                     # 60 s idle CPU, wakeups, PSS

## Panes spike (terminal, diff, browser)

`src/bin/panes/`: one window, three tabs (F1 terminal, F2 diff, F3 browser). Build with
`cargo build -p ob-gui-spike --release --bin panes` in the same nix shell.

- terminal: `alacritty_terminal` grid + PTY loop, drawn as GPUI divs. `OB_TERM_CMD=<script>`, `OB_AUTOTYPE=text`.
- diff: `git diff` parsed to a split view with `similar` word emphasis in a `uniform_list`. `OB_DIFF_RANGE`, `OB_GUI_AUTOSCROLL=1`.
- browser: headless Chromium over CDP `Page.startScreencast`, JPEG decoded to a GPUI image, mouse/wheel/keys sent back. `OB_URL`.
- `bench/panes-shots.sh`, `bench/panes-browser.sh` (set `OUT`), `bench/term-demo.sh`.
