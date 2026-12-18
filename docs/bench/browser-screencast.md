# Screencast cost (#683, #1061)

`cargo run --release -p ob-browser --example screencast-bench` ([screencast-bench.rs](../../crates/ob-browser/examples/screencast-bench.rs)) starts headless Chromium 158 through `Bridge` (the pane's real requests over the debugging pipe), shows and focuses the pane and measures ten seconds after two of settling. **working** sends a key every 500 ms (the pane's 10 fps active rate), **resting** sends none (its 2 fps idle rate after 3 s). CPU is percent of one core: **browser** is Chromium's whole process tree, **pump** is this process (pipe reads, JSON, base64). The JPEG decode and the GPUI paint belong to the toolkit and are **not** in these numbers.

NixOS, one local run, release build.

| page | mode | fps | browser CPU % | pump CPU % | PSS MB |
| --- | --- | ---: | ---: | ---: | ---: |
| idle (static) | working | 0.0 | 0.5 | 0.2 | 408 |
| idle (static) | resting | 0.0 | 0.3 | 0.1 | 408 |
| scrolling (60 Hz JS) | working | 9.5 | 35.1 | 0.3 | 439 |
| scrolling (60 Hz JS) | resting | 2.7 | 16.8 | 0.2 | 436 |
| animated (CSS) | working | 9.7 | 25.1 | 0.3 | 415 |
| animated (CSS) | resting | 2.8 | 13.4 | 0.1 | 415 |

A static page costs nothing: the screencast sends no frame when nothing changed (damage-only), and the 0.3 to 0.5 % is Chromium's own idle. A page that keeps repainting costs 13 to 35 % of a core in Chromium, which is the page's own rendering plus encoding, and it stays at 13 to 17 % even at 2.7 fps, so lowering the rate does not bring it near the epic's 6 % budget. The spike's 24 % GPUI side was the decode and paint of 60 fps; at 2 to 10 fps that part is a fraction, but it is unmeasured here.

Findings that changed the code:

- The pipe is the browser's endpoint, not a page's: `Page.startScreencast` sent bare is never answered (the first run had 0 frames). `Target.setAutoAttach` with `flatten` and a `sessionId` on each request fixed it.
- `TMPDIR=/tmp` and the sandbox on (no `--no-sandbox`) worked from the nix shell.

Recommendation: keep the separate `--app` window the default (no frame transport, hidden cost 0.3 to 0.6 %, [browser.md](browser.md)) and offer the pane as the option for pages that sit still. An animated page in the pane is over budget whatever the frame rate; the pane should drop to the window (the slot's `window_available` fallback runs the other way) or stop streaming when the page has not changed.
