---
paths:
  - "crates/ob-gui/src/perf_*.rs"
  - "crates/ob-gui-views/src/perf_*.rs"
  - "crates/ob-gui-views/src/checks_pane.rs"
  - "crates/ob-perf/src/gui.rs"
  - "crates/obd/src/perf_view.rs"
  - "crates/ob-proto/src/gui/perf.rs"
  - "crates/ob-proto/src/gui/check*.rs"
  - "crates/ob-proto/src/gui/figure.rs"
  - "crates/ob-gui/src/table_view.rs"
  - "crates/ob-checks/src/gui.rs"
  - "crates/obd/src/checks_view.rs"
---

- Build the `@checks` models (`ob_proto::gui::checks`) in `ob_checks::gui`; obd serves them on `GET /view/checks/<view>[/<window>]`. The pane sorts and filters; it moves and kills only through the `check-move` and `check-kill` actions. Re-read it on `checks:queue` or `checks:history`, only while the tab shows that source, with one read in flight and one trailing re-read per view.
- `PerfPane::table` keeps the built table: a method that changes what a table shows must call `stale`. `table_view.rs` builds only the rows in view, so its rows keep one height.
- Add a Perf view's content in `perf_pane.rs` and its list entry in `GROUPS`. A view listing `Perf` rows is an arm of `History` in `perf_history.rs`.
- Move and kill queued checks only with the `check-move` and `check-kill` actions (`ob check-queue`, refused under an agent). `ob-checks` owns the queue order; offer a move only while the table is in queue order, and a kill only after a confirmation.
- Build the Perf models (`ob_proto::gui::perf`) in `ob_perf::gui`, not `ob-view`, so their order and figures are the pane's own. `obd`'s `perf_view.rs` serves them.
