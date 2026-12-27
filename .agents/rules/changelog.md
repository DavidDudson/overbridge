---
paths:
  - "changelog/**"
  - "crates/ob-migrate/src/changelog.rs"
---

- Add one `changelog/<slug>.md` per user-facing change, never a shared list. The slug is the entry's identity, so never rename a file.
- Write for a user: what changed and why it matters. No commit or PR titles, no "various fixes".
- Leave out fixes and performance work unless large (about 2x faster or better, or a fault many users hit).
- Always list breaking changes (`breaking = true`), deprecations and removals, with a `docs` page that says what to do.
- Leave `version` out; set it only for an entry added after the release that carried the change.
