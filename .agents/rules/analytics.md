---
paths:
  - "crates/ob-analytics/**"
  - "crates/obd/src/analytics_run.rs"
---

- Only obd opens `<meta>/analytics.db`. Hooks and the CLI append to JSONL; readers ask obd (`GET /analytics`).
- Append a schema change to `MIGRATIONS`; never edit an entry that shipped.
- Commit a log's rows and its cursor in one transaction.
- Add a log as a `Source` variant with its row insert, and pass its path from obd.
- Never store prompt text, Bash text or secrets.
