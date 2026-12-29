# A GUI demo: the window on the stub daemon. `just demo-gui gui-login-expired`.
kind=gui
scenario=login-expired
description="The overbridge window on sample data after the Claude login expired: each stopped agent reads login expired until you run /login."
poster_at_seconds=3

play() {
  pause 8
}
