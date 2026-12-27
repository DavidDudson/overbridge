---
paths:
  - "changelog/**"
  - "crates/ob-migrate/src/changelog.rs"
  - "site/scripts/changelog-pages.sh"
  - ".github/scripts/pr-entry.sh"
---

- Add one `changelog/<slug>.md` per user-facing change, never a shared list. The slug is the entry's identity, so never rename a file.
- Write for a user: what changed and why it matters. No commit or PR titles, no "various fixes".
- Leave out fixes and performance work unless large (about 2x faster or better, or a fault many users hit).
- Always list breaking changes (`breaking = true`), deprecations and removals, with a `docs` page that says what to do. For a gated one, say it stays off until the next major release and how to turn it on.
- A `feat` PR carries a docs change and a new entry whose `media` is a recorded demo (`demos/<video>`, from a manifest in `site/demos/`). One with nothing a user can see says `Not user-facing: <reason>` in its body instead. A breaking PR's entry names its migration guide in `docs`, or the body says `Migration: no action needed`. `.github/scripts/pr-entry.sh` enforces this.
- Leave `version` out; set it only for an entry added after the release that carried the change.
