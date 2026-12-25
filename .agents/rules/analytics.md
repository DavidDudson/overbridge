---
paths:
  - "crates/ob-analytics/**"
  - "crates/obd/src/analytics_run.rs"
---

- Only obd opens `<meta>/analytics.db`. Hooks and the CLI append to JSONL; readers ask obd (`GET /analytics`).
- Append a schema change to `MIGRATIONS`; never edit an entry that shipped.
- Commit a log's rows and its cursor in one transaction.
- Add a log as a `Source` variant with its row insert, and pass its path from obd.
- Keep rollups maintained by insert triggers; add a source's triggers in its migration. Job and call rows are deleted after 30 days, history lines only past 16 MiB per file (the largest log cap; never set it below one), rollups never.
- Store a history line whole in `record`; it is safe only while history holds no prompt or command text.
- Trim a log that is ingested with an atomic rename, never in place.
- Fold the perf views in obd from the database through `ob_history::store::Logs`; fall back to the files when the database cannot catch up.
- Never store prompt text, Bash text or secrets.
