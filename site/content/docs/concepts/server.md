+++
title = "The daemon"
weight = 5
+++

`overbridge serve` runs `obd`, one long-running daemon per workspaces root. It owns the top-panel refresh: the panel, the agent hook and the merged-PR sweep all ask it, so several triggers inside a minute cause one refresh.

- Clients start it on demand, and it exits after 10 minutes with no request.
- It is a faster writer, not a dependency: with it down, every caller falls back to refreshing by itself.
- `overbridge server status` shows the client and server versions, pid, uptime, the server's executable (flagged when its file was replaced on disk), cache hits and misses, and the last error. `GET /v1/hello` answers the same identity before any version check.
- `overbridge server status` shows uptime, cache hits and misses, and the last error. `server stop` and `server restart` do what they say.
- A client of another version falls back for that call, and a newer client makes the server restart itself after an upgrade.
