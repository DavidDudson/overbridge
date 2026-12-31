---
paths:
  - "crates/ob-gui-views/**"
  - "crates/ob-chat/**"
  - "crates/ob-gui-chat/**"
  - "crates/ob-gui-api/**"
  - "crates/ob-prlist/src/stage.rs"
  - "crates/ob-work/src/pr_stage.rs"
---

- Keep these crates toolkit-free: nothing reads a transcript, socket or clock. The shell injects the transport (`Fetch`) and calls in; panes draw `ViewLine`s with `ob_gui_api::Token`.
- A pane carries out nothing itself. It queues an intent (`take_intent`, `take_target`, `take_reply`, `take_diff`, `take_copy`) for the shell to run.
- `GET /view/held/<ws>` is a review workspace's held findings; re-read it on `held:<ws>`, `review` and `prlist:reviews`. Leave `newCommits` absent unless the reviews list or the environment says so.
- While `/v1/hello` names a build the window would replace, the window says the server is older (`lines_view::older_notice`), on the error icon and in place of "Unavailable".
- A view reads `GET /view/<path>` and re-reads it only on an `event: changed` frame, never on a timer. Refuse a workspace name containing `/` in a `ViewKey` or refresh path.
- Keep `LEVELS` in `matches.rs` in step with what `ob-refresh`'s work list reads take from Jira and GitHub. They are the built-in rules an empty `LEVEL_FIELDS` field (`level_fields.rs`) keeps; a listed name adds to them.
- `confirm` of a request decision refuses under an agent and when nothing was picked. It also refuses when the request is gone, decided, expired or has another digest than the one shown.
- Change a PR stage rule, or which actions a stage allows, only in `crates/ob-prlist/src/stage.rs`; a row type fills `StageFacts`. `ob-gui-views` passes no human threads for a reviews row. `prs triage` keeps its own copy in `crates/ob-work/src/pr_stage.rs`: change both.
- Add a tunable to `GuiViewsSection` or the `gui-chat` section (root `config.yml` only), the schema, the example file and the README.
- `ob-gui-views` depends on `ob-action` (the action names an `ActionCall` carries), `ob-channel` (the gated comment default the welcome words), `ob-proto`, `ob-gui-api`, `ob-prlist` (the PR stage rule), `ob-section`, `ob-shellview` (the check classifier), `ob-time` (age text), `ob-units`, `ob-worklist` (the filter terms and priority the TUI uses), `ob-table` (the sort and call filter the TUI uses) and the workspace `serde`, `serde_json`, `schemars`, `thiserror` only.
