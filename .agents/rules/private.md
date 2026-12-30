---
paths:
  - "crates/ob-private/**"
  - "crates/ob-work/src/private.rs"
  - "crates/ob-guard/src/private.rs"
---

- Gate every new path that sends text or files to GitHub: `ob_work::private` for an overbridge command, `ob_private::gate` elsewhere.
- Judge a repo that cannot be read as public, and refuse text that cannot be read when the repo is public.
- Keep matched text out of history, stats, audit records and requests. Record `ob_private::gate::recorded(reason)`.
- Let a person alone override a finding, through `private.allow` in the root `config.yml`. Add no command or state file an agent can write.
- Use made-up names and a fake lookup in tests.
