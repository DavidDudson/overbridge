---
paths:
  - "crates/ob-automation/**"
  - "crates/ob-cli/src/automation.rs"
  - "crates/ob-watch/**"
  - "crates/ob-sweep/**"
  - "crates/ob-life/src/armada/**"
  - "crates/obd/src/watch_*.rs"
---

- Record every action overbridge takes on its own through `ob_automation::Log::record`, at the action site. Load `AutomationSection` from the root config and pass it in.
- Record a scan that found nothing as `Outcome::NoOp`, with a reason that stays the same between identical scans, so the run collapses. Put no time or counter in it.
- Pass names from the code as `trigger` and `action`. Never put prompt text, Bash text or secrets in any field.
- Never make a log write fail or delay the action: `record` returns nothing and gives up on a held lock.
- Keep no-op runs in their own stream and budget, so scans cannot push out actions.
- Keep a segment's mtime at or after every time in it: the reader stops there.
