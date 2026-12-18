#!/bin/sh
B=$PWD/target/release/panes
out=$OUT
for p in term diff browser; do
  case $p in term) P=term; E="OB_TERM_CMD=$OUT/demo.sh";; diff) P=diff; E="OB_GUI_AUTOSCROLL=1 OB_DIFF_RANGE=HEAD~40";; browser) P=browser; E="OB_URL=https://example.com";; esac
  echo "== $p"
  env OB_PANE=$P $E $B 2>$out/$p.err &
  pid=$!
  sleep 7
  g=$(hyprctl clients -j | jq -r '.[]|select(.pid=='$pid')|"\(.at[0]),\(.at[1]) \(.size[0])x\(.size[1])"')
  grim -g "$g" $out/$p.png
  kill $pid; sleep 1; pkill -f ob-gui-spike-chromium
  head -20 $out/$p.err
done
