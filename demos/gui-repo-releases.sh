# A GUI demo: the window on the stub daemon. `just demo-gui gui-repo-releases`.
kind=gui
scenario=full
description="The Repos screen on sample data: what each repo has released, and the merged PRs that are not out yet."
poster_at_seconds=6

play() {
  pause 3
  press -k F5
  pause 1
  press -k F5
  pause 8
}
