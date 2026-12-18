#!/bin/sh
B=$PWD/target/release/panes
out=$OUT
rm -rf /tmp/ob-gui-spike-chromium
# browser: fps + CPU over 12s, with a scrolling page (wheel not injected; use animated page)
cat > /tmp/anim.html <<'EOF'
<html><body style="margin:0;background:#123"><div id=b style="width:100px;height:100px;background:#f80;position:absolute"></div><script>let x=0;function f(){x=(x+4)%1000;b.style.left=x+'px';requestAnimationFrame(f)}f()</script></body></html>
EOF
OB_PANE=browser OB_URL=file:///tmp/anim.html $B 2>$out/m_browser.err &
pid=$!
sleep 6
t0=$(awk '{print $14+$15}' /proc/$pid/stat); sumt(){ for p in $(pgrep -f remote-debugging-port=9333); do awk '{print $14+$15}' /proc/$p/stat; done | awk '{s+=$1}END{print s}'; }
c0=$(sumt)
sleep 10
t1=$(awk '{print $14+$15}' /proc/$pid/stat); c1=$(sumt)
echo gpui_cpu_pct=$((t1-t0)) chromium_main_cpu_ticks=$(( c1-c0 )) over 10s ticks100hz
pss=$(for p in $pid $(pgrep -f remote-debugging-port=9333); do awk '/^Pss:/{s+=$2}END{print s}' /proc/$p/smaps_rollup; done | awk '{s+=$1}END{print s}')
echo total_pss_kb=$pss
grim -g "$(hyprctl clients -j | jq -r '.[]|select(.pid=='$pid')|"\(.at[0]),\(.at[1]) \(.size[0])x\(.size[1])"')" $out/anim.png
kill $pid; sleep 1; pkill -f remote-debugging-port=9333
tail -3 $out/m_browser.err
