#!/bin/sh
"$1" 2>/dev/null &
pid=$!
sleep 4
g=$(hyprctl clients -j | jq -r '.[]|select(.pid=='$pid')|"\(.at[0]),\(.at[1]) \(.size[0])x\(.size[1])"')
echo "geom=$g"
which grim >/dev/null 2>&1 && grim -g "$g" $2/shot.png
kill $pid
