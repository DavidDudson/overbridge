# A GUI demo: the loop controls on "Pick up next". `just demo-gui pick-up-next-loop`.
kind=gui
scenario=full
description="The overbridge window on sample data. The Work screen offers Loop on a suggested ticket, then shows a running loop with what is waiting and blocked."
poster_at_seconds=14

play() {
  pause 1
  press -s 300 -k F4
  pause 4
  press -s 300 -M ctrl -s 300 -k k -s 100 -m ctrl
  pause 1.5
  type_text "Scenario: loop"
  pause 1.5
  press -k Return
  pause 5
}
