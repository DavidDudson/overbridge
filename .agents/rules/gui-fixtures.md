---
paths:
  - "crates/ob-gui-fixture/**"
  - "proto/fixtures/gui/**"
  - "proto/fixtures/gui-input/**"
  - "crates/ob-gui/src/stub.rs"
  - "crates/ob-gui/src/test_obd.rs"
  - ".github/scripts/gui-*.sh"
  - "crates/ob-gui/src/component_gallery.rs"
---

- Draw a gallery code pane from `ob-gui-fixture` through the shell's own `pane_config`, so it cannot drift from the live pane.
- Keep `just gui-dev-live` (`.github/scripts/gui-live.sh`) to a temp root, a clean obd environment and a `gh` shim that refuses writes. It never reads your root, tmux or the network.
