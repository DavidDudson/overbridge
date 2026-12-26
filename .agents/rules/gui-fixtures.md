---
paths:
  - "crates/ob-gui-fixture/**"
  - "proto/fixtures/gui/**"
  - "proto/fixtures/gui-input/**"
  - "crates/ob-gui/src/stub.rs"
  - "crates/ob-gui/src/test_obd.rs"
  - ".github/scripts/gui-*.sh"
---

- Draw a gallery code pane from `ob-gui-fixture` through the shell's own `pane_config`, so it cannot drift from the live pane.
- Keep the dev recipes in step with the stub: `gui-dev`, `gui-run`, `gui-scenarios`, `gui-shot`, `gui-shots`, `gui-golden` in `justfile`, `.github/scripts/gui-shot.sh`, and `nix run .#gui-dev` in `flake.nix`. A change that moves pixels re-blesses `test/gui-golden` with `just gui-golden-bless` in the same PR and says why.
- Keep `just gui-dev-live` (`.github/scripts/gui-live.sh`) to a temp root, a clean obd environment and a `gh` shim that refuses writes. It never reads your root, tmux or the network.
- Develop the window against `ob-gui-fixture`, never a real obd: `OB_GUI_STUB=<scenario>` or `--demo` serves canned replies on a private socket. The palette `Scenario: <name>` entries switch it. Add a scenario as a variant of `Scenario` with its table in `crates/ob-gui-fixture/src/data.rs`; build it from `proto/fixtures/gui` so it stays a valid model. `ob-gui-fixture` stays toolkit-free and reads no clock, repo or network.
