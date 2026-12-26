---
paths:
  - "crates/ob-gui*/**"
  - "crates/ob-terminal*/**"
  - "deny.gui.toml"
---

- Keep toolkit types out of `ob-gui-api`, `ob-gui-diff` and `ob-terminal`. Only `ob-gui` and the `*-gpui` crates name GPUI. A toolkit change must touch only the renderers.
- Keep the `Pane` trait in `ob-gui-api`, so a pane crate never depends on `ob-gui`. A pane keeps state in toolkit-free types, builds `View` only in `view`, and never polls or runs a process.
- A GUI crate (`ob-gui`, `ob-terminal-gpui`, `ob-gui-diff-gpui`) links GPUI and builds apart from the workspace. A new one needs `--exclude` in the `rust-build`, `rs-test`, `rs-clippy`, `rs-doc` and `rs-deny` recipes in `justfile`. It also needs coverage by `gui-clippy`, `gui-test` and `gui-deny`, and an entry in the `[gui]` section of `arch/budget.toml`.
- Put new GUI-only dependencies in the `[gui]` budget, not the core cap (core: 270 crates, 15 proc-macros). `ob-terminal` and `ob-gui-api` take no GPUI dependency.
- Keep logic in no-window modules with the tests (`rows.rs`, `keys.rs`, `palette.rs`, `grid.rs`, `controller.rs`, `TopHost`). Keep the element builders (`pane.rs`, `view.rs`) thin.
- Give the GUI no timer or idle poll, except the one shot that takes down a terminal's "Copied" hint, the tick that counts down the open diff panel, and the blink of a focused terminal cursor, which ends when a tick finds the cursor unpainted and never starts without focus. Redraw only on input, resize, a server event whose read changed what is shown, or an opt-in follow mode that defaults off. A hidden terminal pane must not send frames to the window.
- Keep idle renders of the window at 30 or fewer, a focused cursor's blink aside.
- The `rust / gui` job runs whenever `.github/scripts/changes.sh` reports `rust`. `gui / nix` runs in `nightly.yml`, never on PRs.
- Strip control bytes from any text an agent or server wrote before it becomes a `ViewLine`.
- Keep each crate's example bench under the 16.7 ms frame (`cargo run --release -p <crate> --example bench`).
