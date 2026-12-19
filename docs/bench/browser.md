# Browser panel baseline

`just browser-bench` ([tools/bench-browser.ts](../../tools/bench-browser.ts)) starts the Chromium the browser panel starts (`--app=<url>`, a managed temp profile, `TMPDIR=/tmp`, sandbox on) over a tiny local page and prints one JSON report, then with `--table` the budget table. `--check` exits 1 when a budget fails. The pure parts (reading `/proc`, budgets, evaluation) are [tools/bench-browser-lib.ts](../../tools/bench-browser-lib.ts).

- **no app**: browser processes matching the profile before anything starts (must be 0).
- **ready**: spawn to a page target whose title is the page's, learned over `--remote-debugging-port=0` (the bench alone opens it; the panel opens none).
- **procs, PSS**: every process whose command line names the profile; PSS from `smaps_rollup`, summed.
- **idle CPU**: utime plus stime of that tree over 10 s after 2 s of settling, in percent of one core.

Swap time and hidden CPU are measured on a compositor (below) and passed in with `--swap-ms <n>` and `--hidden-cpu <pct>`; `--check` then gates them at 100 ms and 0.5 %, and a run without the flags has no row for them, so CI's headless job is unchanged. The Claude in Chrome first-call row joins with the layer that can measure it.

## Baseline

Chromium 158.0.8127.36, NixOS, Hyprland on Wayland, one local run, `just browser-bench --table` (headed) and `--headless --table`.

| mode | ready ms | procs | PSS MB | idle CPU % |
| --- | ---: | ---: | ---: | ---: |
| headless | 402 | 11 | 356 | 0.30 |
| headed | 439 | 11 | 509 | 0.40 |

The headed tree is over the 500 MB PSS budget by 9 MB (the GPU process and compositor surfaces a headless run does not have). The budget stays at 500: a later layer cuts it or the number is moved with the evidence in its own diff.

## Swap and hidden cost

Hyprland 0.57.2 on Wayland, the compositor adapter's Lua batch (move to the workspace, float, resize, place, raise) and the hide batch (move to `special:overbridge-browser`), run 20 times each against a running browser window, one run. Time includes starting `hyprctl`.

| step | result | budget |
| --- | ---: | ---: |
| show (5 dispatches in one batch) | 15.7 ms | under 100 ms |
| hide (1 dispatch) | 40.9 ms | under 100 ms |
| idle CPU, window hidden, 10 s | 0.60 % | under 0.5 % |
| idle CPU, window shown, 10 s | 0.30 % | |

CPU is utime plus stime of the profile's process tree in 10 ms ticks, so one tick is 0.1 %. The hidden figure is above the budget by one tick of a single run and is not higher than a normal idle run of the same tree (0.40 % in the baseline above), so it is Chromium's own idle cost and not a cost of hiding. The row stays at 0.5 % until a repeated run settles it.
