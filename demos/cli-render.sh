# A terminal demo: a local page and a video in a throwaway workspace folder. `just demo-tui cli-render`.
kind=tui
description="In a terminal, overbridge render writes a local page to a PNG and overbridge frames takes two frames from a video, both with no network."
poster_at_seconds=30

play() {
  pause 1
  run " mkdir -p ws/shop && cd ws/shop && echo '<h1>Checkout</h1>' >page.html && ffmpeg -v error -f lavfi -i testsrc=d=3 demo.mp4 && clear"
  pause 4
  run "overbridge render page.html --size 800x600"
  pause 4
  run "overbridge frames demo.mp4 --at 1,2 --crop 160x120+0+0"
  pause 5
}
