#!/bin/sh
# usage: idle.sh <bin> <rows>
OB_GUI_ROWS=$2 "$1" 2>/dev/null &
pid=$!
sleep 5
tick() { awk '{print $14+$15}' /proc/$pid/stat; }
vol() { cat /proc/$pid/task/*/status | awk '/^voluntary_ctxt_switches/{a+=$2} /^nonvoluntary_ctxt_switches/{b+=$2} END{print a, b}'; }
t0=$(tick); v0=$(vol)
sleep 60
t1=$(tick); v1=$(vol)
hz=$(getconf CLK_TCK)
echo "cpu_ticks=$((t1-t0)) hz=$hz"
echo "ctx0=$v0 ctx1=$v1"
grep -E '^(Rss|Pss|Pss_Anon|Pss_File|Pss_Shmem):' /proc/$pid/smaps_rollup
grep -E '^(VmRSS|VmHWM|Threads)' /proc/$pid/status
kill $pid
