# ob-gui-spike (throwaway)

Spike for #590, never merged. A GPUI window with a virtualized list fed by `ob_view::worklist`, plus `term_bench`
(alacritty_terminal throughput, memory and byte-ring replay). Numbers and conclusions: `docs/spikes/gui-mode.md`
on branch `task/spike-gui-start-now`.

Run (needs the libraries in `bench/gui-shell.nix`):

    nix-shell crates/ob-gui-spike/bench/gui-shell.nix --run "cargo build -p ob-gui-spike --release"
    LD_LIBRARY_PATH=... OB_GUI_EXIT=1 target/release/ob-gui-spike     # prints first_frame_ms
    bench/idle.sh target/release/ob-gui-spike 200                     # 60 s idle CPU, wakeups, PSS
