---
paths:
  - "crates/ob-gui/src/**"
  - "crates/ob-gui-diff-gpui/**"
  - "crates/ob-terminal-gpui/**"
  - "crates/ob-gui-api/src/theme.rs"
  - "crates/ob-gui-api/src/metrics.rs"
---

- Take colours from a `Theme` token, never a literal: `repo_guards.rs` fails on one outside `theme.rs`. A new token needs a name unique within the theme and must pass the WCAG floor tests (4.5:1 text, statuses, diffs and terminal text; 3:1 outlines, the prompt mark, syntax, ANSI) on its surface.
- Pick a token by its job (its doc in `theme.rs`). Draw every background `deck`, `hull` only under the pointer, and divide panes with `line`.
- Give every clickable element `clickable` or `clickable_unless` (`crates/ob-gui/src/controls/clickable.rs`), and no other element a pointer cursor or a hover fill. Controls in `controls/` and the diff pane, which cannot reach that trait, set their own.
- Take type, size, radius, spacing and motion values from `ob_gui_api::metrics`, and add a new one there. Set ligatures by surface: on in the diff and editor, off in the window root, terminal, tool output and approvals. Draw state changes at once; only the running glyph and a focused terminal cursor move.
- Draw loading and an empty list in ink, never a status colour, which means a failure.
- A theme setting (`[gui] theme`, `OB_GUI_THEME`) is a built-in name or a file path; a file names its `base` or takes Darcula. A built-in theme is a row of `BUILTINS` in `theme.rs` and passes every floor. Label a `primary` fill with `primary_ink`.
- Write a bad theme file or env entry to stderr and fall back to the built-in theme. Never apply a theme half way. `OB_GUI_THEME_WATCH=1` (off by default, for development) reloads the `OB_GUI_THEME` file on save; a bad save keeps the theme in use.
- Add a text/surface pair that must stay readable to `Theme::contrast_checks`; the contrast test and the palette's `Gallery` view (`gallery.rs`) both read it. The `Gallery` view also lists every token and the frame stats.
