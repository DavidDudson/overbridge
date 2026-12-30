---
paths:
  - "crates/ob-gui-screensaver*/**"
  - "crates/ob-gui/src/screensaver_*.rs"
  - "crates/ob-gui/src/shell.rs"
---

- Map server views to the screensaver's ships only in `ob-gui-screensaver/src/fleet`, as a pure function with no clock or I/O. Take stages from `ob_state::Stage`, never derive them again. A label holds an item id or a shortened workspace name, never a title or prompt text. Every view but the sidebar is optional.
- Give each armada its own race (`fleet/crew.rs`), which its craft fly whatever their repo; a repo's race is only the armada's preference. Berth mother ships (`sim/berth.rs`) on the black hole's side of their planet, clear of every shown planet and other armada.
- Move the screensaver only in `ob-gui-screensaver/src/sim`: the caller passes the seed and the elapsed time, so never read a clock or another source of randomness there. Under `Motion::Reduced`, `step` changes nothing.
- Take what the user can set of the screensaver from its `screensaver` section (`ob-gui-screensaver/src/config.rs`), read once when the window opens. Off, it arms no timer.
- While the screensaver shows, draw it over everything with no terminal frame, and let the input that wakes it reach nothing underneath. A software-rendered or reduced-motion window shows a still frame.
