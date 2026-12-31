---
paths:
  - "crates/**/*.rs"
---

- Write a measured duration with `ob_time::duration` and lowercase hex with `ob_fs::hex`. Never write another formatter or encoder.
- Take `Env`, a repo's owner and the package folder from `ob-env`. A crate that needs only these never depends on `ob-cli`.
