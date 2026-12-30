# A GUI demo: viewed chunks in a review. `just demo-gui gui-viewed`.
kind=gui
scenario=full
description="On the Reviews screen, a hunk marked viewed folds away, and the since-last-view scope leaves only what is new."
poster_at_seconds=4

play() {
  pause 2
  press -s 300 -k F3 -s 100
  pause 2.5
  press -s 300 -M shift -s 300 -k v -s 100 -m shift
  pause 2.5
  press -s 300 -M shift -s 300 -k l -s 100 -m shift
  pause 3
  press -s 300 -M shift -s 300 -k l -s 100 -m shift
  pause 2
}
