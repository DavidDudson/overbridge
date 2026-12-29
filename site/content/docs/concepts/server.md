+++
title = "The daemon"
weight = 5
+++

`overbridge serve` runs `obd`, one long-running daemon per workspaces root. It owns the top-panel refresh: the panel, the agent hook and the merged-PR sweep all ask it, so several triggers inside a minute cause one refresh.

- Clients start it on demand, and it exits after 10 minutes with no request and no open connection or session.
- `overbridge gui` waits for a server before it opens the window: it starts one when none answers, restarts one that hangs, and says why when none can start.
- It is a faster writer, not a dependency: with it down, every caller falls back to refreshing by itself.
- `overbridge server status` shows the client and server versions, pid, uptime, the server's executable (flagged when its file was replaced on disk), cache hits and misses, and the last error. `GET /v1/hello` answers the same identity before any version check.
- `server stop` and `server restart` stop and restart it.
- An agent it starts restarts when it exits, and `overbridge relaunch` works on it. A workspace's agent resumes its conversation; `@root` starts a new one.
- `start`, `new`, `tab`, `thaw` and `up` start each workspace's agent on the server, and `icebox` and `rm` stop it. `block` and `icebox --wait-inbox` stop the agent too, and the inbox event it waits for thaws the workspace and starts it again. An iceboxed workspace starts no agent until thawed. Watch the agents with `overbridge gui`.
- Watch tasks and waking inbox events (review feedback, CI, finished checks) bring agents back: an ended one starts on its task, and a running one gets it in its inbox. A plain `overbridge send` message does not wake an ended agent. The watch removes idle workspaces, sparing the one the window shows, and, with `review-env.enabled`, opens a review environment whose agent runs on the server.
- A client of another version falls back for that call, and a newer client makes the server restart itself after an upgrade.
