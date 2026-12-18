# Browser panel baseline

`just browser-bench` ([tools/bench-browser.ts](../../tools/bench-browser.ts)) starts the Chromium the browser panel starts (`--app=<url>`, a managed temp profile, `TMPDIR=/tmp`, sandbox on) over a tiny local page and prints one JSON report, then with `--table` the budget table. `--check` exits 1 when a budget fails. The pure parts (reading `/proc`, budgets, evaluation) are [tools/bench-browser-lib.ts](../../tools/bench-browser-lib.ts).

- **no app**: browser processes matching the profile before anything starts (must be 0).
- **ready**: spawn to a page target whose title is the page's, learned over `--remote-debugging-port=0` (the bench alone opens it; the panel opens none).
- **procs, PSS**: every process whose command line names the profile; PSS from `smaps_rollup`, summed.
- **idle CPU**: utime plus stime of that tree over 10 s after 2 s of settling, in percent of one core.

Swap time, hidden CPU and Claude in Chrome rows join the harness with the layers that can measure them (compositor adapters, tmux swap).

## Baseline

Chromium 158.0.8127.36, NixOS, Hyprland on Wayland, one local run, `just browser-bench --table` (headed) and `--headless --table`.

| mode | ready ms | procs | PSS MB | idle CPU % |
| --- | ---: | ---: | ---: | ---: |
| headless | 402 | 11 | 356 | 0.30 |
| headed | 439 | 11 | 509 | 0.40 |

The headed tree is over the 500 MB PSS budget by 9 MB (the GPU process and compositor surfaces a headless run does not have). The budget stays at 500: a later layer cuts it or the number is moved with the evidence in its own diff.
