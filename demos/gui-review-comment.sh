# A GUI demo: a comment on a PR line. `just demo-gui gui-review-comment`.
kind=gui
scenario=demo
description="The Reviews screen on sample data. A comment is written on a line of the pull request, saved, and shows inline as pending."
poster_at_seconds=9

play() {
  mkdir -p "$OVERBRIDGE_ROOT/.overbridge"
  echo demo >"$OVERBRIDGE_ROOT/.overbridge/action-human-token"
  press -s 500 -k F3 -s 300
  pause 2
  press -s 300 -M shift -s 300 -k d -s 100 -m shift
  pause 2
  press -s 300 -k n
  press -s 300 -k j
  press -s 300 -k j
  pause 1
  press -s 300 -k i
  pause 1
  type_text "Log the delay before we sleep."
  pause 1.5
  press -s 300 -k Return
  pause 4
}
