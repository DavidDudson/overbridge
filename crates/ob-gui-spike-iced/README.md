# ob-gui-spike-iced (throwaway)

Spike for #1063, never merged: the #590 GPUI spike redone in iced 0.14 (wgpu, Wayland) with iced_term.
Build and run exactly like `../ob-gui-spike` (same `bench/gui-shell.nix`, same `bench/*.sh` scripts):

    nix-shell crates/ob-gui-spike/bench/gui-shell.nix --run "cargo build -p ob-gui-spike-iced --release"
    LD_LIBRARY_PATH=... OB_GUI_EXIT=1 target/release/ob-gui-spike-iced    # prints first_frame_ms
    OB_PANE=diff OB_GUI_AUTOSCROLL=1 OB_DIFF_RANGE=HEAD~40 target/release/panes-iced

Binaries: `ob-gui-spike-iced` (worklist, plain `scrollable`), `panes-iced` (F1 iced_term, F2 hand-virtualized split diff).
The browser pane was not ported. Results are in the comment on #1063.
