# Spike: Chromium --app window host (#682)

Most of the prototype landed as the feature ([ob-browser](../architecture.md), `overbridge browser open|close|status`, the compositor adapters, [browser-bench](../bench/browser.md)). What the issue still asked for, answered from the code and the measurements:

| Question | Answer |
| --- | --- |
| Budgets | [browser.md](../bench/browser.md): ready 402 to 439 ms (under 600), 11 processes (at most 12), swap show 15.7 ms and hide 40.9 ms (under 100). Open: headed PSS 509 MB (budget 500) and hidden idle CPU 0.60 % (budget 0.5, one 10 ms tick of one run). No app open: no browser process, `browser open` is the only start. |
| Cookie isolation | Cookies ignore ports, so the default profile scope is the workspace (`<meta>/browser/<repo>/<ws>`); `profile: repo` shares them on purpose. `profile_dir` refuses names that climb out of the root. |
| Sandbox under Nix | On. The launch arguments never carry `--no-sandbox` (a test pins it) and the bench and screencast bench ran with it on, with `TMPDIR=/tmp`. |
| History | The browser's record is its pid under the apps folder. No URL, cookie or page content is written to `overbridge history`. |
| Claude in Chrome | **Not measured.** It needs the extension signed in inside a managed profile and the session's native-messaging host, which this workspace's session cannot install. Decision stays as the issue's fallback: no CDP port, the pipe only for the pane, a chrome-devtools MCP behind a guard rule if the extension cannot be made reliable. Whether it loads under `--headless=new` is therefore open, so the window backend stays primary. |

Decision: adopt the window backend as the default; the screencast pane is the option ([screencast numbers](../bench/browser-screencast.md)). The two missed budgets (headed PSS 509 MB against 500, hidden idle CPU 0.60 % against 0.5) are accepted for now: the first is the GPU process a headless run does not have, the second is one 10 ms tick of one run. Adoption stays conditional on the Claude in Chrome check, which has its own follow-up item.
