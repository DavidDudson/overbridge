#!/bin/sh
"$1" 2>/dev/null &
pid=$!
sleep 5
a=$(cat /proc/$pid/task/*/status | awk '/^voluntary_ctxt_switches/{a+=$2} END{print a}')
sleep 10
b=$(cat /proc/$pid/task/*/status | awk '/^voluntary_ctxt_switches/{a+=$2} END{print a}')
echo "vol_ctx_per_s=$(( (b-a)/10 ))"
kill $pid
