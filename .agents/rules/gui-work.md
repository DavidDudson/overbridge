---
paths:
  - "crates/ob-gui-views/src/work*.rs"
  - "crates/ob-gui-views/src/epic*.rs"
  - "crates/ob-gui-views/src/graph_view.rs"
  - "crates/ob-gui/src/work_*.rs"
  - "crates/ob-work/src/view.rs"
  - "crates/ob-view/src/worklist.rs"
  - "crates/ob-gui/src/work_host.rs"
---

- Add a work list column as one `TicketColumn` in `crates/ob-gui-views/src/work_table.rs`; the sort keys, the heads and the drawing in `work_table.rs` of `ob-gui` follow from it.
- Lay out the work graph in `crates/ob-gui-views/src/work_graph.rs` (nodes, edges, placement) and hold pan and zoom in `graph_view.rs`; `ob-gui` only draws them. A new node fact is an entry in `facts`, a new edge kind an `EdgeKind` variant. Build the epic graph as the same `WorkGraph`, in `epic_graph.rs`.
- Add a way to group the list as a `Grouping` variant in `crates/ob-gui-views/src/work_groups.rs`. List each ticket under one heading; a ticket of several repos goes under a heading naming them all.
- Add a field to the selected ticket's panel as a line in `crates/ob-gui-views/src/work_detail.rs`; `ob-gui` only draws the lines.
- Read a Work list of a chosen scope from `/view/worklist?scope=` and refresh it with the same `scope`; the list without one stays as the repos configure it. Narrow to a repo in the pane, never in obd.
- Keep blocked tickets (`worklist::blocked`) off the Work list by default. "Show blocked" and the Blocked chip bring them back, and the graph always draws them.
- Choose the "Pick up next" suggestions and word their reasons only in `crates/ob-gui-views/src/work_picks.rs`; a new rank reason is a case of `clause`. `ob-gui` only draws them.
- Take the Work screen's config keys from `GET /view/bindings`, never listed on screen. Run one with the `binding-run` action, naming the digest shown; a pane key wins over a config key.
- Serve the work list's decorator columns and badges from obd (`ob_work::worklist_decor`), which starts each due `tickets` decorator as it reads the view without a scope; a scoped view runs none. Build its input and key only there, shared with the Work pane, so neither re-runs the other's.
