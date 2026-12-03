/** Nerd Font Material Design glyphs the panes draw (the `md-*` names from nerdfonts.com/cheat-sheet). Each is one column wide in a Nerd Font Mono. */
export const ICON = {
  Ok: "\u{f05e0}", // md-check_circle
  Alert: "\u{f0028}", // md-alert_circle
  Fail: "\u{f0159}", // md-close_circle
  Pending: "\u{f0996}", // md-progress_clock
  Unknown: "\u{f0766}", // md-circle_outline
  Off: "\u{f0765}", // md-circle
  Blocked: "\u{f0376}", // md-minus_circle
  Merged: "\u{f062d}", // md-source_merge
  Flash: "\u{f0241}", // md-flash
  Fire: "\u{f0238}", // md-fire
  Done: "\u{f012c}", // md-check
  Sync: "\u{f04e6}", // md-sync
  Review: "\u{f0208}", // md-eye
  Watching: "\u{f06d0}", // md-eye_outline
  Queue: "\u{f052b}", // md-traffic_light
  Comments: "\u{f0188}", // md-comment_text
  Limited: "\u{f073a}", // md-cancel
  Muted: "\u{f009b}", // md-bell_off
  Bell: "\u{f009a}", // md-bell
  Idle: "\u{f04b2}", // md-sleep
  Hourglass: "\u{f051f}", // md-timer_sand
  HourglassDone: "\u{f199f}", // md-timer_sand_complete
  Question: "\u{f02d7}", // md-help_circle
  New: "\u{f0394}", // md-new_box
  Hand: "\u{f0e47}", // md-hand_back_right
  Cog: "\u{f0493}", // md-cog
  Frozen: "\u{f0717}", // md-snowflake
  Terminal: "\u{f018d}", // md-console
  Diff: "\u{f08aa}", // md-file_compare
  Clipboard: "\u{f014d}", // md-clipboard_text
  Edit: "\u{f03eb}", // md-pencil
  Broom: "\u{f00e2}", // md-broom
  Calendar: "\u{f00ed}", // md-calendar
  High: "\u{f0737}", // md-arrow_up_bold
  Normal: "\u{f070b}", // md-rhombus
  Low: "\u{f072e}", // md-arrow_down_bold
  Clock12: "\u{f1456}", // md-clock_time_twelve_outline
  Clock3: "\u{f144d}", // md-clock_time_three_outline
  Clock6: "\u{f1450}", // md-clock_time_six_outline
  Clock9: "\u{f1453}", // md-clock_time_nine_outline
  PlayCircle: "\u{f040c}", // md-play_circle
  BranchSync: "\u{f14ce}", // md-source_branch_sync
} as const;

export type Icon = (typeof ICON)[keyof typeof ICON];
