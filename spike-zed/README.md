# spike-zed (#1059, throwaway)

Zed's `editor` + `buffer_diff` and `terminal_view` in a GPUI window, outside Zed's workspace.

Setup: `git clone --depth 1 https://github.com/zed-industries/zed`, point the `path` deps in `probe/Cargo.toml` at it,
copy Zed's `Cargo.lock` next to this `Cargo.toml` (otherwise `cloud_api_client` fails). Zed's `[patch.crates-io]` block is copied in `Cargo.toml`.

Bins: `zed-probe` (env `ZED_FILE`, `ZED_BASE_REV`, `ZED_AUTOSCROLL`, `OB_GUI_EXIT`), `term` (env `ZED_TERM_CMD`).
