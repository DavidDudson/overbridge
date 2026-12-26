---
paths:
  - "crates/ob-gui-chat/**"
  - "crates/ob-gui/src/orchestrator*.rs"
  - "crates/ob-gui/src/composer_host.rs"
  - "crates/ob-gui/src/agent_heading.rs"
  - "crates/ob-gui/src/agent_picker*.rs"
  - "crates/ob-gui/src/agent_attach.rs"
  - "crates/ob-gui/src/thread/**"
---

- Head the Orchestrator pane with the model, effort and context from `/view/agent/@root` (`Facts` in `orchestrator.rs`), shown only.
- Show the `@root` terminal only on the Orchestrator screen, through obd's `/agent/ensure/@root`. It takes the keyboard while its screen is open, and opening a workspace leaves the screen.
- With `gui-chat.enabled`, the Orchestrator screen draws the `@root` thread over that terminal once the session has events. A `> ` prompt under the thread sends to `@root` with the `send` action. Enter on a blank prompt or the screen's button returns to the terminal, and a thread arriving while the screen is open never takes the keyboard from it.
- Add a fact to the agent pane heading in `agent_heading.rs`, from the focused card or the `procs` view. A `procs` read redraws only when the words shown change.
- Decide the model and effort picker's words and its `model` calls in `agent_picker.rs`; a new model or effort level is a row of its tables.
- Answer a pending orchestrator question from the thread only by typing its number into the `agent-@root` terminal, never through `send`, and only for a single-select question asked alone with no option previews, where a digit alone answers. A digit answers only while the `@root` prompt is blank; otherwise it types into the prompt.
- Compose a thread from `ob-gui`'s `thread` modules. The caller owns their state and carries out their actions; `ApprovalPrompt` never takes focus and never cuts what is approved.
- `gui-chat.enabled` stays off by default.
