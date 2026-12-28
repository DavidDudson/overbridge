# A terminal demo: real commands against throwaway repos. `just demo-tui cli-wait`.
kind=tui
description="In a terminal, overbridge wait registers a time condition for a workspace and overbridge status shows what it waits on."
poster_at_seconds=17

play() {
  pause 3
  run " overbridge new checkout-button -r webshop"
  pause 2
  run "overbridge wait checkout-button --until after:2h"
  pause 3
  run "overbridge status --all"
  pause 4
}
