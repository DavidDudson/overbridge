---
paths:
  - "crates/ob-gui-fixture/**"
  - "crates/ob-gui-drive/**"
  - "proto/fixtures/gui/**"
  - "proto/fixtures/gui-input/**"
  - "test/gui-flows/**"
  - "test/gui-input/**"
  - "crates/ob-gui/src/{stub,test_obd,probe_host,chords,component_gallery}.rs"
  - ".github/scripts/gui-*.sh"
---

- Draw a gallery code pane from `ob-gui-fixture` through the shell's own `pane_config`, so it cannot drift from the live pane.
- Keep `just gui-dev-live` (`.github/scripts/gui-live.sh`) to a temp root, a clean obd environment and a `gh` shim that refuses writes. It never reads your root or the network.
- A scripted capture step is a `Step` variant in `crates/ob-gui-drive/src/script.rs`. It waits on the window's `frame` log lines (`OB_GUI_FRAMES`, `wait.rs`), never on a fixed sleep; a flow's `wait` step only holds the picture for a viewer and synchronises nothing. Only `gui-shot.sh` starts the driver, inside its own headless compositor. Run `just gui-input` after a change to it, and add a new step to `test/gui-input/smoke.steps`.
- `test/gui-flows` holds the flows the `rust / gui` job plays with `just gui-flows`. Flows run four at a time, so a flow shares no file, port or state with another. A flow checks what it did with `expect`, against the `state` lines a stub window writes from what it draws (`probe_host.rs`), never against pixels or the stub's views; a new thing to assert is a line there. Write state lines only on a stub.
- Make a stub scenario react with a step in `crates/ob-gui-fixture/src/steps.rs`: a row of its table naming the `On::Action` or `On::Advance` and a function from the served table and the call's arguments to the views to replace. Return only views that change, and none when the step does not apply. Use constant times, never a clock. Add the step to the sequence in the test that checks every stepped view against its `ob_proto` type. A flow runner advances with `POST /fixture/advance/<name>`.
- Give a stub terminal its output as beats in `crates/ob-gui-fixture/src/host.rs`, released by Enter or an advance. The host starts no process, and every stub window but `bench` attaches its terminals to it.
- To show a workspace in the SDK view, name it in `Scenario::sdk_view` and serve its `/view/chat/<ws>` (a `ChatView`) and `/view/config/gui-chat` (`chat.rs`). The stub keeps no layout, so no saved state switches the view.
- The `rust / gui` job runs whenever `.github/scripts/changes.sh` reports `rust`. `rust / gui (macos)` runs on pushes to `main` only, never on PRs, when it reports `gui`: it lints and tests the GUI crates and runs `just gui-smoke` against a real obd. `gui / nix` and `gui / nix (aarch64-darwin)` run in `nightly.yml`, never on PRs.
