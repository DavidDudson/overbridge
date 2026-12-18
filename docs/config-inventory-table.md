# Config constants inventory: full table

Generated from the six sweeps; see [config-inventory.md](config-inventory.md) for method, verdict meanings and the by-crate summary.

| crate | file:line | name | value | controls | who | risk | verdict | proposed key | notes |
|---|---|---|---|---|---|---|---|---|---|
| `obd-client` | `crates/obd-client/src/http.rs:13` | `MAX_REPLY` | `4 MiB` | `max reply body read from obd` | `dev` | `low` | `configurable` | `obd-client.max-reply` | `size type 4MiB` |
| `obd-client` | `crates/obd-client/src/http.rs:15` | `DEADLINE_SLACK` | `200ms` | `slack added to caller deadline for read/write` | `dev` | `low` | `keep` |  | `invariant: transport detail` |
| `obd-client` | `crates/obd-client/src/http.rs:18` | `COMPONENT` | `NON_ALPHANUMERIC AsciiSet` | `URL path component encoding` | `nobody` | `high` | `keep` |  | `protocol` |
| `obd-client` | `crates/obd-client/src/http.rs:103` | `WRITE_CHUNK` | `16 KiB` | `request write chunk size` | `nobody` | `low` | `keep` |  | `invariant: tuning-free buffer` |
| `obd-client` | `crates/obd-client/src/http.rs:130` | `CONNECT_RETRY` | `2ms` | `sleep between connect retries to socket` | `dev` | `low` | `configurable` | `obd-client.connect-retry` | `duration; rare` |
| `obd-client` | `crates/obd-client/src/lib.rs:25` | `CLIENT_START_HEADER` | `x-overbridge-client-start` | `request header name` | `nobody` | `high` | `keep` |  | `protocol` |
| `obd-client` | `crates/obd-client/src/lib.rs:27` | `DEFAULT_TIMEOUT` | `500ms` | `default per-call timeout for obd requests when caller gives none` | `operator` | `med` | `configurable` | `obd-client.timeout` | `duration; callers still override` |
| `obd-client` | `crates/obd-client/examples/notify_bench.rs:12-17` | `WARMUP/SAMPLES/MICROS_PER_SEC/BUDGET_US` | `200/3000/1e6/500us` | `bench harness` | `nobody` | `low` | `keep` |  | `bench-only example, not runtime` |
| `obd-cmd` | `crates/obd-cmd/src/usage.rs:18` | `BASELINE` | `1s` | `sampling window for CPU baseline in 'overbridge usage'` | `user` | `low` | `configurable` | `obd.usage.baseline` | `duration` |
| `obd-cmd` | `crates/obd-cmd/src/usage.rs:20` | `HEADER` | `group,kind,procs,cpu,mem,subagents` | `table columns` | `nobody` | `low` | `keep` |  | `output format; golden-tested` |
| `obd-cmd` | `crates/obd-cmd/src/usage.rs:24-25` | `MIB/GIB` | `1024 / 1024*1024 (KiB units)` | `unit math for mem display` | `nobody` | `low` | `keep` |  | `invariant` |
| `obd-cmd` | `crates/obd-cmd/src/lib.rs:15` | `ROUTES` | `priority,reclaim,reap,usage` | `command routing table` | `nobody` | `med` | `keep` |  | `arch: command registry` |
| `obd-cmd` | `crates/obd-cmd/src/{priority,reclaim,reap,usage}.rs` | `USAGE/NO_PASS/OFF/NO_PROCS` | `message strings` | `CLI help/error text` | `nobody` | `low` | `keep` |  | `format text, not tunable` |
| `obd` | `crates/obd/src/daemon.rs:31` | `SWEEP_TICK` | `5s` | `how often the sweep/housekeeping loop wakes` | `operator` | `med` | `configurable` | `obd.sweep-tick` | `duration` |
| `obd` | `crates/obd/src/daemon.rs:33` | `WATCH_POLL` | `10s` | `how often daemon polls watch state` | `operator` | `med` | `configurable` | `obd.watch-poll` | `duration` |
| `obd` | `crates/obd/src/daemon.rs:35` | `IDLE_CHECK` | `30s` | `how often idle-exit is evaluated` | `operator` | `low` | `configurable` | `obd.idle-check` | `duration` |
| `obd` | `crates/obd/src/daemon.rs:38` | `UPSTREAM_KEEPALIVE` | `60s` | `keepalive to upstream TS server` | `operator` | `med` | `configurable` | `obd.upstream.keepalive` | `duration` |
| `obd` | `crates/obd/src/daemon.rs:40` | `DRAIN_GRACE` | `5s` | `shutdown drain grace for in-flight requests` | `operator` | `med` | `configurable` | `obd.drain-grace` | `duration` |
| `obd` | `crates/obd/src/daemon.rs:401` | `PUBLISH_BODY_MAX` | `4096 B` | `max body of event publish POST` | `dev` | `low` | `keep` |  | `security-boundary: local request cap` |
| `obd` | `crates/obd/src/handler.rs:31` | `IDLE_EXIT` | `10min` | `obd exits after this long without requests` | `operator` | `med` | `configurable` | `obd.idle-exit` | `duration; 0 = never` |
| `obd` | `crates/obd/src/handler.rs:26,28` | `VERSION_HEADER/BUILD_HEADER` | `x-overbridge-version / x-overbridge-build` | `handshake headers` | `nobody` | `high` | `keep` |  | `protocol` |
| `obd` | `crates/obd/src/upstream.rs:18` | `START_LOCK` | `30s` | `lock hold while starting the upstream server` | `operator` | `med` | `configurable` | `obd.upstream.start-lock` | `duration` |
| `obd` | `crates/obd/src/events.rs:19` | `HEARTBEAT` | `15s` | `SSE heartbeat interval` | `operator` | `low` | `configurable` | `obd.events.heartbeat` | `duration` |
| `obd` | `crates/obd/src/events.rs:20-21` | `HEARTBEAT_FRAME/CONNECTED_FRAME` | `": ping" / ": connected"` | `SSE frames` | `nobody` | `med` | `keep` |  | `protocol` |
| `obd` | `crates/obd/src/events.rs:30` | `BACKLOG` | `64` | `per-subscriber SSE backlog before drop` | `operator` | `low` | `configurable` | `obd.events.backlog` | `int` |
| `obd` | `crates/obd/src/session_run.rs:34` | `POLL` | `100ms` | `session pty poll interval` | `dev` | `low` | `configurable` | `obd.session.poll` | `duration` |
| `obd` | `crates/obd/src/session_run.rs:36` | `SPAWN_RETRY` | `2s` | `retry delay for session spawn` | `operator` | `low` | `configurable` | `obd.session.spawn-retry` | `duration` |
| `obd` | `crates/obd/src/session_run.rs:38` | `RELAUNCH_KILL` | `10s` | `wait before killing during relaunch` | `operator` | `low` | `configurable` | `obd.session.relaunch-kill` | `duration` |
| `obd` | `crates/obd/src/session_run.rs:40` | `BACKLOG` | `256` | `session output backlog frames` | `operator` | `low` | `configurable` | `obd.session.backlog` | `int` |
| `obd` | `crates/obd/src/session_route.rs:15,18` | `PREFIX/TAG_OUTPUT` | `/session / 0` | `session route + frame tag` | `nobody` | `high` | `keep` |  | `protocol` |
| `obd` | `crates/obd/src/files.rs:13` | `SOCKET_PATH_MAX` | `104` | `max unix socket path length (macOS sun_path)` | `nobody` | `high` | `keep` |  | `invariant: OS limit` |
| `obd` | `crates/obd/src/files.rs:16` | `PID_WRITE_GRACE` | `2s` | `grace before a pid file is treated stale` | `dev` | `low` | `keep` |  | `invariant: race guard` |
| `obd` | `crates/obd/src/pass.rs:31` | `PASS_ORDER` | `Usage,Reap,Reclaim,Priority` | `order passes run within a tick` | `operator` | `med` | `keep` |  | `arch: ordering has dependencies` |
| `obd` | `crates/obd/src/pass.rs:34` | `PASS_TICK` | `10s` | `base tick of the pass scheduler` | `operator` | `med` | `configurable` | `obd.passes.tick` | `duration; floors usage-interval` |
| `obd` | `crates/obd/src/pass.rs:37` | `TICK_SLACK` | `1s` | `slack tolerated on a pass tick` | `dev` | `low` | `keep` |  | `invariant` |
| `obd` | `crates/obd/src/pass.rs:44` | `Usage pass interval` | `10s (inline)` | `usage pass period` | `operator` | `low` | `configurable` | `obd.passes[].interval` | `list of {name, interval}; perf.usage-interval-seconds exists (floored by this)` |
| `obd` | `crates/obd/src/pass.rs:188` | `MARKER_MAX_AGE_MS` | `60s` | `age after which a pass marker is stale` | `dev` | `low` | `configurable` | `obd.passes.marker-max-age` | `duration` |
| `obd` | `crates/obd/src/ticker.rs:21` | `SUPPORTED` | `5 pass names` | `passes the Rust ticker owns` | `nobody` | `med` | `keep` |  | `arch: capability list` |
| `obd` | `crates/obd/src/usage_record.rs:19` | `USAGE_PASS_MS` | `10s` | `usage sample cadence floor` | `operator` | `low` | `configurable` | `obd.usage.pass` | `already configurable via perf.usage-interval-seconds (floor)` |
| `obd` | `crates/obd/src/usage_record.rs:21` | `GAP_INTERVALS` | `2.5` | `gap multiple that breaks a usage series` | `dev` | `low` | `configurable` | `obd.usage.gap-intervals` | `float` |
| `obd` | `crates/obd/src/usage_record.rs:23` | `USAGE_MAX_BYTES` | `16 MiB` | `usage history file cap before rotation` | `operator` | `low` | `configurable` | `obd.usage.max-size` | `size type` |
| `obd` | `crates/obd/src/usage_record.rs:24-25` | `MACHINE_KEY/LIMITS_KEY` | `@machine / @limits` | `reserved group keys` | `nobody` | `med` | `keep` |  | `format` |
| `obd` | `crates/obd/src/usage_pass.rs:14` | `COMPARABLE_MS` | `60s` | `window within which usage samples compare` | `dev` | `low` | `configurable` | `obd.usage.comparable` | `duration` |
| `obd` | `crates/obd/src/reclaim.rs:16` | `MIN_GAP_MS` | `10s` | `samples closer than this are one observation (passes run every 20s)` | `dev` | `low` | `keep` |  | `invariant tied to pass cadence` |
| `obd` | `crates/obd/src/reclaim.rs:18` | `MAX_GAP_MS` | `60s` | `streak older than this lapses` | `dev` | `low` | `keep` |  | `invariant tied to pass cadence` |
| `obd` | `crates/obd/src/reclaim.rs:21` | `HEAVY_PROGRAMS` | `19 names: ng,ngc,ng-packagr,nx,tsc,vue-tsc,karma,cypress,playwright,webpack,vite,esbuild,rollup,rspack,turbo,storybook,vitest,jest,bun test` | `programs reclaim treats as heavy and may stop` | `user` | `med` | `configurable` | `obd.heavy.programs` | `list of {program} shared with ob-check; duplicated in 3 places (reclaim.rs, flow_heavy.rs, src/heavy.ts): dedupe into one list` |
| `obd` | `crates/obd/src/reclaim.rs:43` | `INTERPRETERS` | `node,nodejs,bun,deno` | `interpreters looked through to find the script` | `user` | `low` | `configurable` | `obd.heavy.interpreters` | `list` |
| `obd` | `crates/obd/src/reclaim.rs:47` | `PROTECTED` | `claude,agy,overbridge,ws,tmux,zellij` | `programs reclaim never stops` | `user` | `high` | `configurable` | `obd.reclaim.protected` | `list; additive only, built-ins always protected (safety)` |
| `obd` | `crates/obd/src/reclaim_pass.rs:23` | `MAX_NICE` | `19` | `upper nice bound` | `nobody` | `low` | `keep` |  | `invariant: OS range` |
| `obd` | `crates/obd/src/reclaim_pass.rs:26` | `PASS_SECONDS` | `20` | `reclaim pass cadence` | `operator` | `med` | `configurable` | `obd.reclaim.pass-interval` | `duration; schema text hard-codes 20s` |
| `obd` | `crates/obd/src/reclaim_pass.rs:29` | `HISTORY_MAX_BYTES` | `4 MiB` | `reclaim history cap` | `operator` | `low` | `configurable` | `obd.reclaim.history-max` | `size type` |
| `obd` | `crates/obd/src/reclaim_run.rs:129,309,385` | `pressure.log / reclaim.json / pressure.json` | `file names under meta` | `state files` | `nobody` | `low` | `keep` |  | `format: on-disk layout read by TS` |
| `obd` | `crates/obd/src/pressure.rs:210` | `SHELLS` | `sh,bash,zsh,fish,dash,nu,login,script` | `shell wrappers skipped when classifying process` | `user` | `low` | `configurable` | `obd.heavy.shells` | `list; also in ob-checkq command.rs SHELLS (4 names): unify` |
| `obd` | `crates/obd/src/priority.rs:14` | `WORKSPACE_ENV` | `OVERBRIDGE_NAME` | `env var identifying workspace` | `nobody` | `high` | `keep` |  | `protocol: env contract` |
| `obd` | `crates/obd/src/priority.rs:24-26` | `MIN_WORKSPACE_NICE/MAX_NICE/NICE_STEP` | `1 / 19 / 4` | `nice clamps and step` | `operator` | `med` | `configurable` | `obd.priority.nice-step` | `nice per class already configurable via priority-classes; step is fallback; bounds keep` |
| `obd` | `crates/obd/src/priority_run.rs:25` | `CALL_LIMIT` | `5s` | `per-call limit for priority child calls` | `operator` | `low` | `configurable` | `obd.priority.call-limit` | `duration` |
| `obd` | `crates/obd/src/priority_run.rs:28` | `REMOVING_GRACE_MS` | `30s` | `removal-mark grace` | `operator` | `low` | `configurable` | `obd.removing-grace` | `DUPLICATE of ob-sweep common.rs:8 and watch_run.rs:53: one key in shared place` |
| `obd` | `crates/obd/src/reap.rs:12` | `REAPED_KEEP_MS` | `7 days` | `how long reaped-session records are kept` | `operator` | `low` | `configurable` | `obd.reap.keep` | `duration` |
| `obd` | `crates/obd/src/reap.rs:15` | `TERM_GRACE_MS` | `3s` | `TERM to KILL grace on reap` | `operator` | `med` | `configurable` | `obd.reap.term-grace` | `duration` |
| `obd` | `crates/obd/src/reap.rs:18` | `TMP_GRACE_MS` | `60s` | `age before stray tmp files are reaped` | `operator` | `low` | `configurable` | `obd.reap.tmp-grace` | `duration` |
| `obd` | `crates/obd/src/reap_run.rs:24` | `GENERATED` | `.claude,.agents` | `dirs treated as generated, not workspace content` | `user` | `low` | `configurable` | `obd.reap.generated-dirs` | `list` |
| `obd` | `crates/obd/src/watch_tick.rs:31` | `WATCH_ROWS_MAX_AGE_MS` | `15 min` | `cached watch rows max age` | `operator` | `low` | `configurable` | `obd.watch.rows-max-age` | `duration; same value as ob-sweep REVIEW_ROWS_MAX_AGE_MS` |
| `obd` | `crates/obd/src/watch_tick.rs:34` | `AGENT_START_GRACE_MS` | `5 min` | `grace before an agent that has not started is respawned` | `operator` | `med` | `configurable` | `watch.agent-start-grace` | `duration` |
| `obd` | `crates/obd/src/watch_tick.rs:38` | `MAX_RESPAWNS_PER_TICK` | `2` | `cap on agent respawns per tick (herd control)` | `operator` | `med` | `configurable` | `watch.max-respawns-per-tick` | `int` |
| `obd` | `crates/obd/src/watch_run.rs:45` | `READ_MS` | `60s` | `budget for watch data read child` | `operator` | `low` | `configurable` | `watch.read-timeout` | `overlaps timeouts.*; fold into timeouts` |
| `obd` | `crates/obd/src/watch_run.rs:47` | `DELIVER_MS` | `5 min` | `budget to deliver a trigger to an agent` | `operator` | `low` | `configurable` | `watch.deliver-timeout` | `duration` |
| `obd` | `crates/obd/src/watch_run.rs:49` | `EXTRA_MS` | `5 min` | `budget for extra-effect children` | `operator` | `low` | `configurable` | `watch.extra-timeout` | `duration` |
| `obd` | `crates/obd/src/watch_run.rs:51` | `MAIN_RED_MS` | `30s` | `main-red lookup freshness` | `operator` | `low` | `configurable` | `watch.main-red-ttl` | `duration` |
| `obd` | `crates/obd/src/watch_run.rs:53` | `REMOVING_GRACE_MS` | `30s` | `removal-mark grace` | `operator` | `low` | `configurable` | `obd.removing-grace` | `duplicate; see priority_run.rs:28` |
| `obd` | `crates/obd/src/watch_run.rs:696` | `WEDGED_MS` | `10 min` | `tick considered wedged after this long` | `operator` | `med` | `configurable` | `watch.wedged-after` | `duration` |
| `obd` | `crates/obd/src/watch_run.rs:698` | `MAX_FAILED_BEATS` | `3` | `failed beats before the watch loop restarts` | `operator` | `med` | `configurable` | `watch.max-failed-beats` | `int` |
| `obd` | `crates/obd/src/watch_host.rs:17` | `GIT_TIMEOUT` | `60s` | `git subprocess limit in the watch host` | `operator` | `low` | `configurable` | `timeouts.git-seconds` | `already configurable key; wire it and confirm default parity` |
| `obd` | `crates/obd/src/watch_facts.rs:20-26` | `KINDS/STATUSES/OUTCOMES` | `propose kinds, statuses, outcomes lists` | `allowed enum values for propose findings` | `nobody` | `med` | `keep` |  | `format: shared with TS schema` |
| `obd` | `crates/obd/src/prlist_run.rs:39` | `INVALIDATE_LIMIT` | `800ms` | `limit for invalidate call on PR list` | `dev` | `low` | `configurable` | `obd.prlist.invalidate-limit` | `duration` |
| `obd` | `crates/obd/src/prlist_run.rs:42` | `DEFAULT_RECONCILE_MINUTES` | `5.0` | `PR list reconcile period` | `user` | `low` | `configurable` | `watch.reconcile-minutes` | `already configurable; this is its default` |
| `obd` | `crates/obd/src/prlist_run.rs:45` | `ROUTE_PREFIX` | `/refresh/prlist/` | `route` | `nobody` | `high` | `keep` |  | `protocol` |
| `obd` | `crates/obd/src/{silence_run,worklist_run,batch_run,context_run,gh_run,ci_run}.rs` | `ROUTE constants` | `/refresh/silence, /refresh/worklist, /pr-checks, /pr-context, /gh/read, /gh/invalidate, /ci/logs` | `HTTP routes` | `nobody` | `high` | `keep` |  | `protocol` |
| `obd` | `crates/obd/src/silence_run.rs:22` | `BODY_MAX` | `1 MiB` | `request body cap` | `dev` | `low` | `keep` |  | `security-boundary: request cap` |
| `obd` | `crates/obd/src/gh_run.rs:32` | `BODY_MAX` | `1 MiB` | `request body cap` | `dev` | `low` | `keep` |  | `security-boundary: request cap` |
| `obd` | `crates/obd/src/daemon_beats.rs:112` | `STATUS_BODY_MAX` | `1 MiB` | `status body cap` | `dev` | `low` | `keep` |  | `security-boundary` |
| `obd` | `crates/obd/src/daemon_beats.rs:110` | `STATUS_UPSTREAM_WAIT` | `1s` | `wait for upstream when reporting status` | `dev` | `low` | `configurable` | `obd.status.upstream-wait` | `duration` |
| `obd` | `crates/obd/src/gh_run.rs:35` | `BULK_WINDOW` | `100ms` | `batching window of gh bulk reads` | `operator` | `low` | `configurable` | `gh-bulk.window` | `extend existing gh-bulk block; duration` |
| `obd` | `crates/obd/src/gh_run.rs:38` | `FORWARD_LIMIT` | `800ms` | `limit forwarding invalidate to upstream` | `dev` | `low` | `configurable` | `gh-bulk.forward-limit` | `duration` |
| `obd` | `crates/obd/src/worklist_run.rs:32` | `TTL_MS` | `60s` | `worklist cache fresh TTL` | `user` | `low` | `configurable` | `obd.worklist.ttl` | `duration` |
| `obd` | `crates/obd/src/worklist_run.rs:35` | `STALE_MS` | `10 min` | `worklist stale-while-revalidate window` | `user` | `low` | `configurable` | `obd.worklist.stale` | `duration` |
| `obd` | `crates/obd/src/worklist_run.rs:38` | `BOARDS_IN_FLIGHT` | `4` | `concurrent board fetches` | `operator` | `med` | `configurable` | `obd.worklist.in-flight` | `int; GitHub rate limit` |
| `obd` | `crates/obd/src/batch_run.rs:30` | `BATCH_WINDOW_MS` | `250ms` | `PR-checks batching window` | `operator` | `low` | `configurable` | `obd.pr-checks.window` | `duration` |
| `obd` | `crates/obd/src/batch_run.rs:33` | `PR_STALE_MS` | `10 min` | `PR checks cache staleness` | `user` | `low` | `configurable` | `obd.pr-checks.stale` | `duration` |
| `obd` | `crates/obd/src/batch_run.rs:36` | `IN_FLIGHT` | `2` | `concurrent PR check fetches` | `operator` | `med` | `configurable` | `obd.pr-checks.in-flight` | `int` |
| `obd` | `crates/obd/src/claims.rs:14` | `CLAIMED_TTL_MS` | `5s` | `TTL of claims lookup cache` | `dev` | `low` | `configurable` | `obd.claims.ttl` | `duration` |
| `obd` | `crates/obd/src/export.rs:14` | `TICK` | `15s` | `export pass tick` | `operator` | `low` | `configurable` | `obd.export.tick` | `duration` |
| `obd` | `crates/obd/src/export.rs:17` | `MIN_INTERVAL_MS` | `60s` | `min interval between exports` | `user` | `low` | `configurable` | `perf.live-export.min-interval` | `extends perf.live-export` |
| `obd` | `crates/obd/src/export.rs:20` | `ONLINE_INTERVAL_MS` | `60 min` | `interval for online export` | `user` | `low` | `configurable` | `perf.live-export.online-interval` | `extends perf.live-export` |
| `obd` | `crates/obd/src/export_run.rs:22` | `CHILD_LIMIT` | `120s` | `export child timeout` | `operator` | `low` | `configurable` | `timeouts.job-seconds` | `existing timeouts family (job-seconds); confirm and wire` |
| `obd` | `crates/obd/src/export_run.rs:25` | `OB_VAR` | `OVERBRIDGE_OB` | `env var naming the ob binary` | `nobody` | `med` | `keep` |  | `protocol: env contract` |
| `obd` | `crates/obd/src/export_status.rs:68,74` | `export/status.json, overbridge-stats.jsonl` | `file names` | `export output files` | `user` | `low` | `configurable` | `perf.live-export.path` | `file name/dir; low value` |
| `obd` | `crates/obd/src/webhook.rs:16` | `RING_TTL_MS` | `60 min` | `webhook delivery-id dedupe ring TTL` | `operator` | `low` | `configurable` | `obd.webhook.ring-ttl` | `duration` |
| `obd` | `crates/obd/src/webhook.rs:17` | `RING_MAX` | `1000` | `dedupe ring size` | `operator` | `low` | `configurable` | `obd.webhook.ring-max` | `int` |
| `obd` | `crates/obd/src/webhook_run.rs:28` | `SECRET_TTL_MS` | `5 min` | `webhook secret cache TTL` | `operator` | `low` | `configurable` | `obd.webhook.secret-ttl` | `duration` |
| `obd` | `crates/obd/src/webhook_run.rs:30` | `SECRET_COMMAND_MS` | `10s` | `limit for secret command` | `operator` | `low` | `configurable` | `obd.webhook.secret-command-timeout` | `duration` |
| `obd` | `crates/obd/src/webhook_run.rs:32` | `SECRET_RETRY_MS` | `30s` | `retry after secret fetch failure` | `operator` | `low` | `configurable` | `obd.webhook.secret-retry` | `duration` |
| `obd` | `crates/obd/src/webhook_run.rs:34` | `READ_LIMIT` | `10s` | `per-connection read limit` | `operator` | `med` | `configurable` | `obd.webhook.read-limit` | `duration; security: slowloris guard, floor it` |
| `obd` | `crates/obd/src/webhook_run.rs:36` | `MAX_CONNECTIONS` | `64` | `concurrent webhook connections` | `operator` | `med` | `configurable` | `obd.webhook.max-connections` | `int; security: floor/ceiling` |
| `obd` | `crates/obd/src/webhook_run.rs:38-39` | `BIND_ATTEMPTS/BIND_WAIT` | `20 / 500ms` | `retry binding webhook port` | `operator` | `low` | `configurable` | `obd.webhook.bind` | `object {attempts, wait}; port itself already in watch.webhooks` |
| `obd` | `crates/obd/src/webhook_run.rs:41` | `ACCEPT_BACKOFF` | `100ms` | `backoff after accept error` | `dev` | `low` | `keep` |  | `invariant` |
| `obd` | `crates/obd/src/webhook_run.rs:467` | `EFFECT_LIMIT` | `500ms` | `limit on webhook-triggered effect call` | `dev` | `low` | `configurable` | `obd.webhook.effect-limit` | `duration` |
| `obd` | `crates/obd/src/mux_run.rs:11` | `TAB_RETRY_MS` | `[250,500]` | `retry backoff for tab ops` | `dev` | `low` | `configurable` | `obd.mux.tab-retry` | `list of durations` |
| `obd` | `crates/obd/examples/{reclaim,webhook}_bench.rs` | `WARMUP/COUNT/BODY` | `200/2000` | `bench params` | `nobody` | `low` | `keep` |  | `bench-only` |
| `ob-watch` | `crates/ob-watch/src/tick.rs:6` | `WATCH_TICK_MS` | `60s` | `watch tick interval` | `operator` | `med` | `configurable` | `watch.tick` | `duration; no key today` |
| `ob-watch` | `crates/ob-watch/src/tick.rs:9` | `WATCH_STARTUP_MS` | `10s` | `delay of first tick after start` | `operator` | `low` | `configurable` | `watch.startup-delay` | `duration` |
| `ob-watch` | `crates/ob-watch/src/entries.rs:12` | `WATCH_RETRY_MS` | `30 min` | `retry delay for failed watch entry` | `operator` | `low` | `configurable` | `watch.retry` | `duration` |
| `ob-watch` | `crates/ob-watch/src/hold.rs:8` | `HOUR_MS` | `3_600_000` | `unit` | `nobody` | `low` | `keep` |  | `unit math` |
| `ob-watch` | `crates/ob-watch/src/config.rs:49-66` | `from_json defaults` | `enabled true, idle 10, cooldown 30, max 3, thaw false, draft-hold 24, skip-main-red true` | `defaults of existing watch.* keys` | `user` | `low` | `configurable` | `watch.*` | `already configurable; defaults duplicated in TS, schema and here: move to one compiled default` |
| `ob-watch` | `crates/ob-watch/src/digest.rs:11` | `MAX_DIGEST_CHARS` | `1800` | `digest text cap sent to agent` | `user` | `low` | `configurable` | `watch.digest.max-chars` | `int` |
| `ob-watch` | `crates/ob-watch/src/digest.rs:13` | `MAX_THREADS` | `8` | `review threads listed in digest` | `user` | `low` | `configurable` | `watch.digest.max-threads` | `int` |
| `ob-watch` | `crates/ob-watch/src/digest.rs:14` | `MAX_FAILING` | `4` | `failing checks listed in digest` | `user` | `low` | `configurable` | `watch.digest.max-failing` | `int; differs from facts.rs MAX_FAILING 10` |
| `ob-watch` | `crates/ob-watch/src/digest.rs:15` | `MAX_FILES` | `8` | `files listed in digest` | `user` | `low` | `configurable` | `watch.digest.max-files` | `int` |
| `ob-watch` | `crates/ob-watch/src/digest.rs:16` | `SNIPPET_CHARS` | `100` | `comment snippet length` | `user` | `low` | `configurable` | `watch.digest.snippet-chars` | `int` |
| `ob-watch` | `crates/ob-watch/src/digest.rs:17` | `NAME_CHARS` | `60` | `name truncation` | `user` | `low` | `configurable` | `watch.digest.name-chars` | `int` |
| `ob-watch` | `crates/ob-watch/src/facts.rs:11` | `MAX_FAILING` | `10` | `failing checks kept in facts` | `user` | `low` | `configurable` | `watch.facts.max-failing` | `int` |
| `ob-watch` | `crates/ob-watch/src/facts.rs:136` | `FAILED_CONCLUSIONS` | `4 GitHub conclusions` | `which check conclusions count as failed` | `nobody` | `med` | `keep` |  | `protocol: GitHub API enum` |
| `ob-watch` | `crates/ob-watch/src/facts.rs:138` | `FAILED_STATES` | `FAILURE,ERROR` | `failed status states` | `nobody` | `med` | `keep` |  | `protocol: GitHub API enum` |
| `ob-watch` | `crates/ob-watch/src/mainred.rs:12-14` | `BEFORE_OWNER/BEFORE_NAME/AFTER_NAME` | `GraphQL query fragments` | `default-branch rollup query (first:100 contexts)` | `nobody` | `med` | `keep` |  | `protocol: GraphQL; first:100 is an API invariant` |
| `ob-watch` | `crates/ob-watch/src/trigger.rs:11` | `WATCH_MARKER` | `overbridge watch:` | `prefix identifying watch-typed messages` | `nobody` | `high` | `keep` |  | `protocol: matched by guard/TS` |
| `ob-watch` | `crates/ob-watch/src/trigger.rs:14` | `PUSH_AND_STOP` | `Then push and stop.` | `trailer text appended to triggers` | `user` | `low` | `configurable` | `watch.messages[]` | `list of {kind, text}; also nudge.rs TAIL text; low priority` |
| `ob-watch` | `crates/ob-watch/src/trigger.rs:53` | `OPEN_GATE` | `TriggerGate default` | `which events trigger an agent` | `user` | `med` | `configurable` | `watch.triggers[]` | `list of {event, enabled}` |
| `ob-watch` | `crates/ob-watch/src/blocker.rs:134` | `github.com prefix` | `https://github.com/` | `PR URL parsing base` | `nobody` | `med` | `keep` |  | `protocol; GHES would need a hosts list later (watch.hosts[])` |
| `ob-checkq` | `crates/ob-checkq/src/timeout.rs:128-129` | `default timeout/heavy timeout` | `300s / 900s` | `per-command run timeout (normal, heavy)` | `user` | `med` | `configurable` | `checkq.timeout-seconds / heavy-timeout-seconds` | `new keys under existing check-queue block (not in example today)` |
| `ob-checkq` | `crates/ob-checkq/src/watch.rs:6-8` | `GAVE_UP/TIMED_OUT/STALLED` | `75 / 124 / 137` | `exit codes` | `nobody` | `high` | `keep` |  | `protocol: exit-code contract read by agents` |
| `ob-checkq` | `crates/ob-checkq/src/watch.rs:68` | `MAX_SAMPLE_MS` | `15s` | `longest CPU sample interval counted for stall` | `dev` | `low` | `configurable` | `checkq.stall-max-sample` | `duration` |
| `ob-checkq` | `crates/ob-checkq/src/watch.rs:133` | `BASH_TOOL_TIMEOUT_SECONDS` | `600` | `agent Bash tool call limit used to cut wait` | `user` | `med` | `configurable` | `checkq.agent-call-limit` | `duration; Claude-side limit can change` |
| `ob-checkq` | `crates/ob-checkq/src/watch.rs:134` | `GIVE_UP_MARGIN_SECONDS` | `30` | `margin kept under the Bash limit` | `user` | `low` | `configurable` | `checkq.agent-call-margin` | `duration` |
| `ob-checkq` | `crates/ob-checkq/src/watch.rs:146` | `KILL_GRACE_ENV` | `OVERBRIDGE_CHECK_KILL_GRACE_MS` | `env override of kill grace` | `dev` | `low` | `configurable` | `checkq.kill-grace` | `env scheme OVERBRIDGE_CHECKQ_KILL_GRACE; do not keep the old name unless it is current API` |
| `ob-checkq` | `crates/ob-checkq/src/estimate.rs:17` | `KEPT_RUNS` | `20` | `run history kept per command for estimates` | `user` | `low` | `configurable` | `checkq.history.kept-runs` | `int` |
| `ob-checkq` | `crates/ob-checkq/src/estimate.rs:20` | `REDACTED_MAX_CHARS` | `500` | `command text cap in records` | `dev` | `low` | `keep` |  | `security-boundary: redaction cap; duplicate in ob-check record.rs:23` |
| `ob-checkq` | `crates/ob-checkq/src/gate.rs:42` | `LOAD_SETTLE_MS` | `60s` | `load-average settle window` | `operator` | `low` | `configurable` | `checkq.load-settle` | `duration` |
| `ob-checkq` | `crates/ob-checkq/src/gate.rs:45` | `SKIP_MIN_RUNS` | `3` | `passing runs needed before skip-queue applies` | `user` | `low` | `configurable` | `checkq.skip-min-runs` | `int` |
| `ob-checkq` | `crates/ob-checkq/src/pass.rs:20` | `KEPT_PASSES` | `500` | `pass records kept (result cache)` | `operator` | `low` | `configurable` | `checkq.cache.kept-passes` | `int` |
| `ob-checkq` | `crates/ob-checkq/src/pass.rs:23` | `FAILURE_MAX_AGE_MS` | `10 min` | `how long a cached failure is replayed` | `user` | `med` | `configurable` | `checkq.cache.failure-max-age` | `duration` |
| `ob-checkq` | `crates/ob-checkq/src/pass.rs:26` | `TEST_FAILURE_MAX_AGE_MS` | `2 min` | `cached test failure replay window` | `user` | `med` | `configurable` | `checkq.cache.test-failure-max-age` | `duration` |
| `ob-checkq` | `crates/ob-checkq/src/pass.rs:29-30` | `TAIL_LINES/TAIL_CHARS` | `40 / 4000` | `output tail stored with a pass` | `user` | `low` | `configurable` | `checkq.output.tail-lines / tail-chars` | `duplicate of run.rs:21,23 and ob-check flow_view DEFAULT_TAIL` |
| `ob-checkq` | `crates/ob-checkq/src/pass.rs:276` | `NETWORK_FAILURE` | `regex ECONNREFUSED\|...\|TLS handshake timeout` | `failures that are never cached (network flake)` | `user` | `med` | `configurable` | `checkq.cache.uncacheable-patterns[]` | `list of {regex}` |
| `ob-checkq` | `crates/ob-checkq/src/pass.rs:271` | `cacheable_exit` | `exit code predicate` | `which exit codes cache` | `nobody` | `med` | `keep` |  | `invariant: 75/124/137 never cached` |
| `ob-checkq` | `crates/ob-checkq/src/ticket.rs:72` | `CLASS_SPAN_MS` | `1e14` | `priority class weight spacing in queue order` | `nobody` | `high` | `keep` |  | `invariant: ordering math` |
| `ob-checkq` | `crates/ob-checkq/src/ticket.rs:80` | `OVERRIDES_FILE` | `order.state` | `queue override file name` | `nobody` | `low` | `keep` |  | `format: on-disk layout` |
| `ob-checkq` | `crates/ob-checkq/src/num.rs:4-6` | `MANTISSA_BITS/EXPONENT_BIAS/TWO_POW_32` | `52/1023/2^32` | `f64 bit math` | `nobody` | `low` | `keep` |  | `invariant` |
| `ob-checkq` | `crates/ob-checkq/src/command.rs:9` | `SHELLS` | `sh,bash,zsh,dash` | `shells whose -c payload is unwrapped` | `user` | `low` | `configurable` | `checkq.command.shells` | `list; unify with obd pressure.rs SHELLS` |
| `ob-checkq` | `crates/ob-checkq/src/command.rs:11` | `VALUE_OPTIONS` | `-o,+o,-O,+O` | `shell options that take a value` | `nobody` | `low` | `keep` |  | `invariant: shell grammar` |
| `ob-checkq` | `crates/ob-checkq/src/command.rs:614` | `BIN` | `node_modules/.bin` | `default bin-dirs` | `user` | `low` | `configurable` | `checkq.bin-dirs` | `already configurable (default)` |
| `ob-checkq` | `crates/ob-checkq/src/scope.rs:46` | `TEST_TARGETS` | `test,test:unit` | `package scripts treated as tests` | `user` | `med` | `configurable` | `checkq.scope.test-targets[]` | `list of {script}` |
| `ob-checkq` | `crates/ob-checkq/src/scope.rs:47` | `TEST_RUNNERS` | `vitest,jest` | `test runners recognised for scoped runs` | `user` | `med` | `configurable` | `checkq.scope.test-runners[]` | `list of {runner, value-flags, spec-pattern}; adding pytest/nextest needs this` |
| `ob-checkq` | `crates/ob-checkq/src/scope.rs:49` | `TEST_VALUE_FLAGS` | `17 flags that take values` | `flags skipped when finding spec paths` | `user` | `low` | `configurable` | `checkq.scope.test-runners[].value-flags` | `nest under runner entry` |
| `ob-checkq` | `crates/ob-checkq/src/scope.rs:69-91` | `SKIP_CACHE/SPEC_FILE/SCOPED_TEST_FLAG/GLOB_*/PROJECTS_FLAG/TARGETS_FLAG` | `regexes e.g. \.(?:spec\|test)\.[cm]?[jt]sx?$` | `spec-file and flag detection` | `user` | `med` | `configurable` | `checkq.scope.spec-patterns[]` | `list of {regex}; the glob/slash regexes keep (invariant)` |
| `ob-checkq` | `crates/ob-checkq/src/scope.rs:424` | `CAP` | `5` | `cap on scoped spec paths` | `user` | `low` | `configurable` | `checkq.scope.max-specs` | `int` |
| `ob-checkq` | `crates/ob-checkq/src/run.rs:21,23` | `TAIL_LINES/TAIL_CHARS` | `40 / 4000` | `tail shown to agent` | `user` | `low` | `configurable` | `checkq.output.tail-lines / tail-chars` | `duplicate of pass.rs` |
| `ob-checkq` | `crates/ob-checkq/src/run.rs:24` | `BUFFER_CHARS` | `TAIL_CHARS*4` | `output buffer` | `dev` | `low` | `keep` |  | `derived` |
| `ob-checkq` | `crates/ob-checkq/src/run.rs:26` | `TEE_SETTLE_MS` | `2s` | `wait for output tee to flush after exit` | `dev` | `low` | `keep` |  | `invariant: race guard` |
| `ob-checkq` | `crates/ob-checkq/src/run.rs:28` | `KILL_WAIT_MS` | `2s` | `wait after kill before force` | `operator` | `low` | `configurable` | `checkq.kill-wait` | `duration` |
| `ob-checkq` | `crates/ob-checkq/src/run.rs:29-30` | `TICK_MS/POLL_MS` | `20 / 10` | `loop tick and poll` | `dev` | `low` | `keep` |  | `invariant: loop granularity` |
| `ob-checkq` | `crates/ob-checkq/src/run.rs:31` | `PS_TIMEOUT_MS` | `5s` | `limit for ps child` | `operator` | `low` | `configurable` | `timeouts.query-seconds` | `existing timeouts family; fold` |
| `ob-checkq` | `crates/ob-checkq/src/run.rs:337` | `KEEP_BYTES` | `4,000,000` | `run log kept per check` | `operator` | `low` | `configurable` | `checkq.output.keep-size` | `size type` |
| `ob-checkq` | `TS+Rust defaults` | `max-load-percent 300, max-cpu-percent 75, stall-seconds 60, wait-seconds 900, skip-queue-seconds 10, reuse-ref-checks true, bin-dirs` | `existing check-queue.* keys` | `queue gating` | `user` | `med` | `configurable` | `checkq.*` | `already configurable; defaults live in TS, Rust and schema: one compiled default` |
| `ob-check` | `crates/ob-check/src/flow_heavy.rs:6` | `HEAVY_SCRIPTS` | `10 script names (build,test,...,tsc)` | `package scripts treated as heavy` | `user` | `med` | `configurable` | `check.heavy.scripts[]` | `list; mirrors guard.require-check-scripts default` |
| `ob-check` | `crates/ob-check/src/flow_heavy.rs:19` | `HEAVY_PROGRAMS` | `list of build tools` | `programs treated heavy` | `user` | `med` | `configurable` | `obd.heavy.programs` | `one shared list; see obd reclaim.rs` |
| `ob-check` | `crates/ob-check/src/flow_heavy.rs:41` | `LIGHT_NX` | `nx subcommands that are light` | `nx targets not heavy` | `user` | `low` | `configurable` | `check.heavy.light[]` | `list of {program, args}` |
| `ob-check` | `crates/ob-check/src/flow_view.rs:6` | `DEFAULT_TAIL` | `40` | `default --tail lines` | `user` | `low` | `configurable` | `checkq.output.tail-lines` | `duplicate` |
| `ob-check` | `crates/ob-check/src/flow/mod.rs:62-67` | `HELD_ENV/CAPTURE_ENV/HOLD_ENV` | `OVERBRIDGE_CHECK_HELD/_CAPTURE/_HOLD` | `internal env handshake with child` | `nobody` | `med` | `keep` |  | `protocol: env contract` |
| `ob-check` | `crates/ob-check/src/flow/mod.rs:69` | `GAVE_UP` | `75` | `exit code` | `nobody` | `high` | `keep` |  | `protocol; duplicate of ob-checkq watch.rs:6: unify` |
| `ob-check` | `crates/ob-check/src/flow/mod.rs:71` | `SLICE_MS` | `20` | `wait slice` | `dev` | `low` | `keep` |  | `invariant` |
| `ob-check` | `crates/ob-check/src/args.rs:42,54,56,267` | `USAGE/BOOLEANS/STRINGS/SHELL_USAGE` | `CLI grammar` | `arg parsing` | `nobody` | `med` | `keep` |  | `protocol: CLI surface` |
| `ob-check` | `crates/ob-check/src/args.rs:388,757,826` | `OBJECT_PROTOTYPE/SESSION_VARS/SHELL_WORDS` | `JS-compat lists / PWD,OLDPWD,SHLVL,_ / shell words` | `arg and env normalization` | `nobody` | `low` | `keep` |  | `invariant: TS parity` |
| `ob-check` | `crates/ob-check/src/record.rs:20` | `MAX_FILE_BYTES` | `4 MiB` | `check history file cap` | `operator` | `low` | `configurable` | `check.history.max-size` | `size type` |
| `ob-check` | `crates/ob-check/src/record.rs:23` | `REDACTED_MAX_CHARS` | `500` | `command redaction cap` | `dev` | `low` | `keep` |  | `security-boundary` |
| `ob-check` | `crates/ob-check/src/record.rs:25-34` | `SECRET_FLAG/VALUE/REDACTIONS` | `regex token\|secret\|passw\|key\|auth\|cred` | `what gets redacted from recorded commands` | `user` | `high` | `configurable` | `check.redact.patterns[]` | `list of {regex}; additive only (cannot remove built-ins): security` |
| `ob-check` | `crates/ob-check/src/record.rs:113` | `PROGRAM_PATTERNS` | `6 (pattern,label) pairs` | `classifies command program for history` | `user` | `low` | `configurable` | `check.classify.programs[]` | `list of {regex, label}` |
| `ob-check` | `crates/ob-check/src/record.rs:130-150` | `TASK_RUNNERS/PACKAGE_MANAGERS/VALUE_FLAGS/EXEC_WORDS` | `just,make,task,nx,turbo,mise / bun,npm,pnpm,yarn / run,x,exec,dlx` | `command classification vocabulary` | `user` | `med` | `configurable` | `check.classify.task-runners[] / package-managers[]` | `lists; adding uv/cargo/gradle needs no code` |
| `ob-check` | `crates/ob-check/src/record.rs:152` | `CLASS_PATTERNS` | `regex (class,regex) pairs` | `maps command to class (lint/test/build...)` | `user` | `med` | `configurable` | `check.classify.classes[]` | `list of {class, regex}` |
| `ob-check` | `crates/ob-check/src/record.rs:279,422` | `ALL / RECORD_ORDER` | `8 classes; 15 field names` | `class enum and record field order` | `nobody` | `high` | `keep` |  | `format-version: on-disk record order` |
| `ob-check` | `crates/ob-check/src/flow_git.rs:14` | `GIT_TIMEOUT_MS` | `10s` | `git call limit` | `operator` | `low` | `configurable` | `timeouts.git-seconds` | `already configurable key; wire it` |
| `ob-check` | `crates/ob-check/src/flow_git.rs:16` | `GIT_QUERY_TIMEOUT_MS` | `30s` | `git query limit (diff, ls-files)` | `operator` | `low` | `configurable` | `timeouts.query-seconds` | `existing family; wire it` |
| `ob-check` | `crates/ob-check/src/flow_git.rs:18` | `LS_FILES_MAX_BYTES` | `256 MiB` | `ls-files output cap` | `dev` | `low` | `keep` |  | `security-boundary: memory cap` |
| `ob-check` | `crates/ob-check/src/queue.rs:20` | `TURN_POLL_MS` | `1s` | `poll for turn in queue` | `operator` | `low` | `configurable` | `checkq.turn-poll` | `duration` |
| `ob-check` | `crates/ob-check/src/queue.rs:23` | `MIN_CPU_WINDOW_MS` | `500ms` | `min window for CPU measurement` | `dev` | `low` | `keep` |  | `invariant: measurement validity` |
| `ob-check` | `crates/ob-check/src/queue.rs:26` | `MS_PER_TICK` | `10` | `clock tick (100 Hz) for /proc CPU` | `nobody` | `med` | `keep` |  | `invariant: Linux USER_HZ` |
| `ob-check` | `crates/ob-check/examples/queue_bench.rs:14-15` | `RUNS/ACCEPTANCE_MS` | `200 / 5.0` | `bench` | `nobody` | `low` | `keep` |  | `bench-only` |
| `ob-job` | `crates/ob-job/src/lib.rs:15` | `JOB_HISTORY_MAX_BYTES` | `1 MiB` | `job history file cap (server.jsonl)` | `operator` | `low` | `configurable` | `obd.job-history.max-size` | `size type` |
| `ob-job` | `crates/ob-job/src/lib.rs:20` | `job-history/server.jsonl` | `file name` | `history location under meta` | `nobody` | `low` | `keep` |  | `format: on-disk layout` |
| `ob-cache` | `crates/ob-cache/src/cache.rs:84` | `Opts::new(ttl_ms, stale_ms)` | `caller-supplied` | `cache TTL/stale supplied by callers` | `user` | `low` | `keep` |  | `no constants here; callers own values (see obd worklist_run TTL_MS/STALE_MS)` |
| `ob-cache` | `crates/ob-cache/examples/bench.rs:12` | `RUNS` | `200_000` | `bench` | `nobody` | `low` | `keep` |  | `bench-only` |
| `ob-sweep` | `crates/ob-sweep/src/reaper.rs:8` | `GIT_RECHECK_MS` | `10s` | `git state recheck memo` | `operator` | `low` | `configurable` | `sweep.git-recheck` | `duration` |
| `ob-sweep` | `crates/ob-sweep/src/sweep.rs:14` | `MERGE_SWEEP_MS` | `60s` | `how often merged PRs are swept` | `operator` | `med` | `configurable` | `sweep.merge-interval` | `duration` |
| `ob-sweep` | `crates/ob-sweep/src/sweep.rs:17` | `REMOVE_RETRY_MS` | `30 min` | `retry delay after workspace remove fails` | `operator` | `low` | `configurable` | `sweep.remove-retry` | `duration` |
| `ob-sweep` | `crates/ob-sweep/src/sweep.rs:18` | `REMOVE_RETRY_MAX_MS` | `24 h` | `retry backoff ceiling` | `operator` | `low` | `configurable` | `sweep.remove-retry-max` | `duration` |
| `ob-sweep` | `crates/ob-sweep/src/common.rs:8` | `REMOVING_GRACE_MS` | `30s` | `removal-mark grace` | `operator` | `low` | `configurable` | `obd.removing-grace` | `duplicate; one shared key` |
| `ob-sweep` | `crates/ob-sweep/src/common.rs:11` | `ORCHESTRATION_TABS` | `@root,@work,@prs,@requests,@local-review,... (7)` | `tabs never swept or treated as workspaces` | `nobody` | `med` | `keep` |  | `arch: mirrors src/orchestration.ts` |
| `ob-sweep` | `crates/ob-sweep/src/review.rs:13` | `REVIEW_ROWS_MAX_AGE_MS` | `15 min` | `review rows cache max age` | `operator` | `low` | `configurable` | `sweep.review-rows-max-age` | `duration` |
| `ob-sweep` | `crates/ob-sweep/src/review.rs:593` | `review_prompt text` | `Review environment for <url>. ... mob-review in hold mode` | `prompt sent to review-env agent` | `user` | `med` | `configurable` | `sweep.review-prompt` | `template string; check the review-env block for an existing prompt key first` |
| `ob-guard` | `src/config.rs:41` | `gh_window_ms` | `120000 (ghBulk.windowSeconds 120)` | `window for repeated gh read nudge` | `user` | `low` | `configurable` | `guard.gh-bulk.window` | `already configurable` |
| `ob-guard` | `src/config.rs:33` | `check_wake` | `true (checkWake.enabled)` | `check wake feature gate` | `user` | `low` | `configurable` | `guard.check-wake.enabled` | `already configurable` |
| `ob-guard` | `src/config.rs:35` | `gh_nudge` | `false (ghBulk.nudge)` | `gh bulk nudge gate` | `user` | `low` | `configurable` | `guard.gh-bulk.nudge` | `already configurable` |
| `ob-guard` | `src/config.rs:37` | `native / native_allow` | `nudge, [status] (nativeTools)` | `native-tool mode and allow list` | `user` | `med` | `configurable` | `guard.native.mode / guard.native.allow` | `already configurable` |
| `ob-guard` | `src/config.rs:43` | `local_review` | `true (watch.localReview)` | `local review gate` | `user` | `low` | `configurable` | `guard.local-review` | `already configurable` |
| `ob-guard` | `src/config.rs:24-27` | `read_paths, deny, require_check, require_check_scripts` | `lists, empty default` | `extra readable paths, deny regex rules, required checks` | `user` | `med` | `configurable` | `guard.deny: [{regex,flags,reason}]` | `already configurable` |
| `ob-guard` | `src/config.rs:58` | `MS_SLACK` | `0.002` | `float tolerance comparing cached config mtime` | `nobody` | `high` | `keep` |  | `invariant: cache key fidelity` |
| `ob-guard` | `src/decide.rs:71-73` | `meta dir / config file names` | `.overbridge, config.yml` | `state dir and root config file name` | `nobody` | `high` | `keep` |  | `invariant: shared layout with TS and ob-config` |
| `ob-guard` | `src/decide.rs:79` | `OVERBRIDGE_NO_GUARD_CACHE` | `env var` | `disables guard config cache` | `dev` | `low` | `keep` |  | `env switch, debug only` |
| `ob-guard` | `src/decide.rs:82-83; scope.rs:26; ship_ask.rs:99` | `OVERBRIDGE_TAB / OVERBRIDGE_NAME / OVERBRIDGE_ROOT` | `env var names` | `who the agent is, root` | `nobody` | `high` | `keep` |  | `protocol: set by launcher` |
| `ob-guard` | `src/scope.rs:48` | `state.json` | `file name` | `workspace state file` | `nobody` | `high` | `keep` |  | `protocol: shared with TS` |
| `ob-guard` | `src/tools.rs:99` | `WRITE_TOOLS` | `Write Edit MultiEdit NotebookEdit` | `tools treated as writes` | `operator` | `med` | `configurable` | `guard.tools: [{name, kind: write\|read\|ask\|bash, path-keys}]` | `new Claude tools need no code change` |
| `ob-guard` | `src/tools.rs:100` | `READ_TOOLS` | `Read Glob Grep LS` | `tools treated as reads` | `operator` | `med` | `configurable` | `guard.tools (kind: read)` | `same list-of-objects as write tools` |
| `ob-guard` | `src/tools.rs:101` | `PATH_KEYS` | `file_path path notebook_path` | `tool input keys that carry a path` | `operator` | `med` | `configurable` | `guard.tools[].path-keys` |  |
| `ob-guard` | `src/tools.rs:104-107` | `UNREADABLE_TOOL/ASK_TOOL/BASH_TOOL/GLOB_TOOL` | `AgyUnreadable AskUserQuestion Bash Glob` | `tool names with special handling` | `nobody` | `med` | `keep` |  | `protocol: host tool names` |
| `ob-guard` | `src/tools.rs:109; orchestrator.rs:19,22` | `PROPOSE_CALL / START_HINT / PROPOSE_HINT` | `message text` | `agent-facing guidance wording` | `dev` | `low` | `keep` |  | `prose; tied to tool names, no tuning value` |
| `ob-guard` | `src/tools.rs:123,143` | `config.yml, .overbridge/tmp/<ws>` | `paths` | `protected root config and per-ws tmp area` | `nobody` | `high` | `keep` |  | `security-boundary` |
| `ob-guard` | `src/orchestrator.rs:42` | `ALLOWED_TOOLS` | `22 tools: Read Glob Grep LS LSP WebFetch WebSearch ToolSearch AskUserQuestion TodoWrite Agent Task Skill EnterPlanMode ExitPlanMode BashOutput REPL Poll ListAgents SendMessage ListMcpResourcesTool ReadMcpResourceTool` | `tools the orchestrator tab may call` | `operator` | `med` | `configurable` | `guard.orchestrator.allowed-tools: [name]` | `additive list; defaults compiled in` |
| `ob-guard` | `src/orchestrator.rs:67` | `MCP_READ` | `^mcp__.+__(get\|search\|list\|read\|fetch\|view\|lookup\|query\|find)...` | `which MCP tools count as read-only for orchestrator` | `operator` | `med` | `configurable` | `guard.orchestrator.mcp-read-verbs: [verb]` | `list of verbs instead of one regex` |
| `ob-guard` | `src/orchestrator.rs:107` | `GIT_READ` | `21 subcommands: status log show diff rev-parse ls-files ls-remote blame describe shortlog cat-file merge-base grep fetch branch tag remote stash worktree config reflog` | `git subcommands the orchestrator may run` | `operator` | `med` | `configurable` | `guard.orchestrator.git-read: [sub]` |  |
| `ob-guard` | `src/orchestrator.rs:135-` | `gh_read groups` | `pr {list view diff checks status}, issue {list view status}, ...` | `gh read-only groups and subcommands for orchestrator` | `operator` | `med` | `configurable` | `guard.orchestrator.gh-read: [{group, subs}]` | `map group to subs, no key per group` |
| `ob-guard` | `src/orchestrator.rs:73-85` | `SAFE_REDIRECT/ASSIGN/GIT_BRANCH_WRITE/GIT_ALONE/METHOD_EQ/API_BODY` | `regexes` | `shell parsing for orchestrator checks` | `nobody` | `high` | `keep` |  | `invariant: parser grammar` |
| `ob-guard` | `src/orchestrator.rs:178-185` | `Unicode whitespace set` | `U+1680 U+2028.. U+3000` | `JS-parity whitespace` | `nobody` | `high` | `keep` |  | `protocol: JS parity` |
| `ob-guard` | `src/rm_allow.rs:18` | `RM_TOOL` | `mcp__overbridge__rm` | `tool allowed to rm a workspace` | `nobody` | `high` | `keep` |  | `security-boundary` |
| `ob-guard` | `src/rm_allow.rs:20` | `NAME` | `^[A-Za-z0-9][A-Za-z0-9._-]*$` | `valid workspace name` | `nobody` | `high` | `keep` |  | `security-boundary: name validation` |
| `ob-guard` | `src/rules.rs:43` | `REVIEW_BLOCK` | `message text` | `refusal wording in review environment` | `dev` | `low` | `keep` |  | `prose` |
| `ob-guard` | `src/rules.rs:46-104` | `BASH_RULES` | `~17 (regex, reason) pairs: branch-switch commands, PR-checkout via gh, gh poll loops, gh stack allow list, worktree, watch wake, review post, guard apply, admin, request approve, ws admin cmds, relaunch` | `which shell commands are refused in a workspace and why` | `operator` | `high` | `configurable` | `guard.rules: [{id, regex, flags, reason, enabled}]` | `merge with guard.deny; default rules compiled in with ids so they can be disabled` |
| `ob-guard` | `src/rules.rs:96` | `gh stack allow list` | `init add up down top bottom push submit rebase sync view` | `permitted gh stack subcommands` | `operator` | `med` | `configurable` | `guard.gh-stack.allowed: [sub]` |  |
| `ob-guard` | `src/rules.rs:108` | `AGENTS_MANAGED` | `workspace .agents config is managed by overbridge` | `message` | `dev` | `low` | `keep` |  | `prose` |
| `ob-guard` | `src/rules.rs:111` | `AGY_BASH_RULES` | `regex list` | `refusals for the agy agent` | `operator` | `med` | `configurable` | `guard.rules (agent: agy)` | `same rule list, agent field` |
| `ob-guard` | `src/rules.rs:134` | `GH_WRITES` | `regex list of gh write commands` | `review environment write block` | `operator` | `high` | `keep` |  | `security-boundary: nothing posted in review env` |
| `ob-guard` | `src/refusals.rs:12,130-133` | `CI_WAIT_REASON / CHECK_WAIT_REASON / CHECK_LOOP_REASON / LONG_SLEEP_REASON` | `message text` |  | `dev` | `low` | `keep` |  | `prose` |
| `ob-guard` | `src/refusals.rs:132` | `LONG_SLEEP_SECONDS` | `30.0` | `sleep length refused in a tool call` | `user` | `low` | `configurable` | `guard.refusals.long-sleep` | `duration 30s` |
| `ob-guard` | `src/refusals.rs:77` | `TITLE_MAX_UTF16` | `72` | `max PR title / commit subject length` | `user` | `low` | `configurable` | `guard.refusals.title-max` | `chars` |
| `ob-guard` | `src/refusals.rs:61-68` | `WRAPPER_REASON` | `text incl. --quiet / --tail 30 hints` |  | `dev` | `low` | `keep` |  | `prose` |
| `ob-guard` | `src/refusals.rs:155` | `CHECK_QUEUE_PATH` | `\.overbridge/(check-queue\|check-wake)` | `paths agents must not poll` | `nobody` | `med` | `keep` |  | `protocol: queue file names shared with TS` |
| `ob-guard` | `src/refusals.rs:156,175-176` | `DURATION units / 3600 / 86400` | `s m h d` | `sleep duration parsing` | `nobody` | `low` | `keep` |  | `invariant` |
| `ob-guard` | `src/shared_git.rs:13,40` | `SHARED_REBASE / VALUED` | `text; --namespace --super-prefix --config-env --attr-source` | `git global options taking a value` | `nobody` | `high` | `keep` |  | `invariant: git grammar` |
| `ob-guard` | `src/shared_git.rs:46` | `truthy` | `true merges interactive 1 yes on` | `git config truthy values` | `nobody` | `low` | `keep` |  | `invariant: git semantic` |
| `ob-guard` | `src/ship_ask.rs:14` | `SHIP_ASK_REASON` | `message text` |  | `dev` | `low` | `keep` |  | `prose` |
| `ob-guard` | `src/ship_ask.rs:16` | `SHIP_WORDS` | `regex of ship/push/PR ask phrases` | `what counts as asking whether to ship` | `operator` | `med` | `configurable` | `guard.ship-ask.words: [phrase]` | `list of phrases compiled to regex` |
| `ob-guard` | `src/suggest.rs:10-21` | `BUILD_TARGET GRAPH_FLAG PROJECTS_FLAG TARGETS_FLAG TARGET_FLAG BASE_FLAG ASSIGNMENT` | `regexes` | `flag parsing for check suggestions (nx/turbo/gradle style)` | `nobody` | `med` | `keep` |  | `invariant: argv grammar` |
| `ob-guard` | `src/bash.rs:25-30` | `PATH_TOKEN HOME_VAR OTHER_WS SEPARATOR GH_READ` | `regexes` | `shell scanning` | `nobody` | `high` | `keep` |  | `invariant: parser grammar; GH_READ is a candidate for guard.gh-read list but couples to orchestrator gh_read` |
| `ob-guard` | `src/paths.rs:7` | `UNRESOLVABLE` | `/dev/null/unresolvable` | `sentinel path` | `nobody` | `high` | `keep` |  | `invariant: sentinel never exists` |
| `ob-guard` | `src/native.rs:11` | `TABLE` | `include_str proto/native-tools.json` | `native tools table (tool to overbridge command mapping)` | `dev` | `med` | `keep` |  | `format: shared proto with TS; user extension via guard.native.allow` |
| `ob-guard` | `src/gh_nudge.rs:23-57` | `READ SEARCH LOOP SKIP_FLAGS STATE_FIELDS FOR_LIST SEQ SUBST RANGE URL_NUMBER QUOTED_SEARCH SEARCH_FLAGS` | `regexes` | `what gh reads count toward the bulk nudge` | `nobody` | `med` | `keep` |  | `invariant: parser grammar` |
| `ob-guard` | `src/gh_nudge.rs:152` | `loop number cap` | `200` | `max numbers expanded from seq/range in a loop` | `dev` | `low` | `configurable` | `guard.gh-bulk.max-loop-items` |  |
| `ob-guard` | `src/gh_nudge.rs:460` | `per-item repeat` | `2 reads` | `reads before nudge fires (rs.len() >= 2)` | `user` | `low` | `configurable` | `guard.gh-bulk.min-reads` |  |
| `ob-guard` | `src/gh_nudge.rs:437` | `WHY` | `message text` |  | `dev` | `low` | `keep` |  | `prose` |
| `ob-guard` | `src/gh_nudge.rs (decide.rs:142)` | `nudge expiry window` | `2x window (80000 / 150000 edges in tests)` | `how long a nudge is remembered` | `user` | `low` | `configurable` | `guard.gh-bulk.nudge-ttl` | `derived from window; see tests lines 739-742` |
| `ob-hook` | `src/env.rs:8` | `TS_CLI_VAR` | `OVERBRIDGE_TS` | `env var naming TS CLI` | `nobody` | `med` | `keep` |  | `protocol: env var contract` |
| `ob-hook` | `src/env.rs:11` | `DEFAULT_TS_CLI` | `overbridge` | `TS CLI program` | `operator` | `low` | `configurable` | `hook.ts-cli: [program, args]` | `env OVERBRIDGE_TS stays as override` |
| `ob-hook` | `src/env.rs:27-35` | `Nudge switches` | `OVERBRIDGE_NO_READ_NUDGE, _NO_CD_NUDGE, _NO_REPL_CHAIN_NUDGE, _NO_MISSING_HINT` | `per-nudge off switches` | `user` | `low` | `configurable` | `hook.nudges: [{name, enabled}]` | `map nudge name to enabled; env stays as override, OVERBRIDGE_HOOK_NUDGES` |
| `ob-hook` | `src/env.rs:75,82,91-101` | `OVERBRIDGE_ROOT/SELF/NAME/TAB/NO_HOOK_TIMING/BG_SESSION/NO_HUMAN_TEXT` | `env vars` | `root, identity, timing, bg session, human text` | `nobody` | `med` | `keep` |  | `protocol; hook.timing and hook.human-text could mirror, low value` |
| `ob-hook` | `src/env.rs:75` | `default root` | `~/workspaces` | `workspaces root default` | `operator` | `med` | `keep` |  | `invariant: owned by ob-config root; not a hook tunable` |
| `ob-hook` | `src/main.rs:130` | `GUARD_DEADLINE` | `20s` | `guard gives up and lets call run unchecked` | `operator` | `high` | `configurable` | `hook.guard.deadline` | `must stay below host hook timeout; validate` |
| `ob-hook` | `src/main.rs:110` | `spawn timeout` | `800ms` | `timeout of a spawned helper` | `dev` | `low` | `configurable` | `hook.helper-timeout` |  |
| `ob-hook` | `src/agent_gate.rs:56-62` | `agentGate defaults` | `enabled true, maxRunning 6, maxCpuPercent 85.0, waitSeconds 600` | `subagent concurrency gate` | `user` | `low` | `configurable` | `hook.agent-gate.{enabled,max-running,max-cpu-percent,wait}` | `already configurable (agentGate block); rename under hook section with legacy alias only if hard-cut allows` |
| `ob-hook` | `src/agent_gate.rs:18` | `RUNNING_MAX_MS` | `1h` | `subagent marker age counted as leaked` | `operator` | `low` | `configurable` | `hook.agent-gate.marker-max-age` |  |
| `ob-hook` | `src/agent_gate.rs:21` | `RESERVE_MS` | `15s` | `reservation of an allowed start until SubagentStart` | `dev` | `low` | `configurable` | `hook.agent-gate.reserve` |  |
| `ob-hook` | `src/agent_gate.rs:22` | `LOCK_STALE_MS` | `10s` | `stale lock age` | `dev` | `low` | `keep` |  | `invariant: lock protocol; share with ob-fs lock policy` |
| `ob-hook` | `src/agent_gate.rs:23` | `POLL_MS` | `2s` | `gate poll interval` | `dev` | `low` | `configurable` | `hook.agent-gate.poll` |  |
| `ob-hook` | `src/agent_gate.rs:26` | `WAIT_NOTICE_MS` | `3s` | `wait this long before telling the agent` | `dev` | `low` | `configurable` | `hook.agent-gate.wait-notice` |  |
| `ob-hook` | `src/cpu.rs:10` | `WINDOW` | `500ms` | `CPU sample window` | `dev` | `low` | `configurable` | `hook.agent-gate.cpu-window` |  |
| `ob-hook` | `src/cpu.rs:100` | `STAT` | `/proc/stat` | `CPU source` | `nobody` | `low` | `keep` |  | `protocol: kernel file` |
| `ob-hook` | `src/permission_gate.rs:42-52` | `request defaults` | `prompts false, promptTimeoutSeconds 300, maxPending 3, maxPerHour 20` | `permission prompt gate` | `user` | `low` | `configurable` | `request.prompts / request.prompt-timeout / request.max-pending / request.max-per-hour` | `already configurable (request block), duplicated defaults with ob-request-cmd` |
| `ob-hook` | `src/permission_gate.rs:17` | `SELF_PROMPTING` | `AskUserQuestion ExitPlanMode` | `tools that prompt themselves, skipped by the gate` | `operator` | `med` | `configurable` | `hook.permission-gate.skip-tools: [name]` |  |
| `ob-hook` | `src/permission_gate.rs:19` | `POLL_MS` | `500ms` | `poll for answer` | `dev` | `low` | `configurable` | `request.prompt-poll` |  |
| `ob-hook` | `src/permission_gate.rs:21-23` | `DECLINED/TIMEOUT/TOO_LONG` | `message text` |  | `dev` | `low` | `keep` |  | `prose` |
| `ob-hook` | `src/state.rs:56-58` | `stale_ms` | `busy 10min; empty/idle/done/waiting 24h; end never` | `how long a recorded state stays valid` | `operator` | `med` | `configurable` | `hook.state.stale: [{state, after}]` | `map by state name` |
| `ob-hook` | `src/state.rs:64` | `REWRITE_MS` | `2s` | `debounce state rewrite` | `dev` | `low` | `configurable` | `hook.state.rewrite-debounce` |  |
| `ob-hook` | `src/state.rs:67` | `SUBAGENT_MAX_MS` | `6h` | `subagent marker leak age` | `operator` | `low` | `configurable` | `hook.state.subagent-max-age` |  |
| `ob-hook` | `src/state.rs:70` | `BLOCKING` | `permission_prompt elicitation_dialog` | `notification types treated as waiting on user` | `nobody` | `med` | `keep` |  | `protocol: host notification types` |
| `ob-hook` | `src/state.rs:72-73` | `IDLE_MESSAGE / PERMISSION_TOOL` | `waiting for your input` | `notification text match` | `nobody` | `med` | `keep` |  | `protocol: host message text` |
| `ob-hook` | `src/refresh.rs:12` | `REFRESH_AFTER_MS` | `60s` | `top-panel cache age before refresh` | `user` | `low` | `configurable` | `hook.top-refresh.after` |  |
| `ob-hook` | `src/refresh.rs:15` | `REFRESH_LOCK_MS` | `30s` | `min gap between refreshes` | `user` | `low` | `configurable` | `hook.top-refresh.min-gap` |  |
| `ob-hook` | `src/repl_chain.rs:13,18` | `CHAIN_AT / CHAIN_ADVICE text` | `30 Bash calls` | `REPL chain nudge threshold` | `user` | `low` | `configurable` | `hook.repl-chain.threshold` | `advice text embeds 30: format from the value` |
| `ob-hook` | `src/repl_chain.rs:16` | `STALE_MS` | `10min` | `REPL chain stale age` | `dev` | `low` | `configurable` | `hook.repl-chain.stale` |  |
| `ob-hook` | `src/read_nudge.rs:15,18` | `DEFAULT_LINES / DEFAULT_CONTEXT` | `10 / 3` | `mirrors defaults of head/tail and grep -C` | `nobody` | `low` | `keep` |  | `invariant: tool defaults` |
| `ob-hook` | `src/read_nudge.rs:21` | `WINDOW_MS` | `5min` | `window for repeated-read nudge memory` | `user` | `low` | `configurable` | `hook.read-nudge.window` |  |
| `ob-hook` | `src/read_nudge.rs:24` | `VALUE_FLAGS` | `list of flags taking a value` | `parser` | `nobody` | `low` | `keep` |  | `invariant: CLI grammar` |
| `ob-hook` | `src/read_nudge.rs:43-49` | `ADVICE_ONLY / RG_WHY / WRAPPER_WHY / SLEEP_WHY` | `message text` |  | `dev` | `low` | `keep` |  | `prose` |
| `ob-hook` | `src/read_nudge.rs:52,415` | `MIN_SLEEP_UNITS` | `1.0` | `sleep length that triggers nudge` | `user` | `low` | `configurable` | `hook.read-nudge.min-sleep` |  |
| `ob-hook` | `src/read_nudge.rs:387` | `cap` | `20` | `max items listed in a nudge` | `dev` | `low` | `configurable` | `hook.read-nudge.max-listed` |  |
| `ob-hook` | `src/read_nudge.rs:55-85` | `~30 regexes` | `sed/cat/head/tail/gh api/gh run view/git status patterns` | `what read commands are recognised` | `nobody` | `med` | `keep` |  | `invariant: parser grammar` |
| `ob-hook` | `src/stop.rs:22,25` | `COMPACT_RESTART_REASON / ASK_TOOL_REASON` | `message text` | `stop-hook wording` | `dev` | `low` | `keep` |  | `prose` |
| `ob-hook` | `src/stop.rs:28` | `COMPACT_MARKER_MS` | `15min` | `compact marker lifetime` | `operator` | `low` | `configurable` | `hook.stop.compact-marker-ttl` |  |
| `ob-hook` | `src/stop.rs:31` | `ASK_TAIL_BYTES` | `256KiB` | `transcript tail scanned for a question` | `dev` | `low` | `configurable` | `hook.stop.ask-tail` | `size 256KiB` |
| `ob-hook` | `src/stop.rs:33` | `SHELLS` | `bash sh zsh dash fish nu` | `processes counted as background shells` | `operator` | `low` | `configurable` | `hook.stop.shells: [name]` |  |
| `ob-hook` | `src/stop.rs:62-80` | `FENCE INLINE BLANK_LINE QUESTION_END NOT_WAITING GO_AHEAD` | `regexes` | `what counts as a question or go-ahead wait in the last message` | `user` | `med` | `configurable` | `hook.stop.ask-phrases: [{kind, pattern}]` | `phrases are English only; list-of-objects lets teams add languages` |
| `ob-hook` | `src/stop.rs:223` | `PS_TIMEOUT` | `5s` | `ps call timeout` | `dev` | `low` | `configurable` | `hook.stop.ps-timeout` |  |
| `ob-hook` | `src/prompt.rs:18` | `WATCH_MARKER` | `overbridge watch:` | `prefix of watch-injected prompts` | `nobody` | `med` | `keep` |  | `protocol: shared with watch` |
| `ob-hook` | `src/prompt.rs:20-22` | `MAX_TEXT_CHARS / MAX_BYTES / KEEP_BYTES` | `8000 chars / 1MB / 500KB` | `prompt text recorded; history file cap and trim` | `operator` | `low` | `configurable` | `hook.history.prompt-max-chars / hook.history.max-bytes / hook.history.keep-bytes` |  |
| `ob-hook` | `src/history.rs:19` | `MAX_FILE_BYTES` | `4MiB` | `history file size cap` | `operator` | `low` | `configurable` | `hook.history.max-bytes` | `dup of ob-request-cmd history.rs:11; share ob-history section` |
| `ob-hook` | `src/history.rs:22` | `RECORDED` | `event name list` | `hook events recorded to history` | `operator` | `low` | `configurable` | `hook.history.events: [name]` |  |
| `ob-hook` | `src/history.rs:116-175` | `cut lengths` | `20, 80, 80` | `field truncation in history records` | `dev` | `low` | `keep` |  | `format: record schema` |
| `ob-hook` | `src/history.rs:360 (append_trim)` | `trim keeps` | `half the lines` | `trim policy` | `dev` | `low` | `keep` |  | `invariant` |
| `ob-hook` | `src/timing.rs:11` | `MAX_BYTES` | `1MiB` | `timing log size cap` | `operator` | `low` | `configurable` | `hook.timing.max-bytes` |  |
| `ob-hook` | `src/edits.rs:13,15` | `MAX_BYTES / TOOLS` | `1000000; Edit Write MultiEdit` | `file size read for edit accounting; edit tools` | `operator` | `low` | `configurable` | `hook.edits.max-bytes / hook.edits.tools` | `tools duplicates guard.tools` |
| `ob-hook` | `src/turn.rs:12,14` | `EDIT_TOOLS / KEYS` | `Edit Write MultiEdit NotebookEdit; turn keys` | `edit tools counted; file keys` | `nobody` | `low` | `keep` |  | `format: turn file; EDIT_TOOLS shares guard.tools` |
| `ob-hook` | `src/comments.rs:19-30` | `EXTENSIONS` | `slashes: ts tsx js ... proto; hash: sh bash py rb nix yml yaml toml tf ...; html: html htm xml md mdx svg; dashes: sql lua hs elm` | `which file extensions have which comment syntax for zero-comments detection` | `user` | `med` | `configurable` | `hook.comments.languages: [{lang, extensions, line, block}]` | `list of small objects; one entry per comment family` |
| `ob-hook` | `src/comments.rs:32-63` | `GENERATED_PATH / GENERATED_TEXT / LICENCE / DOCS_PATH / DIRECTIVE` | `regexes: node_modules dist vendor generated; lockfile names; licence headers; docs paths; lint directives` | `paths and comments exempt from the zero-comments nudge` | `user` | `med` | `configurable` | `hook.comments.exempt: [{kind: path\|text\|directive, pattern}]` |  |
| `ob-hook` | `src/comments.rs:67` | `HEADER_LINES` | `10` | `lines at top considered a licence header` | `user` | `low` | `configurable` | `hook.comments.header-lines` |  |
| `ob-hook` | `src/guard.rs:26` | `MAX_FILE_BYTES` | `4MiB` | `guard-denial log cap` | `operator` | `low` | `configurable` | `hook.history.max-bytes` | `shared` |
| `ob-hook` | `src/guard.rs:29` | `MAX_REASON_UTF16_UNITS` | `160` | `denial reason length recorded` | `dev` | `low` | `configurable` | `hook.guard.reason-max` |  |
| `ob-hook` | `src/guard.rs:39-46` | `LEAD EXACT PATH HASH NUMBER SPACES NON_WORD` | `regexes` | `denial normalisation for grouping` | `nobody` | `low` | `keep` |  | `invariant: grouping key format` |
| `ob-hook` | `src/guard.rs:128` | `READ_ONLY` | `Read Glob Grep WebFetch WebSearch TodoWrite` | `tools never logged as denied/blocked` | `operator` | `low` | `configurable` | `guard.tools (kind: read)` | `shared with guard.tools` |
| `ob-hook` | `src/denial.rs:12-22` | `GUARD USER CLASSIFIER_* PERMISSION` | `regexes of denial text` | `classifies denial source from host message` | `nobody` | `med` | `keep` |  | `protocol: host message text` |
| `ob-hook` | `src/agy.rs:16-84` | `UNREADABLE_TOOL SHELL_TOOL SCRIPT_TOOL WRITE_TOOLS READ_TOOLS NO_PATH_TOOLS + regexes` | `run_command run_workflow; 5 write, 6 read, 7 no-path tool names` | `agy agent tool name mapping` | `operator` | `med` | `configurable` | `guard.tools[].agent=agy` | `same tool table, agent field` |
| `ob-hook` | `src/agy.rs:19` | `AGENTS_MANAGED` | `text` | `dup of guard rules.rs:108` | `dev` | `low` | `delete` |  | `duplicate constant; import from ob-guard` |
| `ob-hook` | `src/agy.rs:16` | `UNREADABLE_TOOL` | `AgyUnreadable` | `dup of ob-guard tools.rs:104` | `dev` | `low` | `delete` |  | `duplicate constant; import from ob-guard` |
| `ob-hook` | `src/origin.rs:15` | `TRIES` | `3` | `retry count writing origin file` | `dev` | `low` | `configurable` | `hook.origin.retries` |  |
| `ob-hook` | `src/origin.rs:17` | `MESSAGE_MARKERS` | `<teammate-message <task-notification ...` | `markers of messages from other sessions` | `nobody` | `med` | `keep` |  | `protocol: host message tags` |
| `ob-hook` | `src/origin.rs:23-25` | `EXTERNAL_TOOL / EXTERNAL_BASH` | `regexes of external-effect tools and bash` | `what counts as taint` | `operator` | `med` | `configurable` | `hook.origin.external: [{kind, pattern}]` |  |
| `ob-hook` | `src/origin.rs:87` | `file mode` | `0o600` | `origin file permissions` | `nobody` | `high` | `keep` |  | `security-boundary` |
| `ob-hook` | `src/classify.rs:12` | `PASSIVE` | `list of passive programs` | `commands classified as passive (ls cat ...)` | `operator` | `low` | `configurable` | `hook.classify.passive: [name]` | `feeds Stats` |
| `ob-hook` | `src/classify.rs:17-54` | `INTERPRETERS SUBCOMMAND_PROGRAMS TASK_RUNNERS PACKAGE_MANAGERS VALUE_FLAGS EXEC_WORDS` | `python3 python node; just make task nx turbo mise; bun npm pnpm yarn; run x exec dlx` | `how history labels a command` | `operator` | `low` | `configurable` | `hook.classify.runners: [{name, kind}]` | `list of objects keyed by program` |
| `ob-hook` | `src/classify.rs:56-84` | `CLASS_PATTERNS` | `regex to class label (check/test/lint/build ...)` | `command classification for Stats` | `operator` | `low` | `configurable` | `hook.classify.classes: [{class, pattern}]` |  |
| `ob-hook` | `src/classify.rs:91-95` | `SUBCOMMAND PROGRAM_NAME ASSIGNMENT LABEL_STOP TASK_STOP` | `regexes` | `label extraction` | `nobody` | `low` | `keep` |  | `invariant` |
| `ob-hook` | `src/classify.rs:255` | `CHECK` | `regex` | `check command detection` | `operator` | `low` | `configurable` | `hook.classify.classes` | `same list` |
| `ob-hook` | `src/session.rs:16` | `CONTINUING_END_REASONS` | `clear resume` | `SessionEnd reasons that continue` | `nobody` | `med` | `keep` |  | `protocol: host reason strings` |
| `ob-hook` | `src/session.rs:71-75` | `utf16_prefix 80` | `80` | `agent id/type cut` | `nobody` | `low` | `keep` |  | `format` |
| `ob-hook` | `src/dispatch.rs:17` | `HANDLED` | `hook event names` | `events the hook handles` | `nobody` | `high` | `keep` |  | `protocol` |
| `ob-hook` | `src/missing_path.rs:80` | `MAX_LISTED_NAMES` | `8` | `names in a missing-path hint` | `user` | `low` | `configurable` | `hook.missing-path.max-listed` |  |
| `ob-hook` | `src/missing_path.rs:83` | `MAX_SCANNED` | `500` | `dir entries scanned for hint` | `user` | `low` | `configurable` | `hook.missing-path.max-scanned` |  |
| `ob-hook` | `src/missing_path.rs:86` | `MAX_TAIL_SEGMENTS` | `6` | `path tail segments tried` | `dev` | `low` | `configurable` | `hook.missing-path.max-tail-segments` |  |
| `ob-hook` | `src/missing_path.rs:307 / guard tools.rs:143` | `.overbridge/tmp/<ws> root` | `path` | `extra roots searched` | `nobody` | `med` | `keep` |  | `invariant: layout` |
| `ob-hook` | `src/tooling.rs:23` | `take(100)` | `100` | `items listed in a tooling summary` | `dev` | `low` | `configurable` | `hook.tooling.max-items` |  |
| `ob-hook` | `src/zero_comments.rs` | `zero-comments gate` | `mode flag` | `zero-comments mode gate (reads workspace mode)` | `user` | `low` | `keep` |  | `owned by ob-config workspace mode key, not a hook constant` |
| `ob-hook` | `src/redact.rs:8-26` | `VALUE ANSI CONTROL RULES` | `regexes: secret-like key names and token shapes` | `redaction of command text in history/Stats` | `operator` | `high` | `configurable` | `hook.redact.rules: [{pattern, replace}]` | `additive only; built-ins cannot be removed (security-boundary); same builder as ob-request-cmd redact` |
| `ob-hook` | `src/gh.rs:11-30` | `ITEM_WRITE API_WRITE PUSH NUMBER URL_NUMBER` | `regexes` | `detect gh writes for item/PR history` | `nobody` | `med` | `keep` |  | `invariant: grammar` |
| `ob-hook` | `src/turn.rs / state.rs paths` | `agent/<ws>.turn.json, state.json, top/<ws>.json` | `paths` |  | `nobody` | `high` | `keep` |  | `protocol: shared with TS` |
| `ob-shellview` | `src/invocations.rs:11` | `SHELLS` | `sh bash zsh dash ksh` | `shells whose -c is unwrapped` | `operator` | `med` | `configurable` | `shellview.shells: [name]` |  |
| `ob-shellview` | `src/invocations.rs:12-15` | `RUNNERS / PACKAGE_MANAGERS / EXEC_SUBCOMMANDS / TEST_RUNNERS` | `npx pnpx bunx; pnpm npm yarn bun; exec dlx x; vitest jest` | `package-runner unwrapping` | `operator` | `med` | `configurable` | `shellview.runners: [{name, kind: runner\|pm\|test}]` |  |
| `ob-shellview` | `src/invocations.rs:18-62` | `PM_VALUE_FLAGS COMMAND_FLAG_PROGRAMS COMMAND_FLAGS SCRIPT_INTERPRETERS INTERPRETER_VALUE_FLAGS ENV_VALUE_FLAGS RUNNER_VALUE_FLAGS` | `flag and program lists (-c --command --run node nodejs bun deno ...)` | `argv grammar for unwrapping wrappers` | `nobody` | `high` | `keep` |  | `invariant: tool grammar; changing it silently changes what the guard sees` |
| `ob-shellview` | `src/invocations.rs:45` | `SCRIPT_INTERPRETERS` | `node nodejs bun deno` | `interpreters whose script path is analysed` | `operator` | `med` | `configurable` | `shellview.interpreters: [{name, extensions}]` | `extensions: .js .mjs .cjs .ts .mts .cts (SCRIPT_EXT regex line 69)` |
| `ob-shellview` | `src/invocations.rs:64` | `MAX_UNWRAP_DEPTH` | `8` | `wrapper nesting limit` | `dev` | `high` | `keep` |  | `security-boundary: bounds recursion` |
| `ob-shellview` | `src/invocations.rs:66-73` | `regexes` | `assignment, shell -c, script path, substitutions, redirects, operators` |  | `nobody` | `high` | `keep` |  | `invariant: parser grammar` |
| `ob-shellview` | `src/bash_pattern.rs:17` | `MAX_PATTERN` | `200` | `max length of a derived bash permission pattern` | `user` | `low` | `configurable` | `shellview.pattern.max-length` |  |
| `ob-shellview` | `src/bash_pattern.rs:20` | `SUBCOMMANDS` | `23 programs with subcommands (git gh cargo npm ...)` | `programs whose first word is kept in patterns` | `operator` | `low` | `configurable` | `shellview.pattern.subcommand-programs: [name]` |  |
| `ob-shellview` | `src/bash_pattern.rs:64-98` | `RUNNERS LEAD KEYWORDS TARGETS SETUP_WORDS LOOP_WORDS` | `9, 9, 16, 12, 8, 3 words` | `what is skipped or kept when deriving a pattern` | `operator` | `low` | `configurable` | `shellview.pattern.{runners,lead,keywords,targets}: [name]` |  |
| `ob-shellview` | `src/bash_pattern.rs:100-155` | `~50 regexes` | `HEX 7-64, NUMBER, EXTENSION \w{1,6}, SHORT_CLUSTER {1,3}, PLACEHOLDER, WRITES, READS, FAIL_CLASSES` | `pattern normalisation and failure classes` | `nobody` | `med` | `keep` |  | `invariant: grammar; FAIL_CLASSES candidate for hook.classify.classes` |
| `ob-shellview` | `src/bash_pattern.rs:121` | `INTERPRETERS` | `regex` | `interpreters whose inline code is read` | `operator` | `med` | `configurable` | `shellview.interpreters` | `shared list` |
| `ob-shellview` | `src/shell_view.rs:11` | `CODE_RECEIVERS` | `11 programs that take code on stdin or -e` | `programs whose piped input is code` | `operator` | `med` | `configurable` | `shellview.code-receivers: [name]` |  |
| `ob-shellview` | `src/shell_view.rs:34-81` | `regexes` | `code pipe, quoted, substitution, heredoc, cd, rooted, parent` |  | `nobody` | `high` | `keep` |  | `invariant: parser grammar` |
| `ob-shellview` | `src/split.rs:12` | `SAFE_REDIRECT` | `regex` | `redirect targets considered safe (/dev/null etc)` | `nobody` | `high` | `keep` |  | `security-boundary` |
| `ob-shellview` | `examples/startup.rs` | `startup example` |  |  | `dev` | `low` | `keep` |  | `example, not shipped` |
| `ob-shellview` | `src/js.rs:7` | `is_ws` | `JS whitespace set` |  | `nobody` | `high` | `keep` |  | `protocol: JS parity` |
| `ob-request-policy` | `src/lib.rs:12` | `ARGV_MAX_ITEMS` | `64` | `max argv items in a request` | `operator` | `med` | `configurable` | `request.limits.argv-items` | `dup in ob-request policy.rs:3; one source` |
| `ob-request-policy` | `src/lib.rs:14` | `ARGV_ITEM_MAX` | `4096 UTF-16 units` | `max single argv item` | `operator` | `med` | `configurable` | `request.limits.argv-item` | `dup ob-request policy.rs:7; JS parity` |
| `ob-request-policy` | `src/lib.rs:15` | `ARGV_TOTAL_MAX` | `32768` | `max total argv size` | `operator` | `med` | `configurable` | `request.limits.argv-total` | `dup ob-request policy.rs:4` |
| `ob-request-policy` | `src/lib.rs:17` | `WHY_MAX` | `1000` | `max reason length` | `operator` | `low` | `configurable` | `request.limits.why` | `dup ob-request policy.rs:10` |
| `ob-request-policy` | `src/lib.rs:82` | `PRIVILEGE` | `sudo sudoedit doas su pkexec run0` | `privilege escalators always refused` | `nobody` | `high` | `keep` |  | `security-boundary` |
| `ob-request-policy` | `src/lib.rs:85` | `PROGRAMS` | `10 groups of denied programs: shells, interpreters, wrappers, task runners, ...` | `programs that never run via request, with reasons` | `operator` | `high` | `keep` |  | `security-boundary: deny-list is a floor; user may only ADD via request.deny-programs: [{names, reason}]` |
| `ob-request-policy` | `src/lib.rs:388` | `PROGRAM_RULES` | `10 ProgramRule entries (git, gh, nix, find, tar ...)` | `per-program argv restrictions` | `nobody` | `high` | `keep` |  | `security-boundary` |
| `ob-request-policy` | `src/lib.rs:192-230` | `GIT_GLOBAL_OK GIT_SUBS GIT_LONG GIT_PUSH_OK` | `allowed git globals; subcommands; denied long options; push flags` | `git argv allow-list` | `nobody` | `high` | `keep` |  | `security-boundary` |
| `ob-request-policy` | `src/lib.rs:310-372` | `GH_DENIED NIX_DENIED FIND_DENIED TAR_DENIED` | `denied sub/flag lists` | `per-program denies` | `nobody` | `high` | `keep` |  | `security-boundary` |
| `ob-request-policy` | `src/lib.rs:523-578` | `HOME_PROTECTED ETC_PROTECTED COMPONENT_PROTECTED GIT_GUARDED` | `45 home paths, 5 /etc paths, .claude .agents .ssh .gnupg, git config/hooks` | `protected paths a request may not touch` | `operator` | `high` | `keep` |  | `security-boundary; additive extension request.protected-paths: [path] allowed, removal not` |
| `ob-request-policy` | `src/lib.rs:585-590` | `basename list` | `config.yml overbridge.yml repos.toml authorized_keys .netrc` | `protected file names` | `nobody` | `high` | `keep` |  | `security-boundary` |
| `ob-request-policy` | `src/lib.rs:38,582,708` | `js_space / line_end sets` | `Unicode` | `JS parity` | `nobody` | `high` | `keep` |  | `protocol: JS parity` |
| `ob-request-policy` | `src/lib.rs:577` | `duplicate entry` | `.config/overbridge listed twice in HOME_PROTECTED (lines 553 and 566)` |  | `dev` | `low` | `delete` |  | `dead duplicate element` |
| `ob-request` | `src/policy.rs:3-10` | `ARGV_MAX_ITEMS ARGV_TOTAL_MAX ARGV_ITEM_MAX WHY_MAX` | `64 / 32768 / 4096 / 1000` | `duplicates of ob-request-policy limits` | `dev` | `low` | `delete` |  | `duplicate; call ob-request-policy (or make ob-request own them)` |
| `ob-request` | `src/store.rs:16-20` | `HOUR_MS / KEEP_MS / BLOCK_MS` | `1h / 24h / 1h` | `retention of finished requests; block window` | `operator` | `low` | `configurable` | `request.keep / request.block` | `dup of ob-request-cmd store.rs:523-525` |
| `ob-request` | `src/store.rs:21-23` | `LOCK_WAIT / LOCK_STALE / LOCK_POLL` | `5s / 10s / 25ms` | `request store lock timings` | `dev` | `low` | `keep` |  | `invariant: lock protocol; dup of ob-request-cmd store.rs:21-23; take from shared ob-fs LockPolicy` |
| `ob-request` | `src/store.rs:193` | `audit.jsonl` | `file name` | `audit log` | `nobody` | `med` | `keep` |  | `protocol: shared with TS` |
| `ob-request` | `src/store.rs:324` | `minutes rounding` | `30000/60000` | `display rounding` | `nobody` | `low` | `keep` |  | `format` |
| `ob-request` | `src/record.rs:25,74` | `status ALL / RUNNER_SLACK_MS` | `8 statuses / 60s` | `status set; grace past timeout before a runner counts as dead` | `operator` | `low` | `configurable` | `request.runner-slack` |  |
| `ob-request` | `src/record.rs:103` | `DIGITS` | `hex alphabet` | `id encoding` | `nobody` | `low` | `keep` |  | `format` |
| `ob-request` | `src/store.rs:76` | `id bytes` | `16` | `request id length (32 hex)` | `nobody` | `med` | `keep` |  | `format-version` |
| `ob-request-cmd` | `src/lib.rs:196` | `outputBytes` | `65536` | `captured output cap` | `user` | `low` | `configurable` | `request.output-limit` | `already configurable (request.outputBytes); size 64KiB` |
| `ob-request-cmd` | `src/lib.rs:197` | `grantHours` | `12` | `how long a workspace grant lasts` | `user` | `med` | `configurable` | `request.grant-ttl` | `already configurable (request.grantHours)` |
| `ob-request-cmd` | `src/lib.rs:200` | `maxPending` | `3` | `pending requests per workspace` | `user` | `low` | `configurable` | `request.max-pending` | `already configurable` |
| `ob-request-cmd` | `src/lib.rs:201` | `expirySeconds` | `600` | `pending request expiry` | `user` | `low` | `configurable` | `request.expiry` | `already configurable` |
| `ob-request-cmd` | `src/lib.rs:202` | `maxPerHour` | `20` | `request rate limit` | `user` | `low` | `configurable` | `request.max-per-hour` | `already configurable` |
| `ob-request-cmd` | `src/lib.rs:204` | `timeoutSeconds` | `120` | `run timeout of an approved command` | `user` | `low` | `configurable` | `request.timeout` | `already configurable` |
| `ob-request-cmd` | `src/lib.rs:138` | `pace pause` | `from_millis (poll)` |  | `dev` | `low` | `configurable` | `request.poll` | `shares outcome.rs POLL_MS` |
| `ob-request-cmd` | `src/lib.rs:107; store.rs:361,784` | `config.yml, grants.json, audit.jsonl` | `file names` |  | `nobody` | `med` | `keep` |  | `protocol` |
| `ob-request-cmd` | `src/lib.rs:31` | `ROUTES` | `[[request]]` | `command routing` | `nobody` | `low` | `keep` |  | `invariant` |
| `ob-request-cmd` | `src/outcome.rs:9-11` | `EXIT_PENDING / EXIT_EXPIRED / EXIT_REFUSED` | `75 / 76 / 77` | `exit codes` | `nobody` | `high` | `keep` |  | `protocol: exit codes agents rely on (EX_TEMPFAIL range)` |
| `ob-request-cmd` | `src/outcome.rs:14` | `DEFAULT_WAIT_SECONDS` | `100` | `default --wait for request` | `user` | `low` | `configurable` | `request.wait` | `must stay below host tool timeout` |
| `ob-request-cmd` | `src/outcome.rs:15` | `POLL_MS` | `500` | `wait poll interval` | `dev` | `low` | `configurable` | `request.poll` |  |
| `ob-request-cmd` | `src/store.rs:20` | `RUNNER_SLACK_MS` | `60s` | `dup of ob-request record.rs:74` | `dev` | `low` | `configurable` | `request.runner-slack` | `one key` |
| `ob-request-cmd` | `src/store.rs:21-23` | `LOCK_WAIT/STALE/POLL` | `5s/10s/25ms` | `lock timings` | `dev` | `low` | `keep` |  | `invariant: lock protocol` |
| `ob-request-cmd` | `src/store.rs:523-528` | `KEEP_MS / BLOCK_MS / RATE_WINDOW_MS / HOUR_MS` | `24h / 1h / 1h / 3600000` | `retention, block, rate window` | `operator` | `low` | `configurable` | `request.keep / request.block / request.rate-window` |  |
| `ob-request-cmd` | `src/store.rs:17` | `PERMISSION_KIND` | `permission` | `record kind` | `nobody` | `med` | `keep` |  | `format` |
| `ob-request-cmd` | `src/history.rs:11` | `MAX_FILE_BYTES` | `4MiB` | `request history cap` | `operator` | `low` | `configurable` | `history.max-bytes` | `shared with hook.history` |
| `ob-request-cmd` | `src/run/mod.rs:127` | `KEEP` | `HOME USER LOGNAME LANG LC_ALL LC_CTYPE TZ` | `environment passed to approved commands` | `operator` | `high` | `configurable` | `request.env.pass: [name]` | `additive only; scrubbed env is security-boundary; request.passEnv may already exist (pass_env)` |
| `ob-request-cmd` | `src/run/mod.rs:132` | `GIT_HARDENING` | `12 pairs: core.fsmonitor false, core.hooksPath /dev/null, core.pager cat, ...` | `git config forced off for approved git` | `nobody` | `high` | `keep` |  | `security-boundary` |
| `ob-request-cmd` | `src/run/mod.rs:238` | `GIT_RUNNING_KEY` | `regex` | `detects git config keys that run programs` | `nobody` | `high` | `keep` |  | `security-boundary` |
| `ob-request-cmd` | `src/run/mod.rs:381` | `DRAIN_GRACE` | `2s` | `wait for output after kill` | `dev` | `low` | `configurable` | `request.drain-grace` |  |
| `ob-request-cmd` | `src/run/mod.rs:384,393` | `OVERLAP_BYTES / chunk` | `512 / 8192` | `redaction overlap and read chunk` | `nobody` | `med` | `keep` |  | `invariant: OVERLAP >= longest redaction pattern` |
| `ob-request-cmd` | `src/run/mod.rs:428` | `signal NAMES` | `15 names` |  | `nobody` | `low` | `keep` |  | `invariant: POSIX` |
| `ob-request-cmd` | `src/run/mod.rs:513` | `park_timeout` | `5ms` | `child wait poll` | `dev` | `low` | `keep` |  | `internal spin interval` |
| `ob-request-cmd` | `src/run/mod.rs:543` | `128 + signal` | `128` | `exit code convention` | `nobody` | `low` | `keep` |  | `protocol: POSIX` |
| `ob-request-cmd` | `src/redact.rs:11-120` | `SPACE EDGE PATTERNS WITHHELD` | `token shapes: ghp_ gho_ github_pat_ glpat- sk- xox AKIA/ASIA; key-name words; min lengths 20/16/10` | `secret redaction of command output` | `operator` | `high` | `configurable` | `request.redact.rules: [{name, pattern, replace}]` | `additive only; built-ins always on (security-boundary); share list with hook.redact` |
| `ob-request-cmd` | `src/view.rs:31-36` | `duration display` | `90s / 5400s thresholds` | `m/h switch of age display` | `nobody` | `low` | `keep` |  | `format` |
| `ob-request-cmd` | `src/cmd.rs:61,68` | `column widths` | `24 / 60` | `ls table layout` | `user` | `low` | `keep` |  | `format: presentation` |
| `ob-request-cmd` | `src/cmd.rs:12; reply.rs:5` | `USAGE / USER_USAGE` | `text` |  | `dev` | `low` | `keep` |  | `prose` |
| `ob-request-cmd` | `src/submit/mod.rs:24` | `FLAGS` | `--why --cwd --timeout --wait --no-wait` | `CLI flags` | `nobody` | `med` | `keep` |  | `protocol: CLI` |
| `ob-localreview` | `src/rules.rs:8` | `TEXT_MAX` | `200 UTF-16 units` | `max summary / reason length` | `user` | `low` | `configurable` | `localreview.text-max` |  |
| `ob-localreview` | `src/rules.rs:11` | `RISKS_MAX` | `12` | `max risk marks per review` | `user` | `low` | `configurable` | `localreview.risks-max` |  |
| `ob-localreview` | `src/rules.rs:27` | `is_control` | `U+0..1f 7f..9f` | `control chars refused` | `nobody` | `med` | `keep` |  | `invariant: input sanitising` |
| `ob-localreview` | `src/mark.rs:16-17` | `ICEBOX_LOCAL_REVIEW / ICEBOX_FROZEN` | `local review / frozen` | `icebox reason strings` | `nobody` | `med` | `keep` |  | `protocol: reasons read by TS sidebar` |
| `ob-localreview` | `src/mark.rs:20,124` | `state.json / state.lock` | `file names` |  | `nobody` | `med` | `keep` |  | `protocol` |
| `ob-localreview` | `src/lib.rs:16` | `USAGE` | `text` |  | `dev` | `low` | `keep` |  | `prose` |
| `ob-findings` | `src/dispose.rs:20` | `NOTE_MAX` | `240` | `max disposition note length` | `user` | `low` | `configurable` | `findings.note-max` |  |
| `ob-findings` | `src/dispose.rs:22` | `NOTE_MIN` | `8` | `min note length` | `user` | `low` | `configurable` | `findings.note-min` | `quality gate on notes` |
| `ob-findings` | `src/dispose.rs:24` | `IGNORED_NOTE_MIN` | `24` | `min note length for reason ignored` | `user` | `low` | `configurable` | `findings.ignored-note-min` |  |
| `ob-findings` | `src/dispose.rs:16-18` | `OUTCOMES / FIX_KINDS` | `actioned,not-actioned; as-suggested,different` | `disposition vocabulary` | `nobody` | `med` | `keep` |  | `format: stored values; TS stats read them` |
| `ob-findings` | `src/reasons.rs:4-24` | `REASON_IDS / MEANINGS` | `16 reasons with noise flag and meaning` | `taxonomy of why a finding was not actioned` | `operator` | `med` | `configurable` | `findings.reasons: [{id, noise, meaning}]` | `additive ids; src/findings.ts holds same table so TS must read the same key; built-in ids kept` |
| `ob-findings` | `src/add.rs:18` | `SOURCES` | `panel coderabbit-cli coderabbit copilot other-bot` | `finding source kinds` | `operator` | `low` | `configurable` | `findings.sources: [{id, reviewers: [login]}]` | `new reviewers need no code change` |
| `ob-findings` | `src/add.rs:26` | `SEVERITIES` | `change-requested nit future unrated` | `severity vocabulary` | `nobody` | `med` | `keep` |  | `format: stored values` |
| `ob-findings` | `src/summary.rs:5` | `BADGES` | `potential issue, refactor suggestion, nitpick, trivial, critical, major, minor, verification, warning sign` | `CodeRabbit badge words stripped from summaries` | `operator` | `low` | `configurable` | `findings.badges: [{source, text}]` | `map by source (coderabbit default)` |
| `ob-findings` | `src/store.rs:14` | `KINDS` | `finding disposition finding-link` | `record kinds` | `nobody` | `med` | `keep` |  | `format` |
| `ob-findings` | `src/store.rs:171` | `w.jsonl` | `file name` | `store file` | `nobody` | `med` | `keep` |  | `format` |
| `ob-findings` | `src/args.rs:5-7` | `STRINGS / SWITCHES` | `items pr key days ws repo source; json fresh open full` | `CLI flags` | `nobody` | `med` | `keep` |  | `protocol: CLI` |
| `ob-findings` | `src/add.rs:14,16; dispose.rs:12,14; lib.rs:24` | `EXAMPLE / SHAPE / USAGE` | `text` |  | `dev` | `low` | `keep` |  | `prose` |
| `ob-findings` | `src/js.rs:7,58` | `is_space / is_whole` | `JS parity` |  | `nobody` | `low` | `keep` |  | `protocol: JS parity` |
| `ob-gh` | `src/pr_batch.rs:18` | `PRS_PER_QUERY` | `20` | `PRs per batched GraphQL query` | `dev` | `med` | `keep` |  | `GraphQL cost ceiling; tuned with API cost` |
| `ob-gh` | `src/pr_batch.rs:21` | `PR_TTL_MS` | `60_000` | `Cache TTL for a PR batch read` | `operator` | `low` | `configurable` | `gh.cache.pr-ttl` | `duration 60s` |
| `ob-gh` | `src/pr_batch.rs:24` | `PR_SETTLED_TTL_MS` | `3*60_000` | `Cache TTL for settled PRs` | `operator` | `low` | `configurable` | `gh.cache.pr-settled-ttl` | `duration 3m` |
| `ob-gh` | `src/prlist_read.rs:21` | `PRS_PER_CALL` | `4` | `PRs per list-read call (GraphQL node budget)` | `dev` | `med` | `keep` |  | `API node-limit tuned with PR_FRAGMENT` |
| `ob-gh` | `src/prlist_read.rs:24` | `PARALLEL_CALLS` | `4` | `Concurrent list-read calls` | `operator` | `med` | `configurable` | `gh.prlist.parallel-calls` | `trade speed vs secondary rate limits` |
| `ob-gh` | `src/prlist_read.rs:27` | `MERGED_PAGE_SIZE` | `10` | `Merged PRs fetched per page` | `user` | `low` | `configurable` | `gh.prlist.merged-page-size` |  |
| `ob-gh` | `src/prlist_read.rs:30` | `MERGED_WINDOW_MS` | `24*3_600_000` | `How far back merged PRs are listed` | `user` | `low` | `configurable` | `gh.prlist.merged-window` | `duration 24h` |
| `ob-gh` | `src/prlist_read.rs:33` | `PR_FRAGMENT` | `fragment F on PullRequest{... comments(last:100) reviewThreads(first:100) contexts(first:100)}` | `GraphQL fields and connection sizes for PR list` | `dev` | `high` | `keep` |  | `protocol: query shape consumed by parsers; 100 is GitHub max page` |
| `ob-gh` | `src/probe.rs:10` | `MAX_PAGE_SIZE` | `100` | `Search page size cap` | `nobody` | `high` | `keep` |  | `protocol: GitHub max page` |
| `ob-gh` | `src/probe.rs:13` | `PAGE_HEADROOM` | `5` | `Extra rows asked beyond known count` | `dev` | `low` | `keep` |  | `invariant tuning detail` |
| `ob-gh` | `src/probe.rs:16` | `REVIEW_PAGE_SIZE` | `50` | `Review rows page size` | `dev` | `low` | `keep` |  | `tied to query cost` |
| `ob-gh` | `src/probe.rs:19` | `PROBE_QUERY` | `search first:100 ...` | `Cheap probe query` | `nobody` | `high` | `keep` |  | `protocol` |
| `ob-gh` | `src/gates.rs:12` | `MAX_FAILING` | `10` | `Failing checks named per row` | `user` | `low` | `configurable` | `gh.rows.max-failing` |  |
| `ob-gh` | `src/gates.rs:14` | `FAILED_CONCLUSIONS` | `FAILURE,TIMED_OUT,STARTUP_FAILURE,ACTION_REQUIRED` | `Check conclusions counted as failed` | `nobody` | `high` | `keep` |  | `protocol: GitHub enum values` |
| `ob-gh` | `src/gates.rs:16` | `FAILED_STATES` | `FAILURE,ERROR` | `Commit status states counted failed` | `nobody` | `high` | `keep` |  | `protocol: GitHub enum values` |
| `ob-gh` | `src/gates.rs:21` | `ci_from_rollup mapping` | `SUCCESS/FAILURE/ERROR/PENDING/EXPECTED` | `Rollup state to row ci` | `nobody` | `high` | `keep` |  | `protocol: GitHub enum values` |
| `ob-gh` | `src/rate.rs:12` | `DEFAULT_PAUSE_MS` | `5*60_000` | `Rate-limit pause when reset unknown` | `operator` | `low` | `configurable` | `gh.rate.default-pause` | `duration 5m` |
| `ob-gh` | `src/rate.rs:14` | `MIN_PAUSE_MS` | `30_000` | `Minimum stretched pause` | `operator` | `low` | `configurable` | `gh.rate.min-pause` | `duration 30s` |
| `ob-gh` | `src/rate.rs:16` | `MAX_PAUSE_MS` | `65*60_000` | `Maximum pause (hour window + margin)` | `nobody` | `med` | `keep` |  | `invariant: GitHub window is 1h` |
| `ob-gh` | `src/rate.rs:34` | `LIMITED` | `api rate limit; secondary rate limit; rate limit exceeded; abuse detection` | `Text that reads as a rate limit` | `nobody` | `high` | `keep` |  | `protocol: GitHub messages` |
| `ob-gh` | `src/bulk.rs:64` | `GhBulkPolicy.meta_ttl_ms` | `10*60_000` | `TTL of item meta (title/state/labels)` | `operator` | `low` | `configurable` | `gh.cache.meta-ttl` | `duration 10m` |
| `ob-gh` | `src/bulk.rs:65` | `GhBulkPolicy.meta_stale_ms` | `60*60_000` | `Max staleness served while paused` | `operator` | `low` | `configurable` | `gh.cache.meta-stale` | `duration 1h` |
| `ob-gh` | `src/bulk.rs:66` | `GhBulkPolicy.state_ttl_ms` | `20_000` | `TTL of live PR state` | `operator` | `low` | `configurable` | `gh.cache.state-ttl` | `duration 20s` |
| `ob-gh` | `src/bulk.rs:67` | `GhBulkPolicy.state_settled_ttl_ms` | `2*60_000` | `TTL of settled PR state` | `operator` | `low` | `configurable` | `gh.cache.state-settled-ttl` | `duration 2m` |
| `ob-gh` | `src/bulk.rs:68` | `GhBulkPolicy.search_ttl_ms` | `2*60_000` | `TTL of search results` | `operator` | `low` | `configurable` | `gh.cache.search-ttl` | `duration 2m` |
| `ob-gh` | `src/bulk.rs:69` | `GhBulkPolicy.missing_ttl_ms` | `60_000` | `TTL of not-found negative cache` | `operator` | `low` | `configurable` | `gh.cache.missing-ttl` | `duration 60s` |
| `ob-gh` | `src/bulk.rs:70` | `GhBulkPolicy.immutable_ttl_ms` | `0` | `TTL of immutable items (no expiry)` | `nobody` | `low` | `keep` |  | `invariant` |
| `ob-gh` | `src/bulk.rs:71` | `GhBulkPolicy.low_remaining` | `300` | `Points left that triggers soft hold` | `operator` | `med` | `configurable` | `gh.rate.low-remaining` | `points` |
| `ob-gh` | `src/bulk.rs:72` | `GhBulkPolicy.max_entries` | `5000` | `Bulk cache entry cap` | `operator` | `low` | `configurable` | `gh.cache.max-entries` |  |
| `ob-gh` | `src/bulk.rs:282` | `lists.len() > 200` | `200` | `Cap on cached search lists` | `dev` | `low` | `configurable` | `gh.cache.max-lists` | `could reuse max-entries` |
| `ob-gh` | `src/api.rs:22` | `MAX_NUMBERS` | `200` | `Max item numbers per API request` | `dev` | `low` | `keep` |  | `DoS bound on local API` |
| `ob-gh` | `src/api.rs:24` | `MAX_LIST` | `100` | `Max list size per API request` | `dev` | `low` | `keep` |  | `DoS bound on local API` |
| `ob-gh` | `src/api.rs:25` | `MAX_HEADS` | `50` | `Max head refs per request` | `dev` | `low` | `keep` |  | `DoS bound on local API` |
| `ob-gh` | `src/api.rs:26` | `MAX_QUERY_CHARS` | `1000` | `Max search query length` | `dev` | `low` | `keep` |  | `DoS bound on local API` |
| `ob-gh` | `src/api.rs:155` | `poll Duration` | `100ms` | `Bulk in-flight wait/poll interval` | `dev` | `low` | `keep` |  | `internal scheduler detail` |
| `ob-gh` | `src/api.rs:422` | `HTTP status codes` | `400/200/500` | `Local API replies` | `nobody` | `high` | `keep` |  | `protocol` |
| `ob-gh` | `src/item.rs:7` | `COMMENTS_KEPT` | `10` | `Comments kept per issue/PR item` | `user` | `low` | `configurable` | `gh.items.comments-kept` |  |
| `ob-gh` | `src/item.rs:152` | `ITEM_FIELDS` | `[12 field names]` | `Selectable item fields` | `nobody` | `high` | `keep` |  | `protocol: CLI field surface` |
| `ob-gh` | `src/item.rs:167` | `PR_ONLY_FIELDS` | `[10 field names]` | `Fields valid for PRs only` | `nobody` | `high` | `keep` |  | `protocol: CLI field surface` |
| `ob-gh` | `src/item.rs:180` | `STATE_FIELDS` | `[13 field names]` | `Fields requiring live state` | `nobody` | `high` | `keep` |  | `protocol: CLI field surface` |
| `ob-gh` | `src/item.rs:196` | `DEFAULT_FIELDS` | `[7 field names]` | `Fields printed by default for gh issues` | `user` | `low` | `configurable` | `gh.items.default-fields` | `list of strings` |
| `ob-gh` | `src/item.rs:216-224` | `age format thresholds` | `5400s, 172_800s` | `When age prints as m/h/d` | `nobody` | `low` | `keep` |  | `format only` |
| `ob-gh` | `src/item.rs:240` | `closed.chars().take(10)` | `10` | `Date prefix length` | `nobody` | `low` | `keep` |  | `format: YYYY-MM-DD` |
| `ob-gh` | `src/query.rs:7` | `LABELS` | `labels(first:20)` | `Labels fetched per item` | `dev` | `low` | `keep` |  | `query shape` |
| `ob-gh` | `src/query.rs:12` | `ITEMS_PER_QUERY` | `40` | `Items per batched query` | `dev` | `med` | `keep` |  | `API cost ceiling` |
| `ob-gh` | `src/query.rs:14` | `BODY_MAX` | `20_000` | `Cap on cached item body chars` | `user` | `low` | `configurable` | `gh.items.body-max` | `size/chars` |
| `ob-gh` | `src/query.rs:16` | `COMMENT_MAX_CHARS` | `2000` | `Cap on each kept comment` | `user` | `low` | `configurable` | `gh.items.comment-max-chars` |  |
| `ob-gh` | `src/query.rs:26` | `closingIssuesReferences(first:10)` | `10` | `Linked issues fetched` | `dev` | `low` | `keep` |  | `query shape` |
| `ob-gh` | `src/mention.rs:12` | `URLS_PER_QUERY` | `20` | `URLs per mention query` | `dev` | `low` | `keep` |  | `API cost ceiling` |
| `ob-gh` | `src/mention.rs:17` | `https://github.com/` | `github.com URL prefix` | `PR URL parsing / host` | `operator` | `med` | `configurable` | `gh.web-base` | `GHE support; pair with gh.api-base` |
| `ob-gh` | `src/client.rs:41` | `ClientConfig.api_base` | `https://api.github.com` | `REST/GraphQL base URL` | `operator` | `med` | `configurable` | `gh.api-base` | `GHE/proxy; sensitive to token host` |
| `ob-gh` | `src/client.rs:43` | `connect_timeout` | `10s` | `HTTP connect timeout` | `operator` | `low` | `configurable` | `gh.http.connect-timeout` | `duration` |
| `ob-gh` | `src/client.rs:44` | `request_timeout` | `30s` | `HTTP request timeout` | `operator` | `low` | `configurable` | `gh.http.request-timeout` | `duration` |
| `ob-gh` | `src/client.rs:14` | `RATE_LIMIT_QUERY` | `query{rateLimit{remaining resetAt}}` | `Rate probe query` | `nobody` | `high` | `keep` |  | `protocol` |
| `ob-gh` | `src/client.rs:123` | `take(300)` | `300` | `Chars of error body kept` | `dev` | `low` | `keep` |  | `diagnostic format` |
| `ob-gh` | `src/client.rs:114` | `(200..300), 304` | `status ranges` | `HTTP success/not-modified` | `nobody` | `high` | `keep` |  | `protocol` |
| `ob-gh` | `src/client.rs:166` | `pool_idle_timeout` | `90s` | `HTTP pool idle timeout` | `operator` | `low` | `configurable` | `gh.http.pool-idle-timeout` | `duration; group under gh.http` |
| `ob-gh` | `src/client.rs:167` | `tcp_keepalive` | `30s` | `TCP keepalive` | `operator` | `low` | `configurable` | `gh.http.tcp-keepalive` | `duration` |
| `ob-gh` | `src/client.rs:168` | `http2_keep_alive_interval` | `30s` | `HTTP/2 ping interval` | `operator` | `low` | `configurable` | `gh.http.keep-alive-interval` | `duration` |
| `ob-gh` | `src/client.rs:169` | `http2_keep_alive_timeout` | `10s` | `HTTP/2 ping timeout` | `operator` | `low` | `configurable` | `gh.http.keep-alive-timeout` | `duration` |
| `ob-gh` | `src/client.rs:164` | `user_agent` | `overbridge/<version>` | `HTTP User-Agent` | `nobody` | `low` | `keep` |  | `protocol identity` |
| `ob-gh` | `src/checks.rs:155` | `RERUN_BUDGET` | `2` | `Infra-failure reruns allowed per check` | `user` | `med` | `configurable` | `gh.checks.rerun-budget` | `also consumed by checkq; share one key` |
| `ob-gh` | `src/checks.rs:169` | `INFRA_PATTERNS` | `8 regexes (ETIMEDOUT, 5xx, runner lost, No space left ...)` | `Failure log text classed as infra (rerun-worthy)` | `user` | `med` | `configurable` | `gh.checks.infra-patterns` | `list of {name, regex}; extend/replace` |
| `ob-gh` | `src/checks.rs:214` | `RUN_LINK regex` | `actions/runs/<id>` | `Parse run id from check URL` | `nobody` | `high` | `keep` |  | `protocol: GitHub URL shape` |
| `ob-gh` | `src/reviewers.rs:170` | `is_copilot / is_coderabbit` | `"copilot" / "coderabbit" login substrings` | `Which logins count as Copilot / CodeRabbit bots` | `user` | `med` | `configurable` | `gh.reviewers` | `list of {login-match, kind, rate-limit-regex}; no key per bot` |
| `ob-gh` | `src/reviewers.rs:177` | `RATE_LIMITED` | `rate limited by coderabbit.ai` | `CodeRabbit rate-limit comment text` | `user` | `low` | `configurable` | `gh.reviewers[].rate-limit-text` | `part of reviewers list` |
| `ob-gh` | `src/reviewers.rs:182` | `UNITS regexes` | `days/hours/minutes/seconds -> d/h/m/s` | `Short-duration formatting` | `nobody` | `low` | `keep` |  | `format only` |
| `ob-gh` | `src/reviewers.rs:250` | `WAIT regex` | `available in <wait>**` | `Parse wait from rate-limit comment` | `user` | `low` | `configurable` | `gh.reviewers[].wait-regex` | `part of reviewers list` |
| `ob-gh` | `src/ci_logs.rs:20` | `KEPT_LINES` | `400` | `Log lines cached per step` | `operator` | `low` | `configurable` | `gh.ci-logs.kept-lines` |  |
| `ob-gh` | `src/ci_logs.rs:22` | `MAX_SECTIONS` | `6` | `Failing steps shown per reply` | `user` | `low` | `configurable` | `gh.ci-logs.max-sections` |  |
| `ob-gh` | `src/ci_logs.rs:24` | `KEPT_FILES` | `300` | `CI log files kept in cache` | `operator` | `low` | `configurable` | `gh.ci-logs.kept-files` |  |
| `ob-gh` | `src/ci_logs.rs:26` | `GH_LIMIT` | `60s` | `Timeout of one gh read for logs` | `operator` | `low` | `configurable` | `gh.ci-logs.gh-timeout` | `duration` |
| `ob-gh` | `src/ci_logs.rs:391` | `{safe}.json cache file` | `<job>.json under ci-logs/` | `Cache file naming` | `nobody` | `low` | `keep` |  | `format: on-disk layout` |
| `ob-gh` | `src/status.rs:11` | `STATUS_TAIL_LINES` | `12` | `Failing log lines in pr status` | `user` | `low` | `configurable` | `gh.status.tail-lines` |  |
| `ob-gh` | `src/status.rs:13` | `FIRST_LINE_CUT` | `140` | `Chars of a thread first line shown` | `user` | `low` | `configurable` | `gh.status.first-line-cut` |  |
| `ob-gh` | `src/prlist.rs:27` | `FULL_MAX_AGE_MS` | `10*60_000` | `Max age before a full PR list refresh` | `operator` | `med` | `configurable` | `gh.prlist.full-max-age` | `duration 10m` |
| `ob-gh` | `src/prlist.rs:30` | `NOTIF_RETRY_MS` | `10*60_000` | `Retry delay after notifications probe fails` | `operator` | `low` | `configurable` | `gh.prlist.notif-retry` | `duration 10m` |
| `ob-gh` | `src/prlist.rs:33` | `PRLIST_TTL_MS` | `30_000` | `TTL of served PR list` | `operator` | `low` | `configurable` | `gh.prlist.ttl` | `duration 30s` |
| `ob-gh` | `src/prlist.rs:35` | `BACKOFF_BASE_MS` | `15_000` | `PR list error backoff base` | `operator` | `low` | `configurable` | `gh.prlist.backoff-base` | `duration 15s` |
| `ob-gh` | `src/prlist.rs:36` | `BACKOFF_MAX_MS` | `5*60_000` | `PR list error backoff cap` | `operator` | `low` | `configurable` | `gh.prlist.backoff-max` | `duration 5m` |
| `ob-gh` | `src/prlist.rs:95` | `prlist-<kind>.json` | `file name in meta dir` | `PR list cache file` | `nobody` | `low` | `keep` |  | `format: on-disk layout` |
| `ob-gh` | `src/prlist.rs:696` | `HTTP 200/502` | `status codes` | `local API replies` | `nobody` | `high` | `keep` |  | `protocol` |
| `ob-gh` | `src/context_store.rs:18` | `MAX_LOGS` | `6` | `CI logs bundled in pr context` | `user` | `low` | `configurable` | `gh.context.max-logs` |  |
| `ob-gh` | `src/context_store.rs:20` | `LOG_LINES` | `120` | `Lines per log in pr context` | `user` | `low` | `configurable` | `gh.context.log-lines` |  |
| `ob-gh` | `src/context.rs:12` | `CONTEXT_VERSION` | `2` | `Context file schema version` | `nobody` | `high` | `keep` |  | `format-version` |
| `ob-gh` | `src/context.rs:14` | `MAX_THREADS` | `100` | `Review threads in context` | `user` | `low` | `configurable` | `gh.context.max-threads` | `bounded by GraphQL page 100` |
| `ob-gh` | `src/context.rs:16` | `MAX_COMMENTS` | `50` | `Comments in context` | `user` | `low` | `configurable` | `gh.context.max-comments` |  |
| `ob-gh` | `src/context.rs:519` | `sha.chars().take(8)` | `8` | `Short sha length` | `nobody` | `low` | `keep` |  | `display format` |
| `ob-gh` | `src/context.rs:601` | `UNPROBED_TTL_MS` | `120_000` | `TTL for context when change probe unavailable` | `operator` | `low` | `configurable` | `gh.context.unprobed-ttl` | `duration 2m` |
| `ob-gh` | `src/context_reads.rs:24` | `GIT_LIMIT` | `120s` | `Timeout of local git read in context` | `operator` | `low` | `configurable` | `gh.context.git-timeout` | `duration` |
| `ob-gh` | `src/context_files.rs:19` | `{slug}-{pr}.json` | `context file name` | `On-disk file name` | `nobody` | `low` | `keep` |  | `format: on-disk layout` |
| `ob-gh` | `src/pr_green.rs:16` | `GREEN_FILE` | `pr-green.json` | `Green-since record file name` | `nobody` | `low` | `keep` |  | `format: on-disk layout` |
| `ob-gh` | `src/review_rows.rs:21` | `REVIEW_FIELDS` | `GraphQL fields, reviewThreads(first:100)` | `Review rows query` | `nobody` | `high` | `keep` |  | `protocol` |
| `ob-gh` | `src/cmd.rs:17` | `GH_USAGE` | `usage text` | `CLI help` | `nobody` | `low` | `keep` |  | `format only` |
| `ob-gh` | `src/time.rs:19-42` | `calendar constants` | `719_468,146_097,...` | `civil date algorithm` | `nobody` | `high` | `keep` |  | `invariant: math` |
| `ob-git` | `src/lib.rs:18` | `CHANGED_MAX` | `50` | `Max paths listed by changed_files` | `user` | `low` | `configurable` | `git.changed-max` |  |
| `ob-git` | `src/cli.rs:16` | `READ_GRACE` | `1s` | `Unread output grace after git exits` | `dev` | `low` | `keep` |  | `internal; hang guard` |
| `ob-git` | `src/cli.rs:18` | `DEFAULT_TIMEOUT` | `10s` | `Timeout of a local git call` | `operator` | `low` | `configurable` | `git.timeout` | `duration; large repos` |
| `ob-git` | `src/cli.rs:19` | `FETCH_TIMEOUT` | `60s` | `Timeout of git fetch/network call` | `operator` | `low` | `configurable` | `git.fetch-timeout` | `duration; slow remotes` |
| `ob-git` | `src/dispatch.rs:56` | `Backends::BENCHMARKED` | `per-method gix vs cli table` | `Which git backend serves each read` | `operator` | `med` | `configurable` | `git.backends` | `map method -> cli\|gix; escape hatch when gix differs; default stays BENCHMARKED` |
| `ob-git` | `src/dispatch.rs:33` | `ALL_CLI / ALL_GIX` | `presets` | `Backend presets` | `dev` | `low` | `keep` |  | `test/bench presets` |
| `ob-git` | `examples/bench.rs:10` | `RUNS` | `25` | `Bench runs` | `dev` | `low` | `keep` |  | `bench example only` |
| `ob-prlist` | `src/hints.rs:11` | `HINT_MAX_AGE_MS` | `15*60_000` | `Webhook hint max age before dropped` | `operator` | `low` | `configurable` | `prlist.hints.max-age` | `duration 15m` |
| `ob-prlist` | `src/hints.rs:14` | `watch-hints.jsonl` | `file name` | `Hint file in meta dir` | `nobody` | `med` | `keep` |  | `format: shared with TS watcher` |
| `ob-prlist` | `src/hints.rs:30` | `mode(0o600)` | `0o600` | `Hint file permissions` | `nobody` | `high` | `keep` |  | `security-boundary` |
| `ob-prlist` | `src/notif.rs:18` | `NOTIFS_PER_PAGE` | `50` | `Notifications per call` | `dev` | `low` | `keep` |  | `API detail; full page counts as change` |
| `ob-prlist` | `src/notif.rs:21` | `MAX_POLL_SECONDS` | `300` | `Cap on server X-Poll-Interval` | `operator` | `low` | `configurable` | `prlist.notif.max-poll` | `duration 5m; keep a cap` |
| `ob-prlist` | `src/notif.rs:24` | `DEFAULT_POLL_SECONDS` | `60` | `Poll interval when server names none` | `operator` | `low` | `configurable` | `prlist.notif.default-poll` | `duration 60s` |
| `ob-prlist` | `src/notif.rs:108` | `PR_URL regex` | `github\.com/([^/]+/[^/]+)/pull/([0-9]+)` | `Parse PR URLs` | `operator` | `med` | `keep` |  | `follows gh.web-base (derive, no own key)` |
| `ob-prlist` | `src/notif.rs:152` | `status 304/200` | `HTTP codes` | `Notifications conditional GET` | `nobody` | `high` | `keep` |  | `protocol` |
| `ob-prlist` | `src/notif.rs:217` | `notif-probe.json` | `file name` | `Probe state file` | `nobody` | `low` | `keep` |  | `format: on-disk layout` |
| `ob-prlist` | `src/gates.rs:2` | `gate_lookup (ob_config)` | `repo ci gate patterns` | `CI gate patterns come from root config` | `user` | `low` | `configurable` | `prlist.gates` | `already configurable (existing ci gates key); no new default` |
| `ob-stacks` | `src/lib.rs:42` | `GIT_LIMIT` | `5s` | `Timeout of git branch --show-current` | `operator` | `low` | `configurable` | `stacks.git-timeout` | `duration; could share git.timeout` |
| `ob-stacks` | `src/lib.rs:106` | `ISSUE_BRANCH regex` | `^[a-z]+/([0-9]+)-[a-z]` | `Branch name to issue number` | `user` | `med` | `configurable` | `stacks.issue-branch-patterns` | `list of regex; must match repo branch naming (type/<n>-slug); shared with other crates` |
| `ob-stacks` | `src/lib.rs:493` | `CATALOG test fixture` | `json` | `test only` | `nobody` | `low` | `keep` |  | `test-only` |
| `ob-diff` | `src/analyze.rs:20` | `MOVED_MIN_KEY` | `16` | `Min normalised line length to count as moved` | `dev` | `med` | `configurable` | `diff.noise.moved-min-key` | `chars` |
| `ob-diff` | `src/analyze.rs:23` | `MOVED_MIN_LINES` | `3` | `Min run of moved lines hidden` | `user` | `low` | `configurable` | `diff.noise.moved-min-lines` |  |
| `ob-diff` | `src/analyze.rs:513` | `RENAME_MIN_USES` | `3` | `Min places for an identifier rename to hide` | `user` | `low` | `configurable` | `diff.noise.rename-min-uses` |  |
| `ob-diff` | `src/analyze.rs:514` | `THREADED_MIN` | `3` | `Min lines for threaded token noise` | `user` | `low` | `configurable` | `diff.noise.threaded-min` |  |
| `ob-diff` | `src/analyze.rs:783` | `MIN_REPEATS` | `3` | `Min repeats for Repeated noise` | `user` | `low` | `configurable` | `diff.noise.min-repeats` |  |
| `ob-diff` | `src/analyze.rs:774` | `keys.iter().take(3)` | `3` | `Keys shown in a note` | `nobody` | `low` | `keep` |  | `format only` |
| `ob-diff` | `src/lexer.rs:200` | `HEADER_LINES` | `10` | `Lines scanned for a generated-file header` | `dev` | `low` | `configurable` | `diff.generated.header-lines` |  |
| `ob-diff` | `src/lexer.rs:173` | `LOCKFILES` | `14 names (package-lock.json, go.sum, ...)` | `Files treated as lockfiles` | `user` | `low` | `configurable` | `diff.lockfiles` | `list of globs/names; extend default` |
| `ob-diff` | `src/lexer.rs:153` | `ext -> Lang match` | `ts/tsx/js/... rs, py, go, jvm, config, hash` | `File extension to comment/string lexer` | `user` | `med` | `configurable` | `diff.languages` | `list of {lang: js, exts: [...]} where lang is a lexer family; no key per language` |
| `ob-diff` | `src/lexer.rs:60` | `static JS/PY/RUST/GO/JVM/CONFIG/HASH/PLAIN` | `Lang comment/string tables` | `Per-language lexing rules` | `dev` | `high` | `keep` |  | `lexer grammar; selection by extension is the tunable (diff.languages)` |
| `ob-diff` | `src/patterns.rs:27` | `generated_min/ext/dir regexes` | `regexes for .min.js, generated dirs, etc.` | `What counts as generated` | `user` | `low` | `configurable` | `diff.generated.patterns` | `list of {glob}; repo generated globs already read via FocusOptions.generated (already configurable)` |
| `ob-diff` | `src/types.rs:237` | `FocusOptions.generated` | `repo globs` | `Repo generated-file globs` | `user` | `low` | `configurable` | `diff.generated.globs` | `already configurable (repo config)` |
| `ob-diff` | `src/patterns.rs:118` | `token regex` | `string/ident/number/op tokenizer` | `Tokenizer` | `nobody` | `high` | `keep` |  | `invariant: lexer grammar` |
| `ob-diff` | `src/patterns.rs:135` | `block_comment regex` | `/*...*/` | `Comment pattern` | `nobody` | `high` | `keep` |  | `invariant: lexer grammar` |
| `ob-diff` | `src/rules.rs:18` | `RESERVED` | `10 words (true,false,null,undefined,this,self,...)` | `Words a rename never hides` | `nobody` | `high` | `keep` |  | `invariant: language semantics` |
| `ob-diff` | `src/rules.rs:66` | `MODIFIERS` | `export,readonly,declare,override` | `Modifier-only noise words` | `user` | `low` | `configurable` | `diff.modifiers` | `list of strings; TS-specific` |
| `ob-diff` | `src/rules.rs:107` | `GENERIC` | `26 words` | `Generic words ignored by key normalisation` | `dev` | `low` | `keep` |  | `tuned heuristic list` |
| `ob-diff` | `src/rules.rs:200` | `DOCS_EXT` | `md,mdx,markdown,rst,adoc` | `Extensions counted as documentation` | `user` | `low` | `configurable` | `diff.docs.extensions` | `list` |
| `ob-diff` | `src/rules.rs:202` | `INSTRUCTION_FILES` | `claude.md,agents.md,skill.md,gemini.md,copilot-instructions.md` | `Agent instruction files (never docs)` | `user` | `low` | `configurable` | `diff.docs.instruction-files` | `list; new agents add names` |
| `ob-diff` | `src/rules.rs:210` | `INSTRUCTION_DIRS` | `skills,.claude,.agents,.cursor,prompt,prompts,commands,agents,rules` | `Agent instruction dirs (never docs)` | `user` | `low` | `configurable` | `diff.docs.instruction-dirs` | `list` |
| `ob-diff` | `src/render.rs:13` | `MAX_WHOLE_FILE_LINES` | `20` | `Max lines before whole-file view collapses` | `user` | `low` | `configurable` | `diff.render.max-whole-file-lines` |  |
| `ob-diff` | `src/render.rs:22` | `CONTEXT_LINES` | `2` | `Context lines around hunks` | `user` | `low` | `configurable` | `diff.render.context-lines` |  |
| `ob-diff` | `src/render.rs:23` | `MAX_TARGETS` | `4` | `Max rename targets listed` | `user` | `low` | `configurable` | `diff.render.max-targets` |  |
| `ob-diff` | `src/render.rs:15` | `DIM/BOLD/RED/GREEN/CYAN/RESET` | `ANSI SGR codes` | `Diff colours` | `user` | `low` | `configurable` | `diff.render.colors` | `map role -> sgr; honour NO_COLOR` |
| `ob-diff` | `src/render.rs:84` | `glyphs` | `U+2212, U+22EF, U+2192, U+2500` | `Minus/ellipsis/arrow/rule glyphs` | `user` | `low` | `configurable` | `diff.render.glyphs` | `map role -> string (ascii fallback)` |
| `ob-diff` | `src/stats.rs:102` | `200_i128` | `200` | `Rounding constant in percent calc` | `nobody` | `low` | `keep` |  | `math` |
| `ob-diff` | `src/js.rs:7` | `JS whitespace set` | `Unicode ws code points` | `JS trim semantics` | `nobody` | `high` | `keep` |  | `protocol: parity with JS trim` |
| `ob-diff` | `examples/bench.rs:11` | `BUDGET_MS` | `20.0` | `Bench budget` | `dev` | `low` | `keep` |  | `bench example only` |
| `ob-recommend` | `src/proposal.rs:14` | `MAX_PER_FILE` | `3` | `Comments proposed per file` | `user` | `low` | `configurable` | `recommend.max-per-file` |  |
| `ob-recommend` | `src/family.rs:12` | `SLASHES` | `ts,tsx,js,...,rs,go,java,css,proto` | `Extensions using // comments` | `user` | `low` | `configurable` | `recommend.comment-styles` | `list of {style: slash, exts: [...]}; shared shape with diff.languages` |
| `ob-recommend` | `src/family.rs:17` | `HASH` | `sh,py,rb,nix,yml,toml,...,dockerfile,makefile` | `Extensions using # comments` | `user` | `low` | `configurable` | `recommend.comment-styles` | `same list, style: hash` |
| `ob-recommend` | `src/family.rs:40` | `HTML` | `html,htm,xml,md,mdx,svg` | `Extensions using <!-- --> comments` | `user` | `low` | `configurable` | `recommend.comment-styles` | `same list, style: html` |
| `ob-recommend` | `src/family.rs:41` | `DASHES` | `sql,lua,hs,elm` | `Extensions using -- comments` | `user` | `low` | `configurable` | `recommend.comment-styles` | `same list, style: dashes` |
| `ob-recommend` | `src/lib.rs:22` | `USAGE` | `usage text` | `CLI help` | `nobody` | `low` | `keep` |  | `format only` |
| `ob-recommend` | `src/text.rs:22` | `(U+2028, "")` | `JS line-sep handling` | `JS trim parity` | `nobody` | `high` | `keep` |  | `protocol: JS parity` |
| `ob-apps` | `src/stop.rs:10` | `STOP_GRACE_MS` | `5_000` | `Wait after SIGTERM before SIGKILL` | `user` | `low` | `configurable` | `apps.stop-grace` | `duration 5s; per-app override via app spec` |
| `ob-apps` | `src/stop.rs:11` | `KILL_GRACE_MS` | `2_000` | `Wait after SIGKILL` | `dev` | `low` | `configurable` | `apps.kill-grace` | `duration 2s` |
| `ob-apps` | `src/stop.rs:12` | `STOP_POLL_MS` | `50` | `Poll interval while stopping` | `dev` | `low` | `keep` |  | `internal poll` |
| `ob-apps` | `src/host.rs:108` | `127.0.0.1` | `loopback host` | `Host for port-free check` | `operator` | `med` | `keep` |  | `security-boundary: loopback only` |
| `ob-apps` | `src/host.rs:117` | `tcp ready connect timeout` | `1s` | `Timeout of TCP readiness probe` | `user` | `low` | `configurable` | `apps.ready.connect-timeout` | `duration` |
| `ob-apps` | `src/host.rs:225` | `http ready connect timeout` | `1s` | `Timeout of HTTP readiness connect` | `user` | `low` | `configurable` | `apps.ready.connect-timeout` | `same key as tcp` |
| `ob-apps` | `src/host.rs:228` | `http ready read/write timeout` | `1s` | `Timeout of HTTP readiness io` | `user` | `low` | `configurable` | `apps.ready.io-timeout` | `duration` |
| `ob-apps` | `src/host.rs:207` | `http:// scheme only` | `http://` | `Readiness URL scheme` | `nobody` | `med` | `keep` |  | `invariant: probes local plain http` |
| `ob-apps` | `src/spec.rs:117` | `.overbridge/apps/<repo>` | `dir layout` | `App record dir` | `nobody` | `low` | `keep` |  | `format: on-disk layout shared with TS` |
| `ob-apps` | `src/spec.rs:122` | `{id}.json / {id}.log` | `record/log file names` | `App record files` | `nobody` | `low` | `keep` |  | `format: on-disk layout` |
| `ob-apps` | `src/spec.rs:17` | `apps[].ports / port / ready` | `per-app spec in repo config` | `App command, ports, readiness` | `user` | `low` | `configurable` | `apps.apps` | `already configurable (repo config apps list)` |
| `ob-history` | `src/summary/mod.rs:16` | `AWAY_AFTER_MS` | `30 min` | `gap between turns counted as away not waiting` | `user` | `low` | `configurable` | `history.away-after` | `duplicate of stages.rs:42; unify` |
| `ob-history` | `src/stages.rs:42` | `AWAY_AFTER_MS` | `30 min` | `same away threshold (dup)` | `user` | `low` | `configurable` | `history.away-after` | `one key for both copies` |
| `ob-history` | `src/summary/mod.rs:19` | `BLOCKING_NOTICES` | `permission_prompt,elicitation_dialog` | `notification types counted as blocked on user` | `dev` | `med` | `keep` |  | `invariant: Claude Code notification type names` |
| `ob-history` | `src/stages.rs:45` | `BLOCKING_NOTICES` | `permission_prompt,elicitation_dialog` | `dup of summary const` | `dev` | `med` | `delete` |  | `duplicate; keep one copy` |
| `ob-history` | `src/summary/mod.rs:22` | `QUESTION_TOOLS` | `AskUserQuestion,ExitPlanMode` | `tools that wait on the user` | `operator` | `low` | `configurable` | `history.question-tools: [{tool}]` | `list of objects; new tools need no code change` |
| `ob-history` | `src/stages.rs:48` | `QUESTION_TOOLS` | `AskUserQuestion,ExitPlanMode` | `dup of summary const` | `operator` | `low` | `delete` |  | `duplicate; keep one copy` |
| `ob-history` | `src/stages.rs:18` | `STAGE_ORDER` | `17 stages unknown..merged` | `lifecycle stage order of perf tab` | `nobody` | `med` | `keep` |  | `invariant: stage names written by other crates` |
| `ob-history` | `src/stages.rs:15` | `UNKNOWN_STAGE` | `unknown` | `fallback stage` | `nobody` | `low` | `keep` |  | `invariant` |
| `ob-history` | `src/stages.rs:39` | `MERGED` | `merged` | `terminal stage` | `nobody` | `low` | `keep` |  | `invariant` |
| `ob-history` | `src/series.rs:20` | `MACHINE_KEY` | `@machine` | `store pseudo-workspace key for machine samples` | `nobody` | `high` | `keep` |  | `format-version: on-disk layout` |
| `ob-history` | `src/series.rs:22` | `LIMITS_KEY` | `@limits` | `store key for limit samples` | `nobody` | `high` | `keep` |  | `format-version: on-disk layout` |
| `ob-history` | `src/perf.rs:25` | `ENGINE_KEY` | `@engine` | `store key for engine errors` | `nobody` | `high` | `keep` |  | `format-version: on-disk layout` |
| `ob-history` | `src/series.rs:24` | `SERIES_BUCKETS` | `60` | `sparkline bucket count` | `user` | `low` | `configurable` | `history.series.buckets` | `display only` |
| `ob-history` | `src/series.rs:25` | `FIVE_HOUR_SECS` | `5h` | `session limit window length` | `nobody` | `med` | `keep` |  | `protocol: Anthropic limit window; dup in usage_view.rs:16` |
| `ob-history` | `src/series.rs:26` | `WEEK_SECS` | `7d` | `weekly limit window length` | `nobody` | `med` | `keep` |  | `protocol: Anthropic limit window; dup in usage_view.rs:17` |
| `ob-history` | `src/usage_view.rs:208` | `WINDOWS` | `fiveHour/session 5h, weekly/weekly 7d` | `limit window labels and lengths` | `nobody` | `med` | `keep` |  | `protocol; same as above` |
| `ob-history` | `src/series.rs:27` | `DAY_MS` | `86400000` | `ms per day` | `nobody` | `low` | `keep` |  | `invariant; dup of perf.rs:22` |
| `ob-history` | `src/series.rs:28` | `PRESSURE_PSI_MEMORY` | `10.0` | `memory PSI that counts as machine under pressure` | `operator` | `low` | `configurable` | `history.pressure.psi-memory` | `per-machine tuning` |
| `ob-history` | `src/series.rs:29` | `PRESSURE_PSI_CPU` | `50.0` | `CPU PSI pressure threshold` | `operator` | `low` | `configurable` | `history.pressure.psi-cpu` |  |
| `ob-history` | `src/series.rs:30` | `PRESSURE_PSI_IO` | `50.0` | `IO PSI pressure threshold` | `operator` | `low` | `configurable` | `history.pressure.psi-io` |  |
| `ob-history` | `src/series.rs:31` | `PRESSURE_MEM_PERCENT` | `90.0` | `mem-used percent pressure threshold (no PSI)` | `operator` | `low` | `configurable` | `history.pressure.mem-percent` |  |
| `ob-history` | `src/series.rs:315` | `PUNCT` | `_-,;:!?.'"()[]{}@*/\&#%'^+<=>\|~$` | `sort order of punctuation (JS localeCompare parity)` | `nobody` | `low` | `keep` |  | `invariant: parity with TS sort; dup in repos.rs:153, reclaims.rs:30` |
| `ob-history` | `src/series.rs:487` | `WEEKDAYS` | `sun..sat` | `weekday labels` | `nobody` | `low` | `keep` |  | `invariant` |
| `ob-history` | `src/perf.rs:15` | `WINDOWS` | `1h,24h,7d,all` | `time windows the perf tab cycles through` | `user` | `low` | `configurable` | `history.perf.windows: [{label, span}]` | `list of objects; span as duration e.g. 24h` |
| `ob-history` | `src/views.rs:30` | `VIEWS` | `26 --by view names` | `accepted --by values` | `nobody` | `low` | `keep` |  | `invariant: CLI surface` |
| `ob-history` | `src/views.rs:37` | `PORTED` | `17 view names` | `views folded in Rust` | `dev` | `low` | `delete` |  | `migration shim; goes when TS history is removed` |
| `ob-history` | `src/views.rs:43` | `DEFAULT_USAGE_GAP_MS` | `150000` | `usage gap when no config` | `operator` | `low` | `configurable` | `history.usage.gap` | `already configurable via perf.usage-interval-seconds (gapMsFor(60)); derive instead` |
| `ob-history` | `src/call_views.rs:14` | `CALL_VIEWS` | `8 call-view names` | `call-based views` | `nobody` | `low` | `keep` |  | `invariant: CLI surface` |
| `ob-history` | `src/call_views.rs:552` | `CHECK_LABEL` | `overbridge check` | `label that marks check calls` | `nobody` | `low` | `keep` |  | `invariant: matches command name; dup in blocked.rs:15` |
| `ob-history` | `src/review_report.rs:15` | `NEVER_MIN_RUNS` | `5` | `runs before a reviewer is called useless` | `user` | `low` | `configurable` | `history.reviews.never-min-runs` | `feeds audit-reviews advice` |
| `ob-history` | `src/review_report.rs:18` | `DROPPED` | `duplicate,copilot-duplicate,style-dropped` | `finding outcomes counted as dropped` | `dev` | `med` | `keep` |  | `invariant: outcome vocabulary written by review panel` |
| `ob-history` | `src/human.rs:8` | `BUCKET_LIMITS` | `20,100,500,2000 chars` | `prompt length histogram buckets` | `user` | `low` | `configurable` | `history.prompts.buckets: [{max}]` | `list` |
| `ob-history` | `src/usage_view.rs:15` | `BLOCKS` | `▁..█` | `sparkline glyphs` | `user` | `low` | `configurable` | `history.glyphs.spark` | `glyph list; terminal font dependent` |
| `ob-history` | `src/queue.rs:9` | `CAUSES` | `8 wait causes with labels` | `queue wait cause keys and labels` | `nobody` | `low` | `keep` |  | `protocol: keys written by queue; labels cosmetic; dup pressure.rs:10` |
| `ob-history` | `src/pressure.rs:10` | `CAUSES` | `8 cause keys` | `wait cause order` | `nobody` | `low` | `keep` |  | `protocol` |
| `ob-history` | `src/reviews.rs:12` | `REVIEW_CACHE_PANELS` | `300` | `review panels kept in cached view` | `operator` | `low` | `configurable` | `history.reviews.cache-panels` | `memory/latency tradeoff` |
| `ob-history` | `src/reviews.rs:14` | `MATCH_WINDOW_MS` | `20000` | `window matching reviewer result to subagent stop` | `nobody` | `med` | `keep` |  | `invariant: heuristic tied to panel timing` |
| `ob-history` | `src/reviews.rs:16` | `PANEL_LOOKBACK_MS` | `45 min` | `subagent stop lookback from aggregate` | `operator` | `low` | `configurable` | `history.reviews.panel-lookback` | `slow panels may exceed` |
| `ob-history` | `src/reviews.rs:18` | `TRIGGER_LOOKBACK_MS` | `3h` | `Skill call lookback from aggregate` | `operator` | `low` | `configurable` | `history.reviews.trigger-lookback` |  |
| `ob-history` | `src/calls.rs:14` | `OPEN_MAX_MS` | `600000` | `open call older than this counts as interrupted` | `operator` | `low` | `configurable` | `history.calls.open-max` | `10 min` |
| `ob-history` | `src/calls.rs:17` | `TEXT_LIMIT` | `200` | `newest calls listed in text` | `user` | `low` | `configurable` | `history.calls.text-limit` |  |
| `ob-history` | `src/hooks.rs:19` | `OFFENDERS` | `10` | `slowest hooks listed` | `user` | `low` | `configurable` | `history.hooks.offenders` |  |
| `ob-history` | `src/store.rs:36` | `KINDS` | `18 record kinds` | `record kinds in store` | `nobody` | `high` | `keep` |  | `format-version: on-disk record kinds` |
| `ob-history` | `src/prices.rs:47` | `PER_MILLION` | `1000000` | `price per million tokens divisor` | `nobody` | `low` | `keep` |  | `invariant; prices themselves already in root config (prices)` |
| `ob-history` | `src/export/mod.rs:31` | `EXPORT_VERSION` | `1.0` | `export format version` | `nobody` | `high` | `keep` |  | `format-version` |
| `ob-history` | `src/export/mod.rs:33` | `SCOPE_NAME` | `overbridge.stats` | `OTel-style scope name` | `nobody` | `high` | `keep` |  | `protocol` |
| `ob-history` | `src/main.rs:17` | `NOT_PORTED` | `3` | `exit code for not-ported views` | `nobody` | `low` | `keep` |  | `protocol: exit-code contract with TS dispatcher` |
| `ob-history` | `src/main.rs:72` | `OVERBRIDGE_ROOT / HOME/workspaces` | `env var; default ~/workspaces` | `workspaces root` | `user` | `med` | `keep` |  | `env var is the shared root scheme; default root path already resolved elsewhere` |
| `ob-history` | `src/error.rs:10` | `USAGE` | `usage string` | `CLI usage text` | `nobody` | `low` | `keep` |  | `format` |
| `ob-history` | `src/pr_view.rs:9` | `NO_PRS` | `message` | `empty-state text` | `nobody` | `low` | `keep` |  | `cosmetic string` |
| `ob-history` | `src/usage_view.rs:12` | `NO_MACHINE_SAMPLES` | `message` | `empty-state text` | `nobody` | `low` | `keep` |  | `cosmetic string` |
| `ob-history-native` | `src/lib.rs:38` | `DEFAULT_USAGE_INTERVAL_SECONDS` | `60` | `usage sample interval default` | `operator` | `low` | `configurable` | `history.usage.interval` | `already configurable: perf.usage-interval-seconds; becomes history.usage.interval as duration` |
| `ob-history-native` | `src/lib.rs:40` | `DEFAULT_IDLE_DAYS` | `7` | `idle workspace days default` | `user` | `low` | `configurable` | `history.idle-after` | `already configurable: perf.idle-days` |
| `ob-history-native` | `src/lib.rs:42` | `USAGE_PASS_MS` | `10000` | `server samples at least this often (floor on interval)` | `nobody` | `med` | `keep` |  | `invariant: floor tied to server sampler cadence` |
| `ob-history-native` | `src/lib.rs:44` | `GAP_INTERVALS` | `2.5` | `intervals apart before a sample gap breaks a stretch` | `operator` | `low` | `configurable` | `history.usage.gap-intervals` |  |
| `ob-history-native` | `src/export_cmd.rs:26` | `GH_LIMIT` | `30s` | `timeout of each gh call in export/link reads` | `operator` | `med` | `configurable` | `history.export.gh-timeout` | `slow networks` |
| `ob-history-native` | `src/links.rs:396` | `PR_FIELDS` | `mergedAt,createdAt,url,state,...` | `gh pr view --json fields` | `nobody` | `med` | `keep` |  | `invariant: fields the link record needs` |
| `ob-history-native` | `src/export_cmd.rs:260` | `export/overbridge-stats.jsonl` | `path under meta` | `default export file` | `user` | `low` | `configurable` | `history.export.path` | `also --out flag` |
| `ob-history-native` | `src/export_cmd.rs:129` | `export/status.json` | `file name` | `export status file` | `nobody` | `low` | `keep` |  | `format: on-disk layout` |
| `ob-history-native` | `src/links.rs:63` | `meta/links/<ws>.json, top/<ws>.json, pr-green.json` | `file layouts` | `state file names` | `nobody` | `med` | `keep` |  | `format-version: shared with obd and TS` |
| `ob-history-native` | `src/lib.rs:152` | `state.json, history/, usage-history/, engine-errors/` | `file layout` | `meta layout` | `nobody` | `high` | `keep` |  | `format-version: shared on-disk layout` |
| `ob-history-native` | `src/export_cmd.rs:290` | `OVERBRIDGE_VERSION` | `env var name` | `version stamped in export` | `nobody` | `low` | `keep` |  | `build-injected env, not a tunable` |
| `ob-proto` | `src/gui.rs:54` | `SCHEMA_VERSION` | `1` | `GUI protocol schema version` | `nobody` | `high` | `keep` |  | `protocol / format-version` |
| `ob-proto` | `src/tools.rs:7` | `TABLE_JSON` | `include_str native-tools.json` | `native tool table` | `dev` | `med` | `keep` |  | `protocol: generated table; not config` |
| `ob-meter` | `src/lib.rs:9` | `CHILDREN, GH, FAILED statics` | `atomics` | `per-process job counters` | `nobody` | `low` | `keep` |  | `runtime state, not tunables` |
| `ob-turn` | `src/diffcache.rs:16` | `MIN_CONTEXT` | `3` | `git diff -U context lines for cached focused diffs` | `user` | `low` | `configurable` | `turn.diff.context` | `part of cache key` |
| `ob-turn` | `src/diffcache.rs:19` | `CACHE_MAX_AGE` | `3 days` | `prune age for cached diffs` | `operator` | `low` | `configurable` | `turn.diff.cache-max-age` | `should exceed ring lifetime` |
| `ob-turn` | `src/context.rs:15` | `MAX_CALLS` | `400` | `tool calls kept in context view` | `operator` | `low` | `configurable` | `turn.context.max-calls` |  |
| `ob-turn` | `src/context.rs:16` | `MAX_LOADS` | `100` | `context loads kept` | `operator` | `low` | `configurable` | `turn.context.max-loads` |  |
| `ob-turn` | `src/context.rs:17` | `MAX_SRC` | `160` | `chars of a load source path shown (tail kept)` | `user` | `low` | `configurable` | `turn.context.max-src-chars` |  |
| `ob-turn` | `src/context.rs:20` | `FILE_TOOLS` | `Read,Edit,Write,MultiEdit,NotebookEdit,Glob,Grep` | `tools whose result carries nested memory files` | `operator` | `med` | `configurable` | `turn.context.file-tools: [{tool}]` | `list of objects; new Claude tools need no code change` |
| `ob-turn` | `src/context.rs:306` | `KINDS` | `3 load kinds` | `load kind names` | `nobody` | `low` | `keep` |  | `invariant: format` |
| `ob-turn` | `src/usage.rs:14` | `FRESH_TRANSCRIPT_BYTES` | `256 KiB` | `transcript size read in full vs tail` | `operator` | `low` | `configurable` | `turn.usage.fresh-transcript-size` | `size type 256KiB` |
| `ob-turn` | `src/usage.rs:17` | `MAX_READ_BYTES` | `8 MiB` | `cap on transcript bytes read for usage` | `operator` | `med` | `configurable` | `turn.usage.max-read-size` | `memory bound` |
| `ob-turn` | `src/snapshot.rs:24` | `SNAPSHOT_BUDGET` | `15s` | `total time budget for a turn snapshot` | `operator` | `med` | `configurable` | `turn.snapshot.budget` | `hook latency` |
| `ob-turn` | `src/snapshot.rs:27` | `GIT_TIMEOUT` | `10s` | `timeout per git call in snapshot` | `operator` | `med` | `configurable` | `turn.snapshot.git-timeout` | `large repos` |
| `ob-turn` | `src/snapshot.rs:30` | `NO_SNAPSHOT_ENV` | `OVERBRIDGE_NO_TURN_SNAPSHOT` | `env kill switch for snapshots` | `user` | `low` | `configurable` | `turn.snapshot.enabled` | `feature gate; keep env as override per OVERBRIDGE_<SECTION>_<KEY> (OVERBRIDGE_TURN_SNAPSHOT_ENABLED)` |
| `ob-turn` | `src/ring.rs:15` | `PROMPT_TITLE_CHARS` | `200` | `prompt chars kept as turn title` | `user` | `low` | `configurable` | `turn.ring.title-chars` |  |
| `ob-turn` | `src/ring.rs:18` | `TURN_RING_MAX` | `20` | `turns kept per workspace ring` | `user` | `low` | `configurable` | `turn.ring.max-turns` | `disk vs history depth` |
| `ob-turn` | `src/ring.rs:21` | `TURN_CLOCK_SKEW_MS` | `2000` | `tolerated clock skew matching turns` | `nobody` | `med` | `keep` |  | `invariant: heuristic` |
| `ob-turn` | `src/ring.rs:24` | `MAX_TURN_FILES` | `100` | `files listed per turn` | `user` | `low` | `configurable` | `turn.ring.max-files` |  |
| `ob-turn` | `src/ring.rs:268` | `TAG` | `<task-notification` | `prefix marking automated prompts` | `nobody` | `med` | `keep` |  | `protocol: Claude Code transcript markup` |
| `ob-turn` | `src/ring.rs:57` | `meta/turn/<ws>.ring.json` | `file layout` | `ring file name` | `nobody` | `med` | `keep` |  | `format-version: shared on-disk layout` |
| `ob-turn` | `src/snapshot.rs:320` | `core.quotepath=off` | `git -c flag` | `git output encoding for file names` | `nobody` | `med` | `keep` |  | `invariant: parsing depends on it` |
| `ob-ids` | `src/rules.rs:5` | `NAME_MAX` | `100` | `max workspace/repo name length` | `nobody` | `high` | `keep` |  | `security-boundary: ids reach paths and shell; changing breaks stored ids` |
| `ob-ids` | `src/rules.rs:6` | `BRANCH_MAX` | `255` | `max branch name length` | `nobody` | `high` | `keep` |  | `security-boundary / git ref limit` |
| `ob-ids` | `src/rules.rs:7` | `SESSION_MAX` | `128` | `max session id length` | `nobody` | `high` | `keep` |  | `security-boundary` |
| `ob-ids` | `src/rules.rs:36` | `allowed id chars [A-Za-z0-9._-]` | `char class` | `id charset` | `nobody` | `high` | `keep` |  | `security-boundary: path/shell safety` |
| `ob-units` | `src/percent.rs:34` | `100 multiplier / above-100 check` | `100` | `percent bounds` | `nobody` | `low` | `keep` |  | `invariant` |
| `ob-testkit` | `src/lib.rs:21` | `proto/fixtures` | `path` | `fixture dir` | `dev` | `low` | `keep` |  | `test-only helper` |
| `ob-smoke` | `src/lib.rs:1` | `whole crate` |  | `dependency smoke test; self-declares delete` | `dev` | `low` | `delete` |  | `doc says delete once real crates exercise deps; no tunables` |
| `ob-work` | `src/repo_unlock.rs:17` | `LOCK_NAME` | `index.lock` | `git lock file name treated as stale` | `nobody` | `high` | `keep` |  | `invariant: git fixed name` |
| `ob-work` | `src/repo_unlock.rs:19` | `LOCK_MIN_AGE_MS` | `60000` | `age before an index.lock is deemed stale and removed` | `operator` | `med` | `configurable` | `work.repo-unlock.min-lock-age` | `safety vs. self-heal speed` |
| `ob-work` | `src/repo_unlock.rs:20` | `GIT_ENV_NAMES / GIT_PATH_OPTIONS` | `4 env names, -C/--git-dir/--work-tree` | `git vars parsed to find lock owner` | `nobody` | `high` | `keep` |  | `invariant: git CLI surface` |
| `ob-work` | `src/repo_unlock.rs:27` | `COMMAND_PREVIEW_CHARS` | `60` | `chars of command shown in unlock message` | `nobody` | `low` | `keep` |  | `cosmetic` |
| `ob-work` | `src/registry.rs:42` | `CLONE_LIMIT` | `600s` | `timeout for git clone of a registered repo` | `user` | `low` | `configurable` | `work.git.clone-timeout` | `big repos / slow links` |
| `ob-work` | `src/registry.rs:43` | `GIT_LIMIT` | `120s` | `timeout for registry git calls` | `operator` | `low` | `configurable` | `work.git.timeout` |  |
| `ob-work` | `src/git.rs:12` | `LIMIT` | `10s` | `default git command timeout` | `operator` | `low` | `configurable` | `work.git.quick-timeout` |  |
| `ob-work` | `src/git.rs:86` | `WIDE_LIMIT` | `120s` | `timeout for wide git queries` | `operator` | `low` | `configurable` | `work.git.wide-timeout` | `merge with work.git.timeout` |
| `ob-work` | `src/scratch_tree.rs:21` | `GIT_LIMIT` | `120s` | `scratch-tree git timeout` | `operator` | `low` | `configurable` | `work.git.timeout` | `duplicate of registry GIT_LIMIT: share one key` |
| `ob-work` | `src/scratch_tree.rs:17` | `MAX_SCRATCH_TREES` | `5` | `scratch worktrees kept before oldest pruned` | `user` | `low` | `configurable` | `work.scratch-tree.max` | `disk use` |
| `ob-work` | `src/scratch_tree.rs:19-20` | `MAX_REV_LENGTH/SHORT_SHA_LENGTH` | `200 / 8` | `rev length bound; sha abbreviation in names` | `nobody` | `low` | `keep` |  | `input sanity / cosmetic` |
| `ob-work` | `src/silence.rs:22` | `MAX_AGE_MS` | `600000` | `how fresh a silence scan stamp must be` | `operator` | `med` | `configurable` | `work.silence.max-age` |  |
| `ob-work` | `src/silence.rs:538` | `SCAN_TIMEOUT` | `180s` | `silence scan run limit (also hard-coded 180 in ob/src/main.rs:350)` | `operator` | `low` | `configurable` | `work.silence.scan-timeout` | `two copies of 180` |
| `ob-work` | `src/pr_context.rs:22-26` | `BODY_CUT/HUNK_LINES/TAIL_LINES` | `600 / 8 / 40` | `PR context: body chars, diff hunk lines, log tail lines fed to agent` | `user` | `low` | `configurable` | `work.pr-context.{body-cut,hunk-lines,tail-lines}` | `agent context budget` |
| `ob-work` | `src/pr_checks.rs:19` | `GH_LIMIT` | `60s` | `gh call timeout for checks` | `operator` | `low` | `configurable` | `work.gh.timeout` |  |
| `ob-work` | `src/ship/real.rs:18` | `LIMIT` | `60s` | `ship git/gh timeout` | `operator` | `low` | `configurable` | `work.gh.timeout` | `merge into one gh/git limit` |
| `ob-work` | `src/review/post.rs:22` | `GH_LIMIT` | `30s` | `timeout posting review` | `operator` | `low` | `configurable` | `work.gh.post-timeout` |  |
| `ob-work` | `src/item/pm/mod.rs:22` | `LIMIT` | `60s` | `project-management CLI call timeout` | `operator` | `low` | `configurable` | `work.item.pm-timeout` |  |
| `ob-work` | `src/item/pm/mod.rs:25` | `LINEAGE_MAX` | `5` | `item parent-chain depth shown` | `user` | `low` | `configurable` | `work.item.lineage-max` |  |
| `ob-work` | `src/item/pm/mod.rs:28` | `SLUG_MAX` | `40` | `branch slug length from item title` | `user` | `low` | `configurable` | `work.item.slug-max` | `branch-name style` |
| `ob-work` | `src/item/brief.rs:13-16` | `BODY_MAX_CHARS/PRS_PER_HEAD/PRS_PER_SEARCH` | `4000 / 5 / 10` | `item brief size caps` | `user` | `low` | `configurable` | `work.item.brief.{body-max,prs-per-head,prs-per-search}` | `agent context budget` |
| `ob-work` | `src/item/mod.rs:37-48` | `VALUE_OPTIONS/FLAG_OPTIONS` | `arg names` | `CLI option lists` | `nobody` | `low` | `keep` |  | `CLI grammar` |
| `ob-work` | `src/ship/hook.rs:13` | `MIN_LINT_STAGED` | `[12,5,0]` | `minimum lint-staged version supporting --diff` | `nobody` | `med` | `keep` |  | `invariant: tool feature floor` |
| `ob-work` | `src/ship/hook.rs:16` | `LINT_STAGED_RUN` | `lint-staged --diff={base}...HEAD` | `command the ship hook runs` | `operator` | `med` | `configurable` | `work.ship.hooks: [{name,run}]` | `list of hook commands` |
| `ob-work` | `src/ship/hook.rs:19` | `FRAMEWORK_MARK` | `File generated by pre-commit...` | `detects pre-commit generated hook` | `nobody` | `low` | `keep` |  | `invariant: third-party marker` |
| `ob-work` | `src/pr_thread/mod.rs:26-30` | `MAX_BODY/BODY_FILE_MAX/SEPARATOR` | `65536 / 262144 / " "` | `GitHub comment body size bound` | `nobody` | `med` | `keep` |  | `protocol: GitHub limit 65536` |
| `ob-work` | `src/pr_thread/mod.rs:33-37` | `THREAD_QUERY/REPLY/RESOLVE` | `GraphQL strings` | `GitHub API queries` | `nobody` | `high` | `keep` |  | `protocol` |
| `ob-work` | `src/pr_thread/facts.rs:8` | `REPLY_MARKER` | `<!-- overbridge:audited-reply -->` | `marker identifying audited bot replies` | `nobody` | `high` | `keep` |  | `format-version: persisted in PR comments` |
| `ob-work` | `src/audited.rs:15` | `MAX_HISTORY_BYTES` | `4 MiB` | `audited-reply history file cap` | `operator` | `low` | `configurable` | `work.audited.max-history` | `size type 4MiB` |
| `ob-work` | `src/review/facts.rs:12` | `VERSION` | `2` | `review facts schema version` | `nobody` | `high` | `keep` |  | `format-version` |
| `ob-work` | `src/review/facts.rs:114-116` | `retry tuning` | `2s / 10s / 10ms` | `facts fetch backoff` | `operator` | `low` | `configurable` | `work.review.retry` | `group as {initial,max,step}` |
| `ob-work` | `src/app/mod.rs:24-26` | `EXPLORE_TAB/READY_TIMEOUT_MS/POLL_MS` | `@explore / 60000 / 250` | `explore app tab name, ready wait, poll` | `operator` | `low` | `configurable` | `work.app.{ready-timeout,poll}` | `tab name keep (matches ob-life ORCHESTRATION)` |
| `ob-work` | `src/phase.rs:12` | `PHASES` | `plan, implement, mob-review` | `skill phases the ext hooks can attach to` | `user` | `med` | `configurable` | `work.skill.phases: [{name}]` | `list so skills can add phases; pairs with ob-cli ext` |
| `ob-work` | `src/skill.rs:14` | `REQUIRED_SKILLS` | `["gh-stack"]` | `skills required before work` | `operator` | `med` | `configurable` | `work.skill.required: [{name}]` | `duplicated in ob-ws/src/agy.rs:30` |
| `ob-work` | `src/skill.rs:17` | `DEFAULT_CONFIG_KEYS` | `["project-management.name"]` | `config keys a skill begin always prints` | `dev` | `low` | `keep` |  | `internal wiring` |
| `ob-work` | `src/skills/mod.rs:95-114` | `NOT_SIBLINGS/PERSONA_SECTIONS/GUARD_KEYS` | `7/6/10 name lists` | `skills lint rules (persona section names, guard keys)` | `dev` | `low` | `keep` |  | `arch/lint-ceiling: lint policy matches mob-review panel` |
| `ob-work` | `src/decor_text.rs:7-16` | `MAX_ERROR_COLS/BADGES/BADGE_COLS/GROUP_COLS/FIELDS/FIELD_NAME_COLS/FIELD_COLS` | `200/4/32/24/3/12/16` | `decorator output display limits` | `user` | `low` | `configurable` | `work.decorators.display.*` | `sidebar width dependent` |
| `ob-work` | `src/decor_text.rs:18` | `COLORS` | `red green yellow blue purple cyan grey` | `allowed decorator colour names` | `nobody` | `low` | `keep` |  | `protocol: decorator contract` |
| `ob-work` | `src/decorators_run.rs:29-31` | `STALE_LOCK_MARGIN_MS/RUN_MARGIN_MS` | `30000 / 15000` | `lock takeover margin; detached run margin` | `operator` | `med` | `configurable` | `work.decorators.{stale-lock-margin,run-margin}` |  |
| `ob-work` | `src/decorators_run.rs:33-35` | `DRAIN/KILL_GRACE` | `200ms / 5s` | `pipe drain after exit; TERM to KILL gap` | `operator` | `low` | `configurable` | `work.decorators.{drain,kill-grace}` |  |
| `ob-work` | `src/decorators_run.rs:37-38` | `MAX_OUTPUT_BYTES/MAX_STDERR_BYTES` | `256KiB / 16KiB` | `decorator output caps` | `operator` | `low` | `configurable` | `work.decorators.{max-output,max-stderr}` |  |
| `ob-work` | `src/decorators_run.rs:40` | `TIMED_OUT_CODE` | `124` | `exit code for timeout` | `nobody` | `low` | `keep` |  | `protocol: timeout(1)` |
| `ob-work` | `src/decorators_run.rs:41` | `OWNER_FILE` | `owner.json` | `decorator lock owner file` | `nobody` | `low` | `keep` |  | `format` |
| `ob-work` | `src/decorators_run.rs:44` | `PANES` | `workspaces->sidebar, tickets->Tickets, prs->Pull Requests` | `decorator list to pane map` | `nobody` | `med` | `keep` |  | `protocol: fixed panes` |
| `ob-work` | `src/diff.rs:12` | `RECENT_MAX` | `30` | `recent diff entries shown` | `user` | `low` | `configurable` | `work.diff.recent-max` |  |
| `ob-work` | `src/ahead.rs:16` | `MAX_SUBJECTS` | `10` | `commit subjects shown in ahead summary` | `user` | `low` | `configurable` | `work.ahead.max-subjects` |  |
| `ob-work` | `src/pr_act.rs:17` | `LIMIT` | `15m` | `timeout for prs act (merge/rerun)` | `operator` | `low` | `configurable` | `work.pr-act.timeout` |  |
| `ob-work` | `src/pr_act.rs:18` | `SETTINGS_TTL_MS` | `3600000` | `cache TTL of repo merge settings` | `operator` | `low` | `configurable` | `work.pr-act.settings-ttl` |  |
| `ob-work` | `src/pr_act.rs:19` | `ACTIONS` | `merge ready update rerun auto no-auto` | `action verbs` | `nobody` | `low` | `keep` |  | `CLI grammar` |
| `ob-work` | `src/ci/rerun.rs:14` | `RERUN_BUDGET` | `2` | `reruns of one check/commit before failure is real` | `user` | `med` | `configurable` | `work.ci.rerun-budget` | `also read in checkq/watch? likely overlaps; align with checkq` |
| `ob-work` | `src/ci/rerun.rs:17` | `KEPT_KEYS` | `200` | `rerun counter entries retained` | `dev` | `low` | `keep` |  | `housekeeping` |
| `ob-work` | `src/ci/rerun.rs:26` | `SETTLE` | `12 tries x 5000ms` | `wait for GitHub to show new attempt` | `operator` | `low` | `configurable` | `work.ci.settle.{tries,interval}` |  |
| `ob-work` | `src/ci/mod.rs:28` | `DEFAULT_TAIL` | `40` | `default log tail lines for ci logs` | `user` | `low` | `configurable` | `work.ci.log-tail` |  |
| `ob-work` | `src/ci/logs.rs:15` | `MAX_JOBS` | `5` | `failed jobs whose logs are fetched` | `user` | `low` | `configurable` | `work.ci.max-jobs` |  |
| `ob-work` | `src/diff_panel.rs:218; widths.rs:15` | `OVERBRIDGE_SESSION default` | `workspaces` | `tmux session name default` | `operator` | `med` | `configurable` | `work.session-name` | `also ob-life/host.rs:9; one shared definition (ob-mux)` |
| `ob-work` | `src/widths.rs:11` | `OVERBRIDGE_RENDER_STATS` | `env gate` | `render stats debug switch` | `dev` | `low` | `keep` |  | `debug env` |
| `ob-work` | `src/registry.rs:16` | `HEADER` | `repos.toml comment header` | `text only` | `nobody` | `low` | `keep` |  | `format text` |
| `ob-work` | `src/lib.rs:53; others` | `ROUTES/USAGE strings` | `command tables` | `CLI routing and usage` | `nobody` | `low` | `keep` |  | `arch: command table` |
| `ob-cli` | `src/top_json.rs:7-10` | `DEPTH/DIGITS` | `64 / 15` | `JSON depth guard and number precision` | `nobody` | `med` | `keep` |  | `invariant: JS number safety` |
| `ob-cli` | `src/prlist_rows/mod.rs:21; prlist_refresh.rs:55` | `SAFE` | `9007199254740991` | `JS MAX_SAFE_INTEGER (duplicated)` | `nobody` | `low` | `keep` |  | `protocol; dedupe candidate` |
| `ob-cli` | `src/prlist_rows/mod.rs:24` | `MAX_PAGE_SIZE` | `100` | `GraphQL page max` | `nobody` | `med` | `keep` |  | `protocol: GitHub page max 100` |
| `ob-cli` | `src/prlist_rows/mod.rs:27-33` | `PAGE_HEADROOM/REVIEW_PAGE_SIZE/MERGED_PAGE_SIZE` | `5 / 50 / 10` | `PR list page sizes; recent merged shown` | `user` | `low` | `configurable` | `prs.page.{review,merged,headroom}` | `merged count is user visible` |
| `ob-cli` | `src/prlist_rows/mod.rs:36-48` | `PR_FRAGMENT/PROBE_QUERY/REVIEW_FIELDS` | `GraphQL` | `GitHub queries` | `nobody` | `high` | `keep` |  | `protocol` |
| `ob-cli` | `src/prlist_refresh.rs:39-42` | `SYNC_LIMIT/ASYNC_LIMIT` | `15m / 30s` | `PR list refresh timeouts` | `operator` | `low` | `configurable` | `prs.refresh.{sync-timeout,async-timeout}` |  |
| `ob-cli` | `src/prlist_refresh.rs:45` | `FULL_MAX_AGE_MS` | `600000` | `age after which a full PR refresh is forced` | `user` | `low` | `configurable` | `prs.refresh.full-max-age` |  |
| `ob-cli` | `src/prlist_refresh.rs:48-49` | `PRS_PER_CALL/PARALLEL_CALLS` | `4 / 4` | `batch size, concurrency of GitHub reads` | `operator` | `med` | `configurable` | `prs.refresh.{batch,parallel}` | `rate limit` |
| `ob-cli` | `src/prlist_refresh.rs:52` | `USER_TTL_MS` | `3600000` | `cache TTL of viewer login` | `operator` | `low` | `configurable` | `prs.refresh.user-ttl` |  |
| `ob-cli` | `src/prlist_refresh.rs:918` | `OVERBRIDGE_NO_SERVER` | `env gate` | `skip daemon` | `dev` | `low` | `keep` |  | `test env` |
| `ob-cli` | `src/prlist_status.rs:98` | `RATE_LIMITED` | `rate limited by coderabbit.ai` | `text matched in bot comment to detect throttling` | `operator` | `med` | `configurable` | `prs.reviewers: [{login,kind,rate-limit-pattern}]` | `bot-specific pattern as list entry` |
| `ob-cli` | `src/worklist_jira.rs:12` | `DEFAULT_JQL` | `(sprint in openSprints() OR statusCategory = "In Progress")` | `Jira worklist query` | `user` | `low` | `configurable` | `worklist.jira.jql` | `may already be a config key; make default of it` |
| `ob-cli` | `src/worklist_jira.rs:15-18` | `PARENT_TTL_MS/EPIC_LOOKUPS` | `600000 / 2` | `epic cache TTL; parallel epic lookups` | `operator` | `low` | `configurable` | `worklist.jira.{parent-ttl,epic-lookups}` |  |
| `ob-cli` | `src/worklist_board.rs:17-20` | `RUN_LIMIT/MAX_PAGES` | `15m / 50` | `board refresh timeout, page cap` | `operator` | `low` | `configurable` | `worklist.board.{timeout,max-pages}` |  |
| `ob-cli` | `src/worklist_board.rs:309` | `BOARD_FIELDS` | `GraphQL` | `project board query` | `nobody` | `med` | `keep` |  | `protocol` |
| `ob-cli` | `src/worklist_values.rs:12` | `KEEP_MS` | `90d` | `how long cached worklist values are kept` | `user` | `low` | `configurable` | `worklist.keep` | `duration 90d` |
| `ob-cli` | `src/worklist.rs:17` | `STATUSES` | `todo in-progress blocked done` | `worklist status vocabulary` | `user` | `med` | `configurable` | `worklist.statuses: [{name,...}]` | `list; map to PM statuses` |
| `ob-cli` | `src/status.rs:227` | `READERS` | `8` | `parallel status readers` | `operator` | `low` | `configurable` | `cli.status.readers` |  |
| `ob-cli` | `src/git.rs:14,17` | `CHANGED_MAX / LIMIT` | `50 / 10s` | `changed files shown; git timeout` | `user` | `low` | `configurable` | `cli.git.{changed-max,timeout}` | `LIMIT duplicates ob-work git LIMIT` |
| `ob-cli` | `src/logs.rs:12-17` | `LEVELS/DEFAULT_TAIL_LINES/MAX_FILE_LINES` | `4 levels / 50 / 100000` | `log viewer levels, tail, read cap` | `user` | `low` | `configurable` | `cli.logs.{tail,max-lines}` | `LEVELS keep` |
| `ob-cli` | `src/native_tools.rs:160` | `BAN_DEFAULT_PERCENT` | `90.0` | `coverage percent at which a native tool is banned` | `user` | `med` | `configurable` | `cli.native-tools.ban-percent` |  |
| `ob-cli` | `src/native_tools.rs:9` | `TABLE` | `proto/native-tools.json` | `native tool table (include_str)` | `dev` | `med` | `keep` |  | `format: shipped data` |
| `ob-cli` | `src/ext.rs:13` | `REPO_EXT_DIR` | `.overbridge/ext` | `repo extension dir` | `user` | `med` | `configurable` | `cli.ext.dir` | `file name/location` |
| `ob-cli` | `src/help.rs:10` | `EXTERNAL_PREFIX` | `overbridge-` | `external subcommand prefix` | `nobody` | `med` | `keep` |  | `protocol` |
| `ob-cli` | `src/bun_hash.rs:6` | `SECRET` | `[u64;4]` | `bun hash seed to match TS` | `nobody` | `high` | `keep` |  | `protocol: must equal Bun` |
| `ob-cli` | `src/env.rs:22-50` | `OVERBRIDGE_ROOT/NAME, REMOVED` | `env names` | `workspace env contract; removed legacy WS_* list` | `nobody` | `high` | `keep` |  | `protocol; legacy goes with hard-cut-2x-cleanup` |
| `ob-cli` | `src/config_cmd.rs:290,324` | `AGENT_REFUSAL / OVERBRIDGE_TAB gate` | `text / env` | `refuses config set from agent session` | `nobody` | `high` | `keep` |  | `security-boundary` |
| `ob-cli` | `src/refresh.rs:18; lib.rs:41` | `CLIENT_COMMANDS/PORTED` | `route tables` | `routing` | `nobody` | `low` | `keep` |  | `arch` |
| `ob` | `src/main.rs:350-365` | `daemon call timeouts` | `180 for /refresh/silence; 120 for /pr-context; else 60` | `obd-client call timeout per path` | `operator` | `low` | `configurable` | `ob.daemon-call.{default,silence,pr-context}-timeout` | `path map: [{prefix,timeout}] as list` |
| `ob` | `src/lib.rs:8-11` | `TS_CLI_VAR/DEFAULT_TS_CLI` | `OVERBRIDGE_TS / overbridge` | `TS fallback CLI binary` | `operator` | `low` | `configurable` | `ob.ts-cli` | `env already; default in config; duplicated in ob-mcp/app.rs:16-19` |
| `ob` | `src/lib.rs:24-91` | `PORTED/CLIENTS/WORK/LIFE/DAEMON` | `route tables` | `which commands are Rust-ported` | `dev` | `low` | `keep` |  | `arch` |
| `ob-ws` | `src/item.rs:5` | `GITHUB_ID_DIGITS` | `7` | `digits that distinguish a GitHub id from a Jira key` | `nobody` | `low` | `keep` |  | `invariant heuristic` |
| `ob-ws` | `src/file_links.rs:6` | `GITHUB_LINK` | `https://github.com/{owner}/{repo}/blob/{sha}/{relpath}#L{line}` | `file link template` | `user` | `low` | `configurable` | `ws.file-links: [{host,template}]` | `GitHub Enterprise / GitLab hosts as list` |
| `ob-ws` | `src/handoff.rs:9` | `THAW_PROMPT` | `/read-handoff` | `prompt sent after handoff` | `user` | `low` | `configurable` | `ws.handoff.thaw-prompt` |  |
| `ob-ws` | `src/plugins.rs:9-15` | `MARKETPLACE_FILE/MODS_MARKETPLACE/BUNDLED_MODS_MARKETPLACE` | `.claude-plugin/marketplace.json; overbridge-mods; overbridge-bundled-mods` | `plugin marketplace names` | `nobody` | `med` | `keep` |  | `protocol: Claude plugin format` |
| `ob-ws` | `src/launch.rs:9-23` | `CODE_MODE_ENV/CHROME_ARG/MODEL_ARG/RESERVED_ENV_PREFIX` | `claude flags/env` | `Claude CLI flags` | `nobody` | `med` | `keep` |  | `protocol: Claude CLI` |
| `ob-ws` | `src/launch.rs:15` | `DEFAULT_MODEL` | `default` | `model name when none set` | `user` | `low` | `configurable` | `ws.agent.model` | `already configurable (default of existing key)` |
| `ob-ws` | `src/keep.rs:7` | `REOPEN_COOLDOWN_MS` | `10000` | `min gap before keep reopens a closed workspace tab` | `operator` | `med` | `configurable` | `ws.keep.reopen-cooldown` |  |
| `ob-ws` | `src/brief.rs:12-22` | `FINISH_*/CHECK_WAKE_*/ORCHESTRATOR_LAUNCH_PROMPT` | `prompt texts` | `text injected into agent brief and orchestrator launch` | `user` | `low` | `configurable` | `ws.brief.{orchestrator-prompt}` | `prompt fragments; keep gated by flags` |
| `ob-ws` | `src/hooks.rs:12` | `OUTPUT_TAIL_CHARS` | `400` | `hook output chars reported` | `user` | `low` | `configurable` | `ws.hooks.output-tail` |  |
| `ob-ws` | `src/hooks.rs:173-183` | `OVERBRIDGE_HOOK/ROOT/SELF/NAME/REPO/BRANCH/PR/ITEM` | `hook env contract` | `env exported to workspace hooks` | `nobody` | `med` | `keep` |  | `protocol` |
| `ob-ws` | `src/verify.rs:5-10` | `AGENT_UP_MS/AGENT_STABLE_MS/POLL_MS` | `60000 / 2000 / 500` | `wait for agent pane to start and settle` | `operator` | `low` | `configurable` | `ws.verify.{agent-up,agent-stable,poll}` |  |
| `ob-ws` | `src/verify.rs:203,254` | `retries` | `2` | `verify retry count` | `operator` | `low` | `configurable` | `ws.verify.retries` | `duplicates ob-life/opening.rs REOPEN_RETRIES` |
| `ob-ws` | `src/agent_settings.rs:12` | `MCP_SERVER` | `overbridge` | `MCP server name in Claude settings` | `nobody` | `high` | `keep` |  | `protocol: tool names mcp__overbridge__` |
| `ob-ws` | `src/agent_settings.rs:15` | `PLANS_DIR` | `.overbridge-plans` | `plan-mode plan directory` | `user` | `low` | `configurable` | `ws.agent.plans-dir` |  |
| `ob-ws` | `src/agent_settings.rs:18-28` | `ADMIN_ASK` | `Edit, Write, NotebookEdit, Bash(git commit:*), Bash(git push:*), Bash(gh pr create:*)` | `tools Claude asks about in admin workspaces` | `user` | `med` | `configurable` | `ws.agent.admin-ask: [{tool}]` | `permission list; additive only` |
| `ob-ws` | `src/agent_settings.rs:28-34` | `AUTO_MODE_ALLOW` | `3 intent sentences` | `auto-mode classifier allow rules (Copilot review, bot thread resolve, force-with-lease)` | `user` | `high` | `configurable` | `ws.agent.auto-mode-allow: [{rule}]` | `security-adjacent: schema must forbid removing the human-thread guard? treat extend-only` |
| `ob-ws` | `src/agent_settings.rs:60-80` | `allowed_commands` | `Bash(overbridge:*), Bash(gh pr create/edit/ready:*) ...` | `commands pre-allowed in auto mode` | `user` | `high` | `configurable` | `ws.agent.allow: [{tool}]` | `extend-only; security` |
| `ob-ws` | `src/agent_settings.rs:35-40` | `GUARD/HOOK/STATE_HOOK_TIMEOUT_SECONDS, GATE_SLACK_SECONDS` | `30 / 15 / 60 / 30` | `Claude hook timeouts written to settings` | `operator` | `med` | `configurable` | `ws.hooks.{guard,hook,state}-timeout, ws.hooks.gate-slack` |  |
| `ob-ws` | `src/agent_settings.rs:42` | `STATE_EVENTS` | `SessionStart UserPromptSubmit Notification SubagentStart SubagentStop PreCompact Stop SessionEnd` | `Claude events wired to state hook` | `nobody` | `med` | `keep` |  | `protocol: Claude hook events` |
| `ob-ws` | `src/agy.rs:12-32` | `AGY/AGY_DIR/AGY_BRIEF/HOOK_NAME/PLUGIN_FOLDERS/SKILLS_MANIFEST/TRUST_KEY` | `agy; .agents; AGENTS.md; overbridge; plugin,plugin-review; .overbridge.json; trustedWorkspaces` | `agy agent adapter layout` | `dev` | `low` | `keep` |  | `protocol: third-party agent layout` |
| `ob-ws` | `src/agy.rs:30` | `REQUIRED_SKILLS` | `["gh-stack"]` | `duplicate of ob-work skill.rs:14` | `dev` | `low` | `delete` |  | `duplicate: single definition under work.skill.required` |
| `ob-ws` | `src/agent_state.rs:11` | `SUBAGENT_MAX_MS` | `6h` | `subagent considered dead after this` | `operator` | `med` | `configurable` | `ws.agent-state.subagent-max-age` | `DUPLICATED 5x (ob-ws, ob-life/next.rs:18, ob-proc/subagents.rs:9, ob-view/read.rs:18, ob-hook/state.rs:67): one shared key` |
| `ob-ws` | `src/agent_state.rs:13-16` | `AGENT_STATES/AT_REST` | `empty idle busy done bg waiting end` | `agent state vocabulary` | `nobody` | `high` | `keep` |  | `protocol: state file format; duplicated in ob-view/read.rs:23` |
| `ob-life` | `src/order.rs:20` | `REMOVING_GRACE_MS` | `30000` | `how long removal with no worker pid counts as in flight` | `operator` | `low` | `configurable` | `life.order.removing-grace` |  |
| `ob-life` | `src/order.rs:23` | `PS_LIMIT` | `5s` | `ps timeout` | `operator` | `low` | `configurable` | `life.ps-timeout` | `dup of ob-proc/ps.rs:41 (10s) and ob-mux exec 5s` |
| `ob-life` | `src/order.rs:36` | `SECTIONS` | `Workspaces LocalReview Reviews Watching` | `sidebar section order` | `user` | `low` | `configurable` | `life.sidebar.sections: [{name,visible}]` | `list of objects; order is the config` |
| `ob-life` | `src/release.rs:16` | `SWITCH_LIMIT` | `30s` | `branch switch git timeout on release` | `operator` | `low` | `configurable` | `life.release.switch-timeout` |  |
| `ob-life` | `src/next.rs:18` | `SUBAGENT_MAX_MS` | `6h` | `duplicate` | `operator` | `med` | `configurable` | `ws.agent-state.subagent-max-age` | `see ob-ws row` |
| `ob-life` | `src/next.rs:30` | `URGENCY` | `Waiting, Done, Background` | `"next" jump priority of attention states` | `user` | `low` | `configurable` | `life.next.urgency: [{state}]` | `ordered list` |
| `ob-life` | `src/opening.rs:19-23` | `RETRY_DELAYS_MS/REOPEN_RETRIES` | `[250,500] / 2` | `workspace open retry delays and count` | `operator` | `low` | `configurable` | `life.opening.{retry-delays,reopen-retries}` |  |
| `ob-life` | `src/opening.rs:21` | `SKIP_VERIFY_ENV` | `OVERBRIDGE_NO_AGENT_CHECK` | `env gate to skip agent check` | `dev` | `low` | `keep` |  | `debug env gate` |
| `ob-life` | `src/caller.rs:17` | `MAX_ANCESTORS` | `64` | `process ancestry walk bound` | `nobody` | `low` | `keep` |  | `invariant: loop guard` |
| `ob-life` | `src/layout.rs:17-19` | `SIDEBAR_WIDTH/TOP_ROWS/TURNS_ROWS` | `60 / 3 / 6` | `initial pane sizes for orchestration tabs` | `user` | `low` | `configurable` | `life.layout.{sidebar-width,top-rows,turns-rows}` | `dup of ob-mux widths.rs TOP_ROWS=3, SIDEBAR_PERCENT=25` |
| `ob-life` | `src/layout.rs:22` | `ORCHESTRATION` | `@root @work @prs @requests @local-review @perf @explore` | `tab names and their pane commands` | `user` | `med` | `configurable` | `life.tabs: [{tab,pane}]` | `list of objects; @root must stay (keep-minimum)` |
| `ob-life` | `src/layout.rs:283` | `BAD_LEADER` | `keys.leader message` | `error text` | `nobody` | `low` | `keep` |  | `message` |
| `ob-life` | `src/icebox.rs:24-26` | `KILL_GRACE_ENV/DEFAULT_KILL_GRACE_MS/SHORT_SHA` | `OVERBRIDGE_CHECK_KILL_GRACE_MS / 10000 / 7` | `grace before killing a check on icebox; sha abbrev` | `operator` | `low` | `configurable` | `life.icebox.kill-grace` | `env already; value is default of existing env; env name should become OVERBRIDGE_LIFE_ICEBOX_KILL_GRACE` |
| `ob-life` | `src/keys.rs:17-140` | `KEYS/PRESS_KEYS/WORKLIST/PRS/REVIEWS/SIDEBAR/PR_KEYS/PANES` | `key binding tables` | `default keybindings per pane` | `user` | `low` | `configurable` | `keys: [{pane,key,action}]` | `already configurable via keys.* in repos.toml; these are defaults` |
| `ob-life` | `src/pr_record.rs:24` | `GH_LIMIT` | `120s` | `gh timeout recording PR` | `operator` | `low` | `configurable` | `work.gh.timeout` | `shared` |
| `ob-life` | `src/host.rs:9; layout.rs:175; pr_record.rs:316` | `OVERBRIDGE_SESSION/OVERBRIDGE_SELF defaults` | `workspaces / self path` | `tmux session name default and self binary` | `operator` | `med` | `configurable` | `life.session-name` | `dedupe with ob-work` |
| `ob-mux` | `src/widths.rs:7-16` | `SIDEBAR_PERCENT/TOP_ROWS/TURNS_MAX_ROWS/CLAUDE_MIN_ROWS` | `25 / 3 / 12 / 8` | `pane geometry for sidebar, top, turns, min agent rows` | `user` | `low` | `configurable` | `mux.layout.{sidebar-percent,top-rows,turns-max-rows,agent-min-rows}` |  |
| `ob-mux` | `src/exec.rs:52` | `timeout` | `5s` | `tmux command timeout` | `operator` | `low` | `configurable` | `mux.tmux-timeout` |  |
| `ob-mux` | `src/view.rs:14-17` | `VIEW_MAX_AGE_MS/HIDDEN_POLL_MS` | `1000 / 30000` | `view cache age; poll interval of hidden panes` | `operator` | `low` | `configurable` | `mux.view.{max-age,hidden-poll}` |  |
| `ob-mux` | `src/script.rs:7` | `CONTROL_LETTERS` | `c d z h i j l m` | `control keys reserved` | `nobody` | `med` | `keep` |  | `invariant: tmux binding reservation` |
| `ob-mux` | `src/tmux.rs:135-137` | `SEP/CLIENT_WIDTH_FORMAT` | `\|\|\|` | `tmux format separator` | `nobody` | `low` | `keep` |  | `format` |
| `ob-mux` | `src/tmux.rs:140-146` | `FIT_PAUSE_MS/FIT_MAX_PASSES/SEND_PAUSE_MS` | `150 / 8 / 150` | `pane fit loop pause, passes; send-keys pause` | `operator` | `low` | `configurable` | `mux.tmux.{fit-pause,fit-max-passes,send-pause}` | `timing hacks for slow hosts` |
| `ob-pty` | `src/daemon.rs:23` | `SOCKET_PATH_MAX` | `104` | `unix socket path limit (macOS sun_path)` | `nobody` | `high` | `keep` |  | `invariant: OS limit` |
| `ob-pty` | `src/session.rs:15-18` | `CLIENT_QUEUE/OUTPUT_GRACE/READ_CHUNK` | `256 / 250ms / 16KiB` | `client output queue, post-exit output grace, read chunk` | `dev` | `low` | `configurable` | `pty.session.{client-queue,output-grace,read-chunk}` | `low value; group under pty.session` |
| `ob-pty` | `src/serve.rs:22-26` | `TAG_OUTPUT/TAG_EXIT/REQUEST_MAX` | `0 / 1 / 1MiB` | `wire tags; request size cap` | `nobody` | `high` | `keep` |  | `protocol` |
| `ob-pty` | `src/supervise.rs:41` | `REQUEST_MAX_AGE` | `60s` | `age after which a pending relaunch request is ignored` | `operator` | `low` | `configurable` | `pty.supervise.request-max-age` |  |
| `ob-pty` | `src/supervise.rs:44` | `RELAUNCH_SIGNAL` | `SIGUSR2` | `relaunch signal` | `nobody` | `med` | `keep` |  | `protocol` |
| `ob-pty` | `src/policy.rs:6-8` | `QUICK_EXIT/QUICK_EXITS_BEFORE_BACKOFF/MAX_BACKOFF` | `5s / 3 / 30s` | `crash-loop detection and restart backoff cap` | `operator` | `med` | `configurable` | `pty.restart.{quick-exit,quick-exits,max-backoff}` | `backoff base 1s at policy.rs:37 too` |
| `ob-pty` | `src/policy.rs:11-13` | `STOP_SIGNALS/CONTINUE_FLAG` | `SIGHUP SIGTERM SIGKILL / --continue` | `escalation order; claude resume flag` | `nobody` | `med` | `keep` |  | `protocol` |
| `ob-pty` | `src/main.rs:17-19` | `DEFAULT_IDLE_SECS/IDLE_CHECK` | `300 / 10s` | `idle exit of pty daemon (already --idle-exit-secs flag)` | `operator` | `low` | `configurable` | `pty.idle-exit` | `already a CLI flag; config sets default` |
| `ob-pty` | `src/settings.rs:8` | `DEFAULT_SCROLLBACK` | `1MiB` | `per-session scrollback bytes` | `user` | `low` | `configurable` | `pty.scrollback` |  |
| `ob-proc` | `src/model.rs:65; tree.rs:13-17` | `PROC_ENV_NAMES/ROOT_ENV/WORKSPACE_ENV/ORCHESTRATION_ENV` | `OVERBRIDGE_ROOT/NAME/TAB` | `env names used to identify process owner` | `nobody` | `high` | `keep` |  | `protocol` |
| `ob-proc` | `src/ps.rs:41` | `timeout` | `10s` | `ps command timeout` | `operator` | `low` | `configurable` | `proc.ps-timeout` | `dup of ob-life 5s` |
| `ob-proc` | `src/tree.rs:46` | `KEYWORDS` | `attach-session new-session attach new` | `tmux client subcommands recognised` | `nobody` | `low` | `keep` |  | `protocol: tmux` |
| `ob-proc` | `src/read.rs:10,66` | `PS_FIELDS/DEFAULT_PAGE_KB` | `pid,ppid,stat,comm / 4` | `ps fields; page size fallback` | `nobody` | `low` | `keep` |  | `invariant` |
| `ob-proc` | `src/parse.rs:8` | `CLOCK_TICKS` | `100.0` | `USER_HZ for /proc stat` | `nobody` | `med` | `keep` |  | `invariant: Linux USER_HZ` |
| `ob-proc` | `src/usage.rs:99` | `LABEL_MAX` | `160` | `process label width` | `user` | `low` | `configurable` | `proc.label-max` |  |
| `ob-proc` | `src/subagents.rs:9` | `SUBAGENT_MAX_MS` | `6h` | `duplicate of subagent max` | `operator` | `med` | `configurable` | `ws.agent-state.subagent-max-age` | `see ob-ws row` |
| `ob-fs` | `src/atomic.rs:19` | `TEMP_SEQ` | `AtomicU64` | `temp file counter` | `nobody` | `low` | `keep` |  | `state not tunable` |
| `ob-fs` | `src/lock.rs:52-54` | `lock timings` | `15s stale / 60s wait / 50ms poll` | `file lock stale age, max wait, poll` | `operator` | `med` | `configurable` | `fs.lock.{stale-after,wait,poll}` |  |
| `ob-spawn` | `src/lib.rs:11` | `POLL` | `5ms` | `child wait poll interval` | `dev` | `low` | `keep` |  | `internal; benefit negligible` |
| `ob-view` | `src/read.rs:18` | `SUBAGENT_MAX_MS` | `6h` | `duplicate subagent max` | `operator` | `med` | `configurable` | `ws.agent-state.subagent-max-age` | `see ob-ws row` |
| `ob-view` | `src/read.rs:21` | `ACTION_MAX_MS` | `30min` | `how long an in-flight action badge shows` | `user` | `low` | `configurable` | `view.action-max-age` |  |
| `ob-view` | `src/read.rs:23` | `AGENT_STATES` | `7 names` | `state vocabulary duplicate of ob-ws` | `nobody` | `low` | `keep` |  | `protocol; dedupe` |
| `ob-mcp` | `src/app.rs:16-19; native.rs:14-17` | `TS_CLI_VAR/DEFAULT_TS_CLI/NATIVE_VAR/DEFAULT_NATIVE` | `OVERBRIDGE_TS / overbridge / OVERBRIDGE_MCP_NATIVE / history,status,config,repo` | `which MCP tools served natively vs forwarded to TS` | `operator` | `med` | `configurable` | `mcp.native: [{tool}]; mcp.ts-cli` | `list of names; env override stays` |
| `ob-mcp` | `src/server.rs:12` | `PROTOCOL_VERSION` | `2024-11-05` | `MCP protocol` | `nobody` | `high` | `keep` |  | `protocol` |
| `ob-mcp` | `src/server.rs:15` | `MAX_REPLY` | `30000` | `chars of a tool reply before truncation` | `user` | `med` | `configurable` | `mcp.max-reply` | `Claude limit relationship` |
| `ob-mcp` | `src/server.rs:18; args.rs:10` | `SERVER_NAME/MCP_PREFIX` | `overbridge / mcp__overbridge__` | `server identity and tool name prefix` | `nobody` | `high` | `keep` |  | `protocol` |
| `ob-config` | `crates/ob-config/src/lib.rs:40` | `CONFIG_FILE` | `overbridge.yml` | `per-repo layer file name` | `nobody` | `high` | `keep` | `-` | `protocol: file name every tool and skill reads` |
| `ob-config` | `crates/ob-config/src/lib.rs:42` | `ROOT_CONFIG_FILE` | `config.yml` | `root config file name` | `nobody` | `high` | `keep` | `-` | `protocol` |
| `ob-config` | `crates/ob-config/src/schema.rs:9` | `ROOT_SCHEMA` | `config.schema.json` | `embedded root schema` | `nobody` | `low` | `keep` | `-` | `invariant: generated artifact once schemars lands` |
| `ob-config` | `crates/ob-config/src/schema.rs:12` | `LAYER_SCHEMA` | `overbridge.schema.json` | `embedded layer schema` | `nobody` | `low` | `keep` | `-` | `invariant: generated artifact` |
| `ob-config` | `crates/ob-config/src/schema.rs:53` | `SHAPE_KEYS` | `10 schema keywords` | `which schema keywords are checked` | `nobody` | `low` | `keep` | `-` | `invariant` |
| `ob-config` | `crates/ob-config/src/js.rs:31` | `MAX_SAFE` | `9007199254740991` | `JS safe-int bound for parity with TS parser` | `nobody` | `high` | `keep` | `-` | `protocol: JS number parity` |
| `ob-config` | `crates/ob-config/src/js.rs:282` | `RUST_ONLY` | `15 keys` | `keys only the Rust parser knows` | `dev` | `low` | `keep` | `-` | `invariant: shrinks as TS parser dies` |
| `ob-config` | `crates/ob-config/src/set.rs:28` | `EMPTY_VALUES` | `"", ~, null, {}` | `values that count as empty in config set` | `nobody` | `low` | `keep` | `-` | `format` |
| `ob-config` | `crates/ob-config/src/set.rs:32-45` | `LIST_ITEM..NOT_CONTENT regexes` | `YAML line patterns` | `comment-preserving YAML edit` | `nobody` | `med` | `keep` | `-` | `format: yaml syntax` |
| `ob-config` | `crates/ob-config/src/gates.rs:14` | `OWNER_REPO` | `github\.com[:/]owner/name regex` | `parses GitHub remote URL` | `nobody` | `med` | `keep` | `-` | `protocol` |
| `ob-config` | `crates/ob-config/src/gates.rs:25` | `repos.toml name` | `repos.toml` | `registry file name` | `nobody` | `high` | `keep` | `-` | `protocol: on-disk root layout` |
| `ob-config` | `crates/ob-config/src/layering.rs:9` | `IDES` | `vscode,zed,webstorm,none` | `accepted ide.name values` | `user` | `low` | `configurable` | `ide.editors[{name,command,link}]` | `list of objects; ties to src/top.ts IDE_COMMANDS and ALT_COMMANDS` |
| `ob-config` | `crates/ob-config/src/layering.rs:11` | `ROOT_ONLY_QUEUE_KEYS` | `timeout-seconds,heavy-*,timeout-rules,...` | `check-queue keys honoured only from root` | `nobody` | `high` | `keep` | `-` | `security-boundary: a checked-out branch cannot set limits` |
| `ob-config` | `crates/ob-config/src/root/mod.rs:16` | `ROOT_KEYS` | `root key list` | `valid top-level keys` | `dev` | `low` | `keep` | `-` | `replace by schemars-derived unknown-key check` |
| `ob-config` | `crates/ob-config/src/root/mod.rs:55` | `AGENT_KINDS` | `claude,agy` | `agent kinds accepted` | `dev` | `med` | `configurable` | `agent.kinds[{name,command,args}]` | `list of objects so new agents need no code` |
| `ob-config` | `crates/ob-config/src/root/mod.rs:56` | `AGENT_GATE_KEYS` | `max-running,max-cpu-percent,wait-seconds` | `existing agent.gate keys` | `operator` | `low` | `configurable` | `-` | `already configurable` |
| `ob-config` | `crates/ob-config/src/root/mod.rs:57` | `CHECK_WAKE_KEYS` | `agent-wait-seconds,icebox-after-minutes` | `existing check-wake keys` | `operator` | `low` | `configurable` | `-` | `already configurable` |
| `ob-config` | `crates/ob-config/src/root/mod.rs:67` | `DEFAULT_DECORATOR_TIMEOUT_SECONDS` | `10` | `default of decorators[].timeout-seconds` | `operator` | `low` | `configurable` | `-` | `already configurable (default of existing key)` |
| `ob-config` | `crates/ob-config/src/root/mod.rs:68` | `MAX_DECORATOR_TIMEOUT_SECONDS` | `120` | `ceiling for decorator timeout` | `nobody` | `med` | `keep` | `-` | `invariant: hard ceiling stops a stuck decorator pinning refresh` |
| `ob-config` | `crates/ob-config/src/root/mod.rs:69` | `DEFAULT_DECORATOR_REFRESH_SECONDS` | `60` | `default of decorators[].refresh-seconds` | `operator` | `low` | `configurable` | `-` | `already configurable` |
| `ob-config` | `crates/ob-config/src/root/mod.rs:102` | `WEBHOOK_EVENTS` | `pull_request,pull_request_review,...,push (7)` | `event names webhook can subscribe to` | `operator` | `low` | `keep` | `-` | `protocol: GitHub event names` |
| `ob-config` | `crates/ob-config/src/root/mod.rs:186` | `DEFAULT_REQUIRE_CHECK` | `tsc,vue-tsc,eslint,oxlint,vitest,jest,nx,playwright,ng,...` | `programs guard demands go through overbridge check` | `operator` | `med` | `configurable` | `guard.require-check (list) default list` | `already configurable (guard.require-check); default list belongs in ob-guard section` |
| `ob-config` | `crates/ob-config/src/root/mod.rs:209` | `DEFAULT_REQUIRE_CHECK_SCRIPTS` | `build,test,lint,typecheck,e2e,compile,check,verify,ci,tsc` | `package.json script names treated as checks` | `operator` | `med` | `configurable` | `guard.require-check-scripts` | `already configurable; move default into ob-guard` |
| `ob-config` | `crates/ob-config/src/root/mod.rs:221` | `DEFAULT_WATCH_BOTS` | `^coderabbitai$,^copilot-pull-request-reviewer$,^claude$` | `bot logins whose comments wake the watch` | `user` | `low` | `configurable` | `watch.reviewers[{login,kind,wait}]` | `already configurable as watch.bots (regex list); propose list-of-objects with kind and wait` |
| `ob-config` | `crates/ob-config/src/root/blocks.rs:103` | `PTY_KEYS` | `scrollback-kib` | `existing pty key` | `user` | `low` | `configurable` | `-` | `already configurable` |
| `ob-config` | `crates/ob-config/src/root_classes.rs:7` | `MIN_WORKSPACE_NICE` | `1` | `lowest nice a workspace class may take (0 reserved)` | `nobody` | `med` | `keep` | `-` | `invariant: nice 0 reserved for root tab` |
| `ob-config` | `crates/ob-config/src/root_classes.rs:8` | `MAX_NICE` | `19` | `Linux nice ceiling` | `nobody` | `low` | `keep` | `-` | `protocol: kernel limit` |
| `ob-config` | `crates/ob-config/src/root_logs.rs:7` | `LOGS_KEYS` | `level,max-size,max-files,max-total,max-age` | `existing logs keys` | `operator` | `low` | `configurable` | `-` | `already configurable` |
| `ob-config` | `crates/ob-config/src/root_logs.rs:8` | `LOG_LEVELS` | `error,warn,info,debug` | `log level names` | `nobody` | `low` | `keep` | `-` | `invariant: ordered enum` |
| `ob-config` | `crates/ob-config/src/root_logs.rs:9` | `MB` | `1048576` | `unit conversion` | `nobody` | `low` | `keep` | `-` | `replace with ob-units size parser (64MiB)` |
| `ob-config` | `crates/ob-config/src/root_logs.rs:10` | `DAY_MS` | `86400000` | `unit conversion` | `nobody` | `low` | `keep` | `-` | `replace with ob-units duration parser` |
| `ob-config` | `crates/ob-config/src/bindings.rs:8` | `PANES` | `sidebar,tickets,prs` | `panes that take key bindings` | `dev` | `low` | `keep` | `-` | `invariant: set of panes in code` |
| `ob-config` | `crates/ob-config/src/bindings.rs:14-59` | `SIDEBAR_KEYS,TICKET_KEYS,PR_KEYS` | `built-in key to action tables` | `keys reserved by built-ins so user bindings cannot shadow` | `user` | `med` | `configurable` | `keys.<pane>[{key,action}]` | `built-in keymap overridable; keep reserved-set check` |
| `ob-config` | `crates/ob-config/src/repo_apps.rs:9` | `APP_KEYS` | `id,label,dir,start,stop,prepare,ports,ready,open,when` | `valid app keys` | `dev` | `low` | `keep` | `-` | `replace by schema-derived check` |
| `ob-config` | `crates/ob-config/src/repo_apps.rs:12` | `APP_WHEN` | `always,feature-branch` | `app start policies` | `dev` | `low` | `keep` | `-` | `invariant: enum` |
| `ob-config` | `crates/ob-config/src/repo_buttons.rs:8` | `BUTTON_KEYS` | `id,label,status,run,url,side` | `valid button keys` | `dev` | `low` | `keep` | `-` | `schema-derived` |
| `ob-config` | `crates/ob-config/tests` | `config-corpus` | `corpus files` | `golden tests` | `dev` | `low` | `keep` | `-` | `tests out of scope except as drift gate` |
| `ts:src/config+project-config` | `src/project-config.ts:31` | `CONFIG_FILE` | `overbridge.yml` | `layer file name` | `nobody` | `high` | `keep` | `-` | `protocol (dup of ob-config; TS side dies with port)` |
| `ts:src/config+project-config` | `src/project-config.ts:32` | `CONFIG_VERSION` | `1` | `layer file format version` | `nobody` | `high` | `keep` | `-` | `format-version` |
| `ts:src/config+project-config` | `src/project-config.ts:34` | `PM_NAMES` | `github,jira` | `project-management providers` | `dev` | `low` | `keep` | `-` | `invariant: provider impls in code; accept provider list as map later` |
| `ts:src/config+project-config` | `src/project-config.ts:67` | `BRANCH_PLACEHOLDERS` | `id,number,slug,type` | `branch template placeholders` | `nobody` | `low` | `keep` | `-` | `format` |
| `ts:src/config+project-config` | `src/project-config.ts:107` | `COMMAND_NAMES` | `lint,typecheck,test,build,format` | `names under commands:` | `dev` | `med` | `configurable` | `commands: map name -> command` | `already a map in spirit; open the name set (arbitrary names)` |
| `ts:src/config+project-config` | `src/project-config.ts:117` | `HOOK_NAMES` | `post-add,post-checkout,post-pr,pre-remove` | `lifecycle hook names` | `nobody` | `med` | `keep` | `-` | `invariant: events fired by code` |
| `ts:src/config+project-config` | `src/project-config.ts:190` | `CheckScopeMode` | `enforce,warn,off` | `check-scope modes` | `user` | `low` | `configurable` | `check-scope.mode` | `already configurable` |
| `ts:src/config+project-config` | `src/project-config.ts:238` | `DEFAULT_PERSONA_DIR` | `.overbridge/personas` | `where repo-local personas live` | `user` | `low` | `configurable` | `review.local-dir` | `already configurable (default)` |
| `ts:src/config+project-config` | `src/project-config.ts:241` | `HARNESS_SUBAGENT_CAP` | `20` | `max subagents harness will spawn for review` | `operator` | `med` | `configurable` | `review.max-subagents` | `new key; cap on panel fan-out` |
| `ts:src/config+project-config` | `src/project-config.ts:562` | `APP_ID_RE` | `[A-Za-z0-9][A-Za-z0-9._-]*` | `app id syntax` | `nobody` | `low` | `keep` | `-` | `format` |
| `ts:src/config+project-config` | `src/project-config.ts:1568` | `ROOT_CONFIG_FILE` | `config.yml` | `root file name` | `nobody` | `high` | `keep` | `-` | `protocol` |
| `ts:src/config+project-config` | `src/project-config.ts:1673` | `DEFAULT_IDLE_DAYS` | `7` | `perf.idle-days default` | `operator` | `low` | `configurable` | `-` | `already configurable` |
| `ts:src/config+project-config` | `src/project-config.ts:1676` | `DEFAULT_USAGE_INTERVAL_SECONDS` | `60` | `perf.usage-interval-seconds default` | `operator` | `low` | `configurable` | `-` | `already configurable` |
| `ts:src/config+project-config` | `src/project-config.ts:1685` | `DEFAULT_WEBHOOK_PORT` | `47821` | `webhook listener port` | `operator` | `med` | `configurable` | `-` | `already configurable (watch.webhook.port)` |
| `ts:src/config+project-config` | `src/project-config.ts:1686` | `DEFAULT_WEBHOOK_SECRET_ENV` | `OVERBRIDGE_WEBHOOK_SECRET` | `env var holding webhook secret` | `operator` | `low` | `configurable` | `-` | `already configurable (secret-env)` |
| `ts:src/config+project-config` | `src/project-config.ts:1687` | `DEFAULT_WEBHOOK_MAX_BODY_KB` | `256` | `webhook body cap` | `operator` | `med` | `configurable` | `-` | `already configurable (max-body-kb)` |
| `ts:src/config+project-config` | `src/project-config.ts:1737` | `DEFAULT_WATCH_IDLE_MINUTES` | `10` | `watch.idle-minutes default` | `user` | `low` | `configurable` | `-` | `already configurable` |
| `ts:src/config+project-config` | `src/project-config.ts:1738` | `DEFAULT_LOCAL_REVIEW_IDLE_MINUTES` | `30` | `watch.local-review-idle-minutes default` | `user` | `low` | `configurable` | `-` | `already configurable` |
| `ts:src/config+project-config` | `src/project-config.ts:1739` | `DEFAULT_DRAFT_HOLD_HOURS` | `24` | `watch.draft-hold-hours default` | `user` | `low` | `configurable` | `-` | `already configurable` |
| `ts:src/config+project-config` | `src/project-config.ts:1740` | `DEFAULT_NUDGE_COOLDOWN_MINUTES` | `30` | `watch.nudge-cooldown-minutes default` | `user` | `low` | `configurable` | `-` | `already configurable` |
| `ts:src/config+project-config` | `src/project-config.ts:1741` | `DEFAULT_NUDGE_MAX` | `3` | `watch.nudge-max default` | `user` | `low` | `configurable` | `-` | `already configurable` |
| `ts:src/config+project-config` | `src/project-config.ts:1742` | `DEFAULT_RECONCILE_MINUTES` | `5` | `watch reconcile interval default` | `operator` | `low` | `configurable` | `-` | `already configurable` |
| `ts:src/config+project-config` | `src/project-config.ts:1743` | `DEFAULT_WATCH_BOTS` | `3 bot login regexes` | `watch.bots default` | `user` | `low` | `configurable` | `-` | `already configurable` |
| `ts:src/config+project-config` | `src/project-config.ts:218-225` | `check-queue defaults` | `maxLoadPercent 300, stallSeconds 60, ...` | `defaults of existing check-queue keys (max-load-percent,max-cpu-percent,max-parallel,timeout-seconds,stall-seconds,wait-seconds,skip-queue-seconds)` | `operator` | `med` | `configurable` | `-` | `already configurable; move defaults to ob-checkq section struct` |
| `ts:src/config+project-config` | `src/project-config.ts:1801` | `GH_BULK_NUMBERS` | `10 ttl/limit keys` | `existing gh-bulk keys` | `operator` | `low` | `configurable` | `-` | `already configurable` |
| `ts:src/config+project-config` | `src/project-config.ts:1953` | `defaultRequestConfig` | `maxPending 3, expirySeconds 600, timeoutSeconds 120, maxPerHour 20, outputBytes 65536, grantHours 12` | `request channel limits` | `operator` | `high` | `configurable` | `-` | `already configurable (request.*)` |
| `ts:src/config+project-config` | `src/project-config.ts:2038` | `MACHINE_KEYS` | `machine reclaim keys (cpuLimit, memoryPercent, swapRate, psi, samples, cooldown...)` | `existing reclaim.machine keys` | `operator` | `high` | `configurable` | `-` | `already configurable` |
| `ts:src/config+project-config` | `src/project-config.ts:2178` | `DEFAULT_REVIEW_ENV_MAX_ACTIVE` | `3` | `review-env.max-active default` | `user` | `low` | `configurable` | `-` | `already configurable` |
| `ts:src/config+project-config` | `src/project-config.ts:2748` | `ROOT_LAYERS_CACHE_MS` | `30000` | `how long parsed root layers are cached` | `nobody` | `low` | `configurable` | `config.cache-ttl` | `hot-reload latency; becomes mtime-checked, delete constant` |
| `ts:src/config+project-config` | `src/project-config.ts:3181` | `ROOT_ONLY_QUEUE_KEYS` | `set of root-only queue keys` | `branch cannot set limits` | `nobody` | `high` | `keep` | `-` | `security-boundary` |
| `ts:src/config+project-config` | `src/config.ts:24` | `SIDEBAR_WIDTH` | `60` | `default sidebar width` | `user` | `low` | `configurable` | `ui.sidebar.width` | `repos.toml [sidebar] width already overrides (12..80)` |
| `ts:src/config+project-config` | `src/pane-widths.ts:6` | `SIDEBAR_PERCENT` | `25` | `sidebar pane width percent` | `user` | `low` | `configurable` | `ui.sidebar.percent` |  |
| `ts:src/config+project-config` | `src/pane-widths.ts:9` | `TOP_ROWS` | `3` | `top pane rows` | `user` | `low` | `configurable` | `ui.panes.top-rows` |  |
| `ts:src/config+project-config` | `src/pane-widths.ts:12` | `TURNS_ROWS` | `6` | `turns pane rows` | `user` | `low` | `configurable` | `ui.panes.turns-rows` |  |
| `ts:src/config+project-config` | `src/pane-widths.ts:15` | `TURNS_MAX_ROWS` | `12` | `turns pane max rows` | `user` | `low` | `configurable` | `ui.panes.turns-max-rows` |  |
| `ts:src/config+project-config` | `src/pane-widths.ts:18` | `CLAUDE_MIN_ROWS` | `8` | `minimum agent pane rows before others shrink` | `user` | `low` | `keep` | `-` | `invariant: layout floor` |
| `ts:src/config+project-config` | `src/leader.ts:11` | `DEFAULT_LEADER_TEXT` | `ctrl-space` | `leader key default` | `user` | `low` | `configurable` | `-` | `already configurable (leader)` |
| `ts:src/config+project-config` | `src/leader.ts:25` | `CONTROL_LETTERS` | `c,d,z,h,i,j,l,m` | `ctrl letters refused as leader` | `nobody` | `med` | `keep` | `-` | `invariant: terminal control codes` |
| `ts:src/config+project-config` | `src/top.ts:431` | `IDE_COMMANDS` | `vscode:code, zed:zed, webstorm:webstorm` | `editor binary per ide` | `user` | `low` | `configurable` | `ide.editors[{name,command,link}]` | `list of objects` |
| `ts:src/config+project-config` | `src/top.ts:1268` | `ALT_COMMANDS` | `zed:zeditor` | `alternative binary names` | `user` | `low` | `configurable` | `ide.editors[].alt-commands` | `fold into editors list` |
| `ts:src/config+project-config` | `src/turns-run.ts:35` | `KIND_OF_HEAD` | `code,codium,zed,zeditor,... -> kind` | `map editor binary to kind` | `user` | `low` | `configurable` | `ide.editors[]` | `same list as ide.editors` |
| `ts:src/config+project-config` | `src/file-links.ts:26` | `GITHUB_LINK` | `https://github.com/{owner}/{repo}/blob/{sha}/{relpath}#L{line}` | `file link template` | `user` | `low` | `configurable` | `ide.github-link` | `already configurable (ide.github); GHE hosts need this` |
| `ts:src/config+project-config` | `src/upgrade.ts:9` | `PACKAGE_NAME` | `@daviddudson/overbridge` | `npm package for upgrade` | `nobody` | `med` | `keep` | `-` | `invariant: identity` |
| `ts:src/config+project-config` | `src/agy.ts:13` | `AGY_DIR` | `.agents` | `agy agent dir` | `nobody` | `med` | `keep` | `-` | `protocol: agy layout` |
| `ts:src/config+project-config` | `src/agy.ts:16` | `AGY_BRIEF` | `AGENTS.md` | `agy brief filename` | `nobody` | `med` | `keep` | `-` | `protocol` |
| `ts:src/config+project-config` | `src/agy.ts:22` | `PLUGIN_FOLDERS` | `plugin,plugin-review` | `bundled skill dirs` | `nobody` | `low` | `keep` | `-` | `invariant` |
| `ts:src/config+project-config` | `src/mods.ts:14` | `MODS_MARKETPLACE` | `overbridge-mods` | `marketplace id for installed mods` | `nobody` | `med` | `keep` | `-` | `protocol` |
| `ts:src/config+project-config` | `src/mods.ts:203` | `BUNDLED_MODS_MARKETPLACE` | `overbridge-bundled-mods` | `bundled marketplace id` | `nobody` | `med` | `keep` | `-` | `protocol` |
| `ts:src/config+project-config` | `src/plugins.ts:157` | `REQUIRED_SKILLS` | `gh-stack` | `skills overbridge checks are installed` | `operator` | `low` | `configurable` | `plugins.required[{name,source}]` | `list of objects` |
| `ts:src/config+project-config` | `src/state.ts:19` | `TASK_BRANCH_PREFIX` | `task/` | `branch prefix for task workspaces` | `user` | `low` | `configurable` | `workspace.task-branch-prefix` |  |
| `ts:src/config+project-config` | `src/start.ts:270` | `STACK_SUFFIX` | `-stack` | `suffix for stack workspaces` | `user` | `low` | `configurable` | `workspace.stack-suffix` | `stack-* workspaces depend on it; coordinate` |
| `ts:src/config+project-config` | `src/admin.ts:7` | `ADMIN_PREFIX` | `admin-` | `admin workspace prefix` | `nobody` | `low` | `keep` | `-` | `invariant` |
| `ts:src/config+project-config` | `src/admin.ts:17` | `ADMIN_ASK` | `Edit,Write,NotebookEdit,Bash(git commit:*),...` | `tools admin workspaces must ask for` | `operator` | `med` | `configurable` | `guard.admin-ask (list)` |  |
| `ts:src/config+project-config` | `src/paths.ts:56` | `PLANS_DIR` | `.overbridge-plans` | `plans folder name` | `nobody` | `med` | `keep` | `-` | `protocol` |
| `ts:src/config+project-config` | `src/orphan.ts:15` | `OLD_PLANS_DIR` | `plans` | `legacy plans dir` | `nobody` | `low` | `delete` | `-` | `legacy name; hard-cut-2x-cleanup` |
| `ts:src/config+project-config` | `src/orphan.ts:18` | `GENERATED` | `.claude,CLAUDE.md,AGY_DIR,AGY_BRIEF,PLANS_DIR,plans,.DS_Store` | `files ignored when judging an orphan folder` | `operator` | `low` | `configurable` | `cleanup.generated-files (list)` |  |
| `ts:src/config+project-config` | `src/removed-env.ts:2` | `REMOVED` | `ROOT,NAME,SELF,SESSION` | `legacy WS_ env names reported as removed` | `nobody` | `low` | `delete` | `-` | `legacy WS_*; goes with hard-cut-2x-cleanup` |
| `ts:src/config+project-config` | `src/paths.ts:71` | `ORCHESTRATION_ENV` | `OVERBRIDGE_TAB` | `env var naming the tab` | `nobody` | `high` | `keep` | `-` | `protocol` |
| `ts:src/config+project-config` | `src/cpu-priority.ts:8` | `WORKSPACE_ENV` | `OVERBRIDGE_NAME` | `env var naming workspace` | `nobody` | `high` | `keep` | `-` | `protocol` |
| `ts:src/config+project-config` | `src/proc-tree.ts:10` | `ROOT_ENV` | `OVERBRIDGE_ROOT` | `root dir env var` | `nobody` | `high` | `keep` | `-` | `protocol` |
| `ts:src/config+project-config` | `src/agent-launch.ts:13` | `CODE_MODE_ENV` | `CLAUDE_CODE_EXPERIMENTAL_CODE_MODE` | `claude feature flag env` | `operator` | `low` | `configurable` | `agent.env (map name->value)` | `feature gate; set by launcher` |
| `ts:src/config+project-config` | `src/agent-launch.ts:27` | `RESERVED_ENV_PREFIX` | `OVERBRIDGE_` | `prefix users may not set` | `nobody` | `high` | `keep` | `-` | `security-boundary` |
| `ts:src/config+project-config` | `src/agent-launch.ts:89` | `DEFAULT_MODEL` | `default` | `model alias` | `user` | `low` | `configurable` | `agent.model` | `per-workspace default model` |
| `ts:src/config+project-config` | `src/agent-verify.ts:13` | `SKIP_VERIFY_ENV` | `OVERBRIDGE_NO_AGENT_CHECK` | `escape hatch env var` | `dev` | `low` | `keep` | `-` | `env override already OVERBRIDGE_*; fold into obd section env scheme` |
| `ts:src/config+project-config` | `src/commands.ts:660` | `NO_SUPERVISOR_ENV` | `OVERBRIDGE_NO_SUPERVISOR` | `escape hatch` | `dev` | `low` | `keep` | `-` | `dev switch` |
| `ts:src/config+project-config` | `src/turn-snapshot.ts:22` | `NO_SNAPSHOT_ENV` | `OVERBRIDGE_NO_TURN_SNAPSHOT` | `disable turn snapshots` | `user` | `low` | `configurable` | `turn.snapshot.enabled` | `feature gate as key` |
| `ts:src/config+project-config` | `src/render-stats.ts:9` | `STATS_ENV` | `OVERBRIDGE_RENDER_STATS` | `render stats debug` | `dev` | `low` | `keep` | `-` | `dev switch` |
| `ts:src/config+project-config` | `src/check-queue.ts:27` | `HELD_ENV` | `OVERBRIDGE_CHECK_HELD` | `marker env var` | `nobody` | `high` | `keep` | `-` | `protocol` |
| `ts:src/config+project-config` | `src/check-hold.ts:4` | `HOLD_ENV` | `OVERBRIDGE_CHECK_HOLD` | `marker env var` | `nobody` | `high` | `keep` | `-` | `protocol` |
| `ts:src/config+project-config` | `src/check-queue.ts:107` | `KILL_GRACE_ENV` | `OVERBRIDGE_CHECK_KILL_GRACE_MS` | `kill grace override` | `dev` | `low` | `configurable` | `checkq.kill-grace` | `replace env with OVERBRIDGE_CHECKQ_KILL_GRACE` |
| `ts:src/check*` | `src/check-queue.ts:91` | `TURN_POLL_MS` | `1000` | `queue poll while waiting a turn` | `operator` | `low` | `configurable` | `checkq.poll-interval` | `1s` |
| `ts:src/check*` | `src/check-queue.ts:102` | `LOAD_SETTLE_MS` | `60000` | `wait for load to settle before start` | `operator` | `med` | `configurable` | `checkq.load-settle` | `60s` |
| `ts:src/check*` | `src/check-queue.ts:103` | `MAX_SAMPLE_MS` | `15000` | `max CPU sample window` | `operator` | `low` | `configurable` | `checkq.cpu-sample-max` | `15s` |
| `ts:src/check*` | `src/check-queue.ts:104` | `DEFAULT_KILL_GRACE_MS` | `10000` | `SIGTERM to SIGKILL grace` | `operator` | `low` | `configurable` | `checkq.kill-grace` | `10s` |
| `ts:src/check*` | `src/check-queue.ts:205` | `MIN_CPU_WINDOW_MS` | `500` | `min window to judge stall` | `nobody` | `low` | `keep` | `-` | `invariant: sampling floor` |
| `ts:src/check*` | `src/check-queue.ts:353` | `SKIP_MIN_RUNS` | `3` | `runs before a check may be skipped by cache` | `operator` | `med` | `configurable` | `checkq.skip.min-runs` |  |
| `ts:src/check*` | `src/check-queue.ts:440` | `KILL_WAIT_MS` | `2000` | `wait after kill` | `nobody` | `low` | `keep` | `-` | `internal` |
| `ts:src/check*` | `src/check-queue.ts:564` | `BASH_TOOL_TIMEOUT_SECONDS` | `600` | `claude Bash tool hard timeout the queue must stay under` | `nobody` | `high` | `keep` | `-` | `protocol: external tool limit` |
| `ts:src/check*` | `src/check-queue.ts:567` | `GIVE_UP_MARGIN_SECONDS` | `30` | `margin under Bash timeout to give up` | `operator` | `med` | `configurable` | `checkq.give-up-margin` | `30s` |
| `ts:src/check*` | `src/check-queue.ts:741` | `STOP_SIGNALS` | `SIGINT,SIGTERM,SIGHUP` | `signals forwarded to child` | `nobody` | `low` | `keep` | `-` | `invariant` |
| `ts:src/check*` | `src/check-queue.ts:75` | `exit codes 75/76/77, 124, 137` | `CheckExit` | `exit code protocol` | `nobody` | `high` | `keep` | `-` | `protocol: skills read exit 75 and 124` |
| `ts:src/check*` | `src/check-hold.ts:10` | `JOIN_MARGIN_SECONDS` | `30` | `margin for joining a held run` | `operator` | `low` | `configurable` | `checkq.hold.join-margin` | `30s` |
| `ts:src/check*` | `src/check-summary.ts:53` | `QUEUED_EXIT` | `75` | `exit code when queued` | `nobody` | `high` | `keep` | `-` | `protocol` |
| `ts:src/check*` | `src/check-summary.ts:56` | `FAILURE_LINES` | `3` | `lines shown per failure` | `user` | `low` | `configurable` | `checkq.summary.failure-lines` |  |
| `ts:src/check*` | `src/check-summary.ts:59` | `FAILURE_FILES` | `15` | `failing files listed` | `user` | `low` | `configurable` | `checkq.summary.failure-files` |  |
| `ts:src/check*` | `src/check-summary.ts:193` | `FILE_REF/FILE_HEAD` | `ext list tsx?,jsx?,mjs,cjs,html,scss,css,json,rs,go,py,vue,svelte` | `extensions recognised in failure output` | `user` | `low` | `configurable` | `checkq.summary.languages[{lang,extensions}]` | `add language without code change` |
| `ts:src/check*` | `src/check-pass.ts:27` | `KEPT_PASSES` | `500` | `check pass records kept` | `operator` | `low` | `configurable` | `checkq.history.kept-passes` |  |
| `ts:src/check*` | `src/check-pass.ts:81` | `LS_FILES_MAX_BYTES` | `256MiB` | `git ls-files output cap` | `operator` | `low` | `configurable` | `checkq.ls-files-max` | `256MiB` |
| `ts:src/check*` | `src/check-pass.ts:256` | `FAILURE_MAX_AGE_MS` | `600000` | `how long a failure result is reusable` | `operator` | `med` | `configurable` | `checkq.failure-reuse` | `10m` |
| `ts:src/check*` | `src/check-pass.ts:259` | `TEST_FAILURE_MAX_AGE_MS` | `120000` | `reuse of failed test result` | `operator` | `med` | `configurable` | `checkq.test-failure-reuse` | `2m` |
| `ts:src/check*` | `src/check-pass.ts:285` | `TAIL_LINES` | `40` | `tail lines kept` | `user` | `low` | `configurable` | `checkq.tail.lines` |  |
| `ts:src/check*` | `src/check-pass.ts:286` | `TAIL_CHARS` | `4000` | `tail chars kept` | `user` | `low` | `configurable` | `checkq.tail.chars` |  |
| `ts:src/check*` | `src/check-output.ts:17` | `DEFAULT_TAIL` | `40` | `default output tail lines` | `user` | `low` | `configurable` | `checkq.tail.lines` | `same key as check-pass TAIL_LINES` |
| `ts:src/check*` | `src/check-output.ts:20` | `CAPTURE_CHARS` | `4000000` | `output capture cap` | `operator` | `low` | `configurable` | `checkq.capture-max` | `4MB` |
| `ts:src/check*` | `src/check-estimate.ts:18` | `KEPT_RUNS` | `20` | `runs kept for ETA estimate` | `operator` | `low` | `configurable` | `checkq.estimate.kept-runs` |  |
| `ts:src/check*` | `src/check-priority.ts:28` | `NICE_STEP` | `4` | `nice delta between classes` | `operator` | `low` | `configurable` | `checkq.priority.nice-step` |  |
| `ts:src/check*` | `src/check-priority.ts:121` | `OVERRIDES_FILE` | `order.state` | `file name` | `nobody` | `low` | `keep` | `-` | `format` |
| `ts:src/check*` | `src/check-changed.ts:12` | `DEFAULT_TARGETS` | `lint,typecheck,test` | `targets run by check-changed` | `user` | `low` | `configurable` | `checkq.changed.targets (list)` |  |
| `ts:src/check*` | `src/check-changed.ts:31` | `DEFAULT_TEST_ARGS` | `--changed,{base}` | `test args for changed mode` | `user` | `low` | `configurable` | `-` | `already configurable (check-changed.test-args)` |
| `ts:src/check*` | `src/check-queue.ts:91` | `TURN_POLL_MS` | `1000` | `queue poll while waiting a turn` | `operator` | `low` | `configurable` | `checkq.poll-interval` | `1s` |
| `ts:src/check*` | `src/check-queue.ts:102` | `LOAD_SETTLE_MS` | `60000` | `wait for load to settle before start` | `operator` | `med` | `configurable` | `checkq.load-settle` | `60s` |
| `ts:src/check*` | `src/check-queue.ts:103` | `MAX_SAMPLE_MS` | `15000` | `max CPU sample window` | `operator` | `low` | `configurable` | `checkq.cpu-sample-max` | `15s` |
| `ts:src/check*` | `src/check-queue.ts:104` | `DEFAULT_KILL_GRACE_MS` | `10000` | `SIGTERM to SIGKILL grace` | `operator` | `low` | `configurable` | `checkq.kill-grace` | `10s` |
| `ts:src/check*` | `src/check-queue.ts:205` | `MIN_CPU_WINDOW_MS` | `500` | `min window to judge stall` | `nobody` | `low` | `keep` | `-` | `invariant: sampling floor` |
| `ts:src/check*` | `src/check-queue.ts:353` | `SKIP_MIN_RUNS` | `3` | `runs before a check may be skipped by cache` | `operator` | `med` | `configurable` | `checkq.skip.min-runs` |  |
| `ts:src/check*` | `src/check-queue.ts:440` | `KILL_WAIT_MS` | `2000` | `wait after kill` | `nobody` | `low` | `keep` | `-` | `internal` |
| `ts:src/check*` | `src/check-queue.ts:564` | `BASH_TOOL_TIMEOUT_SECONDS` | `600` | `claude Bash tool hard timeout the queue must stay under` | `nobody` | `high` | `keep` | `-` | `protocol: external tool limit` |
| `ts:src/check*` | `src/check-queue.ts:567` | `GIVE_UP_MARGIN_SECONDS` | `30` | `margin under Bash timeout to give up` | `operator` | `med` | `configurable` | `checkq.give-up-margin` | `30s` |
| `ts:src/check*` | `src/check-queue.ts:741` | `STOP_SIGNALS` | `SIGINT,SIGTERM,SIGHUP` | `signals forwarded to child` | `nobody` | `low` | `keep` | `-` | `invariant` |
| `ts:src/check*` | `src/check-queue.ts:29` | `CheckExit` | `exit codes 75/76/77, 124, 137` | `exit code protocol` | `nobody` | `high` | `keep` | `-` | `protocol: skills read exit 75 and 124` |
| `ts:src/check*` | `src/check-hold.ts:10` | `JOIN_MARGIN_SECONDS` | `30` | `margin for joining a held run` | `operator` | `low` | `configurable` | `checkq.hold.join-margin` | `30s` |
| `ts:src/check*` | `src/check-summary.ts:53` | `QUEUED_EXIT` | `75` | `exit code when queued` | `nobody` | `high` | `keep` | `-` | `protocol` |
| `ts:src/check*` | `src/check-summary.ts:56` | `FAILURE_LINES` | `3` | `lines shown per failure` | `user` | `low` | `configurable` | `checkq.summary.failure-lines` |  |
| `ts:src/check*` | `src/check-summary.ts:59` | `FAILURE_FILES` | `15` | `failing files listed` | `user` | `low` | `configurable` | `checkq.summary.failure-files` |  |
| `ts:src/check*` | `src/check-summary.ts:193` | `FILE_REF/FILE_HEAD` | `ext list tsx?,jsx?,mjs,cjs,html,scss,css,json,rs,go,py,vue,svelte` | `extensions recognised in failure output` | `user` | `low` | `configurable` | `checkq.summary.languages[{lang,extensions}]` | `add language without code change` |
| `ts:src/check*` | `src/check-pass.ts:27` | `KEPT_PASSES` | `500` | `check pass records kept` | `operator` | `low` | `configurable` | `checkq.history.kept-passes` |  |
| `ts:src/check*` | `src/check-pass.ts:81` | `LS_FILES_MAX_BYTES` | `256MiB` | `git ls-files output cap` | `operator` | `low` | `configurable` | `checkq.ls-files-max` | `256MiB` |
| `ts:src/check*` | `src/check-pass.ts:256` | `FAILURE_MAX_AGE_MS` | `600000` | `how long a failure result is reusable` | `operator` | `med` | `configurable` | `checkq.failure-reuse` | `10m` |
| `ts:src/check*` | `src/check-pass.ts:259` | `TEST_FAILURE_MAX_AGE_MS` | `120000` | `reuse of failed test result` | `operator` | `med` | `configurable` | `checkq.test-failure-reuse` | `2m` |
| `ts:src/check*` | `src/check-pass.ts:285` | `TAIL_LINES` | `40` | `tail lines kept` | `user` | `low` | `configurable` | `checkq.tail.lines` |  |
| `ts:src/check*` | `src/check-pass.ts:286` | `TAIL_CHARS` | `4000` | `tail chars kept` | `user` | `low` | `configurable` | `checkq.tail.chars` |  |
| `ts:src/check*` | `src/check-output.ts:17` | `DEFAULT_TAIL` | `40` | `default output tail lines` | `user` | `low` | `configurable` | `checkq.tail.lines` | `same key as check-pass TAIL_LINES` |
| `ts:src/check*` | `src/check-output.ts:20` | `CAPTURE_CHARS` | `4000000` | `output capture cap` | `operator` | `low` | `configurable` | `checkq.capture-max` | `4MB` |
| `ts:src/check*` | `src/check-estimate.ts:18` | `KEPT_RUNS` | `20` | `runs kept for ETA estimate` | `operator` | `low` | `configurable` | `checkq.estimate.kept-runs` |  |
| `ts:src/check*` | `src/check-priority.ts:28` | `NICE_STEP` | `4` | `nice delta between classes` | `operator` | `low` | `configurable` | `checkq.priority.nice-step` |  |
| `ts:src/check*` | `src/check-priority.ts:121` | `OVERRIDES_FILE` | `order.state` | `file name` | `nobody` | `low` | `keep` | `-` | `format` |
| `ts:src/check*` | `src/check-changed.ts:12` | `DEFAULT_TARGETS` | `lint,typecheck,test` | `targets run by check-changed` | `user` | `low` | `configurable` | `checkq.changed.targets (list)` |  |
| `ts:src/check*` | `src/check-changed.ts:31` | `DEFAULT_TEST_ARGS` | `--changed,{base}` | `test args for changed mode` | `user` | `low` | `configurable` | `-` | `already configurable (check-changed.test-args)` |
| `ts:src/check*` | `src/check-scope.ts:23` | `TEST_TARGETS,SHELLS,RUNNERS,PACKAGE_MANAGERS,EXEC_SUBCOMMANDS,TEST_RUNNERS,PM_VALUE_FLAGS,COMMAND_FLAG_PROGRAMS,SCRIPT_INTERPRETERS (lines 23-60)` | `programs and flags the scope parser understands` |  | `user` | `med` | `configurable` | `checkq.scope.tools[{name,kind,value-flags}]` | `list of objects so new runners need no code` |
| `ts:src/check*` | `src/check-scope.ts:62` | `MAX_UNWRAP_DEPTH` | `8` | `wrapper unwrap depth` | `nobody` | `low` | `keep` | `-` | `invariant: recursion bound` |
| `ts:src/check*` | `src/check-scope.ts:64` | `SKIP_CACHE_ENV` | `NX_SKIP_NX_CACHE regex` | `treat nx cache bypass` | `nobody` | `low` | `keep` | `-` | `protocol` |
| `ts:src/check*` | `src/check-command.ts:11` | `SHELLS` | `sh,bash,zsh,dash` | `shells recognised` | `user` | `low` | `configurable` | `checkq.scope.tools` | `merge with check-scope list` |
| `ts:src/check*` | `src/heavy.ts:12` | `HEAVY_PROGRAMS` | `ng,ngc,ng-packagr,nx,tsc,vue-tsc,karma,cypress,playwright,...` | `programs routed to the heavy lane` | `operator` | `med` | `configurable` | `checkq.heavy.programs (list)` |  |
| `ts:src/check*` | `src/heavy.ts:15` | `LIGHT_NX` | `graph,show,list,report,reset,daemon,format:*,...` | `nx subcommands that stay light` | `operator` | `low` | `configurable` | `checkq.heavy.light-subcommands (list)` |  |
| `ts:src/check*` | `src/check-timeout.ts:4` | `TimeoutSource` | `default,heavy,rule,adaptive` | `labels` | `nobody` | `low` | `keep` | `-` | `format` |
| `ts:src/check*` | `src/main-red.ts:9` | `SLUG_RE` | `owner/repo regex` | `syntax` | `nobody` | `low` | `keep` | `-` | `format` |
| `ts:src/check*` | `src/nx-output.ts:1` | `nx output patterns` | `regexes` | `parses Nx run output` | `dev` | `low` | `keep` | `-` | `format: tool output grammar` |
| `ts:src/check*` | `src/bounded.ts:9` | `DEFAULT_TIMEOUT_SECONDS` | `pass 120, job 600, refresh 180, gh 60, git 30, query 15` | `bounded-run timeouts` | `operator` | `high` | `configurable` | `-` | `already configurable (timeouts.*)` |
| `ts:src/check*` | `src/bounded.ts:15` | `KILL_GRACE_MS` | `5000` | `term to kill grace` | `operator` | `low` | `configurable` | `obd.kill-grace` | `5s` |
| `ts:src/check*` | `src/bounded.ts:17` | `LATE_FIRE_SLACK_MS` | `30000` | `slack before declaring timer fired late` | `nobody` | `low` | `keep` | `-` | `invariant` |
| `ts:src/check*` | `src/bounded.ts:55` | `DEADLINE_TICK_MS` | `5000` | `deadline poll tick` | `operator` | `low` | `configurable` | `obd.deadline-tick` | `5s` |
| `ts:src/check*` | `src/util.ts:33` | `RUN_TIMEOUT_MS` | `900000` | `sync run default` | `operator` | `med` | `configurable` | `obd.run-timeout` | `15m` |
| `ts:src/check*` | `src/util.ts:52` | `RUN_ASYNC_TIMEOUT_MS` | `30000` | `async run default` | `operator` | `med` | `configurable` | `obd.run-async-timeout` | `30s` |
| `ts:src/watch+server+gh` | `src/watch-trigger.ts:9` | `WATCH_TICK_MS` | `60000` | `watch tick interval` | `operator` | `med` | `configurable` | `watch.tick` | `60s` |
| `ts:src/watch+server+gh` | `src/watch-trigger.ts:12` | `WATCH_STARTUP_MS` | `10000` | `delay before first tick` | `operator` | `low` | `configurable` | `watch.startup-delay` | `10s` |
| `ts:src/watch+server+gh` | `src/watch.ts:328` | `WATCH_RETRY_MS` | `1800000` | `retry delay after watch failure` | `operator` | `low` | `configurable` | `watch.retry` | `30m` |
| `ts:src/watch+server+gh` | `src/watch.ts:229` | `PUSH_AND_STOP` | `Then push and stop.` | `nudge text` | `user` | `low` | `configurable` | `watch.messages (map keyed by trigger kind)` | `prompt text` |
| `ts:src/watch+server+gh` | `src/watch.ts:250` | `RESTING` | `empty,idle,done,end` | `agent states considered at rest` | `nobody` | `med` | `keep` | `-` | `invariant: agent state machine` |
| `ts:src/watch+server+gh` | `src/watch-run.ts:77` | `WATCH_ROWS_MAX_AGE_MS` | `900000` | `watch rows cache age` | `operator` | `low` | `configurable` | `watch.rows-max-age` | `15m` |
| `ts:src/watch+server+gh` | `src/watch-run.ts:170` | `AGENT_START_GRACE_MS` | `300000` | `grace for agent to start` | `operator` | `med` | `configurable` | `watch.agent-start-grace` | `5m` |
| `ts:src/watch+server+gh` | `src/watch-run.ts:173` | `MAX_RESPAWNS_PER_TICK` | `2` | `agents respawned per tick` | `operator` | `med` | `configurable` | `watch.max-respawns-per-tick` |  |
| `ts:src/watch+server+gh` | `src/watch-hints.ts:19` | `HINT_MAX_AGE_MS` | `900000` | `hint freshness` | `operator` | `low` | `configurable` | `watch.hint-max-age` | `15m` |
| `ts:src/watch+server+gh` | `src/watch-turn.ts:5` | `WATCH_MARKER` | `overbridge watch:` | `marker prefixed to watch messages` | `nobody` | `high` | `keep` | `-` | `protocol: guard and history match it` |
| `ts:src/watch+server+gh` | `src/watch-digest.ts:12` | `MAX_DIGEST_CHARS` | `1800` | `digest size` | `user` | `low` | `configurable` | `watch.digest.max-chars` |  |
| `ts:src/watch+server+gh` | `src/watch-digest.ts:14` | `MAX_THREADS 8, MAX_FAILING 4, MAX_FILES 8, SNIPPET_CHARS 100, NAME_CHARS 60 (lines 14-18)` | `digest shape` |  | `user` | `low` | `configurable` | `watch.digest.{threads,failing,files,snippet-chars}` |  |
| `ts:src/watch+server+gh` | `src/nudge.ts:24` | `MAX_FAILING` | `10` | `failing checks named in nudge` | `user` | `low` | `configurable` | `watch.digest.failing` |  |
| `ts:src/watch+server+gh` | `src/nudge.ts:20` | `FAILED_CONCLUSIONS` | `FAILURE,TIMED_OUT,STARTUP_FAILURE,ACTION_REQUIRED` | `CI states counted failed` | `operator` | `low` | `keep` | `-` | `protocol: GitHub enum (also pr-checks.ts:23, top.ts:128, block-pr.ts:29: dedupe)` |
| `ts:src/watch+server+gh` | `src/pr-checks.ts:23` | `FAIL_STATES` | `FAILURE,ERROR,TIMED_OUT,ACTION_REQUIRED,STARTUP_FAILURE` | `failed CI states` | `nobody` | `low` | `keep` | `-` | `protocol: GitHub enum` |
| `ts:src/watch+server+gh` | `src/reviewers.ts:40` | `RATE_LIMITED` | `rate limited by coderabbit.ai` | `bot reply text to detect quota` | `operator` | `low` | `configurable` | `watch.reviewers[{login,kind,rate-limit-pattern}]` | `per-bot pattern` |
| `ts:src/watch+server+gh` | `src/rate-limit.ts:42` | `DEFAULT_PAUSE_MS` | `300000` | `pause after GitHub rate limit` | `operator` | `med` | `configurable` | `gh.rate-limit.default-pause` | `5m` |
| `ts:src/watch+server+gh` | `src/rate-limit.ts:45` | `MIN_PAUSE_MS` | `30000` | `min pause` | `operator` | `low` | `configurable` | `gh.rate-limit.min-pause` | `30s` |
| `ts:src/watch+server+gh` | `src/rate-limit.ts:46` | `MAX_PAUSE_MS` | `3900000` | `max pause` | `operator` | `low` | `configurable` | `gh.rate-limit.max-pause` | `65m` |
| `ts:src/watch+server+gh` | `src/server.ts:67` | `CLAIMED_TTL_MS` | `5000` | `obd claimed cache ttl` | `operator` | `low` | `configurable` | `obd.cache.claimed-ttl` | `5s` |
| `ts:src/watch+server+gh` | `src/server.ts:69` | `TOP_TTL_MS` | `60000` | `top view cache ttl` | `operator` | `low` | `configurable` | `obd.cache.top-ttl` | `60s` |
| `ts:src/watch+server+gh` | `src/server.ts:70` | `TOP_STALE_MS` | `600000` | `top stale-while-revalidate` | `operator` | `low` | `configurable` | `obd.cache.top-stale` | `10m` |
| `ts:src/watch+server+gh` | `src/server.ts:73` | `PERF_TTL_MS` | `5000` | `perf cache ttl` | `operator` | `low` | `configurable` | `obd.cache.perf-ttl` | `5s` |
| `ts:src/watch+server+gh` | `src/server.ts:74` | `PERF_STALE_MS` | `60000` | `perf stale` | `operator` | `low` | `configurable` | `obd.cache.perf-stale` | `60s` |
| `ts:src/watch+server+gh` | `src/server.ts:77` | `PRLIST_TTL_MS` | `30000` | `prlist cache ttl` | `operator` | `low` | `configurable` | `obd.cache.prlist-ttl` | `30s` |
| `ts:src/watch+server+gh` | `src/server.ts:78` | `PRLIST_STALE_MS` | `1800000` | `prlist stale` | `operator` | `low` | `configurable` | `obd.cache.prlist-stale` | `30m` |
| `ts:src/watch+server+gh` | `src/server.ts:81` | `SWEEP_TICK_MS` | `5000` | `server sweep tick` | `operator` | `low` | `configurable` | `obd.sweep-tick` | `5s` |
| `ts:src/watch+server+gh` | `src/server.ts:82` | `IDLE_EXIT_MS` | `600000` | `server exits after idle` | `operator` | `med` | `configurable` | `obd.idle-exit` | `10m; 0 = never` |
| `ts:src/watch+server+gh` | `src/server.ts:85` | `MAX_REFRESHES` | `4` | `concurrent refreshes` | `operator` | `med` | `configurable` | `obd.max-refreshes` |  |
| `ts:src/watch+server+gh` | `src/server.ts:740` | `PRLIST_WORKER_TIMEOUT_MS` | `150000` | `prlist worker timeout` | `operator` | `low` | `configurable` | `obd.worker-timeout.prlist` | `2.5m` |
| `ts:src/watch+server+gh` | `src/server.ts:821` | `workerCall timeoutMs` | `120000` | `default worker call timeout` | `operator` | `low` | `configurable` | `obd.worker-timeout.default` | `2m` |
| `ts:src/watch+server+gh` | `src/server-client.ts:11` | `REFRESH_TIMEOUT_MS` | `270000` | `client wait for refresh` | `operator` | `low` | `configurable` | `obd.client.refresh-timeout` | `4.5m` |
| `ts:src/watch+server+gh` | `src/server-client.ts:61` | `WORKLIST_TIMEOUT_MS` | `600000` | `client wait for worklist` | `operator` | `low` | `configurable` | `obd.client.worklist-timeout` | `10m` |
| `ts:src/watch+server+gh` | `src/server-client.ts:84` | `PRLIST_TIMEOUT_MS` | `180000` | `client wait for prlist` | `operator` | `low` | `configurable` | `obd.client.prlist-timeout` | `3m` |
| `ts:src/watch+server+gh` | `src/server-net.ts:15` | `SOCKET_PATH_MAX` | `104` | `unix socket path limit (macOS)` | `nobody` | `high` | `keep` | `-` | `protocol: OS limit` |
| `ts:src/watch+server+gh` | `src/server-net.ts:18` | `START_LOCK_MS` | `30000` | `server start lock` | `operator` | `low` | `configurable` | `obd.start-lock` | `30s` |
| `ts:src/watch+server+gh` | `src/server-net.ts:19` | `VERSION_HEADER,CLIENT_START_HEADER,BUILD_HEADER (lines 19-25)` | `x-overbridge-*` | `HTTP headers` | `nobody` | `high` | `keep` | `-` | `protocol` |
| `ts:src/watch+server+gh` | `src/server-net.ts:46` | `SERVER_STEM` | `server` | `socket/pid file stem` | `nobody` | `high` | `keep` | `-` | `protocol` |
| `ts:src/watch+server+gh` | `src/server-net.ts:49` | `UPSTREAM_STEM` | `server-ts` | `TS server file stem while Rust obd runs beside it` | `nobody` | `med` | `delete` | `-` | `dies with TS server port` |
| `ts:src/watch+server+gh` | `src/server-net.ts:180` | `OBD_PASSES` | `usage,reap,reclaim,priority` | `passes obd owns` | `dev` | `low` | `keep` | `-` | `invariant (see pass-schedule.ts:8 PASS_ORDER)` |
| `ts:src/watch+server+gh` | `src/server-net.ts:216` | `PID_WRITE_GRACE_MS` | `2000` | `wait for pid file` | `nobody` | `low` | `keep` | `-` | `internal` |
| `ts:src/watch+server+gh` | `src/server-events.ts:7` | `HEARTBEAT_MS` | `15000` | `SSE heartbeat` | `operator` | `low` | `configurable` | `obd.events.heartbeat` | `15s` |
| `ts:src/watch+server+gh` | `src/events-client.ts:11` | `STALE_STREAM_MS 45000, RECONNECT_MIN_MS 1000, RECONNECT_MAX_MS 30000` | `SSE client reconnect` |  | `operator` | `low` | `configurable` | `obd.events.{stale,reconnect-min,reconnect-max}` |  |
| `ts:src/watch+server+gh` | `src/server-watchdog.ts:8` | `HUNG_MS 30000, BEAT_MS 1000, CHECK_MS 5000` | `hung-server watchdog` |  | `operator` | `med` | `configurable` | `obd.watchdog.{hung,beat,check}` |  |
| `ts:src/watch+server+gh` | `src/server-export.ts:11` | `EXPORT_TICK 15000, MIN_INTERVAL 60000, ONLINE_INTERVAL 3600000` | `history export cadence` |  | `operator` | `low` | `configurable` | `obd.export.{tick,min-interval,online-interval}` |  |
| `ts:src/watch+server+gh` | `src/pass-schedule.ts:13` | `TICK_SLACK_MS` | `1000` | `pass scheduling slack` | `nobody` | `low` | `keep` | `-` | `internal` |
| `ts:src/watch+server+gh` | `src/usage-file.ts:11` | `USAGE_PASS_MS` | `10000` | `usage sample pass` | `operator` | `low` | `configurable` | `obd.passes.usage.interval` | `10s` |
| `ts:src/watch+server+gh` | `src/reap.ts:13` | `REAP_PASS_MS` | `60000` | `reap pass interval` | `operator` | `low` | `configurable` | `obd.passes.reap.interval` | `60s` |
| `ts:src/watch+server+gh` | `src/reclaim-run.ts:4` | `RECLAIM_PASS_MS` | `20000` | `reclaim pass interval` | `operator` | `med` | `configurable` | `obd.passes.reclaim.interval` | `20s` |
| `ts:src/watch+server+gh` | `src/cpu-priority-run.ts:4` | `PRIORITY_PASS_MS` | `20000` | `priority pass interval` | `operator` | `low` | `configurable` | `obd.passes.priority.interval` | `20s` |
| `ts:src/watch+server+gh` | `src/reap.ts:16` | `REAPED_KEEP_MS` | `604800000` | `how long reaped records kept` | `operator` | `low` | `configurable` | `obd.passes.reap.keep` | `7d` |
| `ts:src/watch+server+gh` | `src/reap.ts:19` | `TERM_GRACE_MS` | `3000` | `reap SIGTERM grace` | `operator` | `low` | `configurable` | `obd.passes.reap.term-grace` | `3s` |
| `ts:src/watch+server+gh` | `src/reap.ts:294` | `TMP_GRACE_MS` | `60000` | `tmp file age before reap` | `operator` | `low` | `configurable` | `obd.passes.reap.tmp-grace` | `60s` |
| `ts:src/watch+server+gh` | `src/sweep-trigger.ts:10` | `MERGE_SWEEP_MS` | `60000` | `merge sweep interval` | `operator` | `med` | `configurable` | `obd.passes.merge-sweep.interval` | `60s` |
| `ts:src/watch+server+gh` | `src/sweep-trigger.ts:42` | `SERVER_CHECK_MS` | `10000` | `server liveness check` | `operator` | `low` | `configurable` | `obd.server-check` | `10s` |
| `ts:src/watch+server+gh` | `src/merge-sweep.ts:20` | `REMOVE_RETRY_MS 30m, REMOVE_RETRY_MAX_MS 24h` | `retry of failed auto-remove` |  | `operator` | `low` | `configurable` | `obd.passes.merge-sweep.{retry,retry-max}` |  |
| `ts:src/watch+server+gh` | `src/auto-remove.ts:11` | `GIT_RECHECK_MS` | `10000` | `git recheck before remove` | `operator` | `low` | `configurable` | `obd.passes.merge-sweep.git-recheck` | `10s` |
| `ts:src/watch+server+gh` | `src/state.ts:245` | `LOCK_WAIT_MS 15000, LOCK_STALE_MS 60000` | `state.json lock` |  | `operator` | `med` | `configurable` | `obd.state.lock-{wait,stale}` |  |
| `ts:src/watch+server+gh` | `src/state.ts:411` | `REMOVING_GRACE_MS` | `30000` | `grace for workspace being removed` | `operator` | `low` | `configurable` | `obd.state.removing-grace` | `30s` |
| `ts:src/watch+server+gh` | `src/state.ts:241` | `STATE_FILE` | `state.json` | `file name` | `nobody` | `high` | `keep` | `-` | `protocol` |
| `ts:src/watch+server+gh` | `src/pm/provider.ts:121` | `SLUG_MAX` | `40` | `branch slug max length` | `user` | `low` | `configurable` | `workspace.branch.slug-max` |  |
| `ts:src/watch+server+gh` | `src/prs-refresh.ts:23` | `PRS_PER_CALL 4, PARALLEL_CALLS 4, MERGED_PAGE_SIZE 10, MERGED_WINDOW_MS 24h` | `PR list query shape` |  | `operator` | `low` | `configurable` | `gh.prs.{per-call,parallel,merged-page,merged-window}` |  |
| `ts:src/watch+server+gh` | `src/prs-refresh.ts:68` | `BOT_TYPE` | `Bot` | `GitHub author type` | `nobody` | `low` | `keep` | `-` | `protocol` |
| `ts:src/watch+server+gh` | `src/pr-batch.ts:15` | `PRS_PER_QUERY 20, BATCH_WINDOW 250, PR_TTL 60000, PR_SETTLED_TTL 180000, PR_STALE 600000` | `PR batch cache` |  | `operator` | `low` | `configurable` | `gh.pr-cache.{per-query,window,ttl,settled-ttl,stale}` | `overlaps gh-bulk keys` |
| `ts:src/watch+server+gh` | `src/prlist-probe.ts:7` | `MAX_PAGE_SIZE 100, PAGE_HEADROOM 5` | `search page` |  | `nobody` | `med` | `keep` | `-` | `protocol: GitHub max page 100` |
| `ts:src/watch+server+gh` | `src/prlist-refresh.ts:23` | `FULL_MAX_AGE_MS` | `600000` | `full refresh age` | `operator` | `low` | `configurable` | `gh.prlist.full-max-age` | `10m` |
| `ts:src/watch+server+gh` | `src/prlist-refresh.ts:95` | `NOTIF_RETRY_MS` | `600000` | `notification probe retry` | `operator` | `low` | `configurable` | `gh.prlist.notif-retry` | `10m` |
| `ts:src/watch+server+gh` | `src/prlist-run.ts:53` | `PRLIST_REFRESH_MS` | `60000` | `prlist refresh` | `operator` | `low` | `configurable` | `gh.prlist.refresh` | `60s` |
| `ts:src/watch+server+gh` | `src/notif-probe.ts:11` | `NOTIFS_PER_PAGE 50, MAX_POLL_SECONDS 300, DEFAULT_POLL_SECONDS 60` | `notification poll` |  | `operator` | `low` | `configurable` | `gh.notifications.{per-page,poll}` | `MAX_POLL is GitHub X-Poll-Interval cap: keep` |
| `ts:src/watch+server+gh` | `src/gh-bulk.ts:24` | `COMMENTS_KEPT 10, COMMENT_MAX_CHARS 2000, BODY_MAX 20000, ITEMS_PER_QUERY 40` | `bulk fetch shape` |  | `operator` | `low` | `configurable` | `gh.bulk.{comments,comment-chars,body-chars,items-per-query}` |  |
| `ts:src/watch+server+gh` | `src/gh-bulk-api.ts:23` | `MAX_NUMBERS 200, MAX_LIST 100` | `bulk api caps` |  | `operator` | `low` | `configurable` | `gh.bulk.{max-numbers,max-list}` |  |
| `ts:src/watch+server+gh` | `src/cleanup-gather.ts:42` | `PR_FACT_TTL 60000, CLEANUP_FACT_TTL 120000, IMMUTABLE_MAX_AGE 30d` | `cleanup caches` |  | `operator` | `low` | `configurable` | `life.cleanup.{fact-ttl,immutable-max-age}` |  |
| `ts:src/watch+server+gh` | `src/cleanup-gather.ts:166` | `PR_SEARCH_LIMIT` | `30` | `PRs searched per repo` | `operator` | `low` | `configurable` | `life.cleanup.pr-search-limit` |  |
| `ts:src/watch+server+gh` | `src/cleanup-rounds.ts:12` | `READ_CONCURRENCY 24, MAX_ROUNDS 6` | `cleanup read fan-out` |  | `operator` | `low` | `configurable` | `life.cleanup.{concurrency,max-rounds}` |  |
| `ts:src/watch+server+gh` | `src/commands.ts` | `REMOVE_GIT_TIMEOUT 15m, REMOVE_TERM_GRACE 3s` | `rm git and process-stop limits` |  | `operator` | `low` | `configurable` | `life.remove.{git-timeout,term-grace,tab-gone-timeout,tab-gone-poll}` | `done: the Rust rm and its background worker read them from the section` |
| `ob-life` | `src/cleanup_rounds.rs` | `GH_LIMIT 30s, OTHER_LIMIT 15m` | `cleanup read time limits` |  | `operator` | `low` | `configurable` | `life.cleanup.{gh-timeout,git-timeout}` | `done: the Rust cleanup report reads them from the section` |
| `ts:src/watch+server+gh` | `src/cleanup-log.ts:27` | `CLEANUP_LOG_LIMIT` | `20` | `cleanup log rows` | `user` | `low` | `configurable` | `ui.cleanup-log-limit` |  |
| `ts:src/watch+server+gh` | `src/cleanup-log.ts:83` | `RECENTLY_FINISHED_MAX` | `5` | `recently finished shown` | `user` | `low` | `configurable` | `ui.sidebar.recently-finished` |  |
| `ts:src/watch+server+gh` | `src/value-cache.ts:14` | `USER_TTL 1h, MERGE_SETTINGS_TTL 1h, KEEP 90d` | `gh value cache` |  | `operator` | `low` | `configurable` | `gh.value-cache.{user-ttl,merge-settings-ttl,keep}` |  |
| `ts:src/watch+server+gh` | `src/pm/cache.ts:59` | `TITLE_TTL_MS` | `600000` | `ticket title cache` | `operator` | `low` | `configurable` | `pm.title-ttl` | `10m` |
| `ts:src/watch+server+gh` | `src/pm/board-jira.ts:9` | `DEFAULT_WORKLIST_JQL` | `(sprint in openSprints() OR statusCategory = "In Progress")` | `jira worklist query` | `user` | `low` | `configurable` | `-` | `already configurable (project-management.worklist-jql)` |
| `ts:src/watch+server+gh` | `src/pm/board-jira.ts:150` | `PARENT_TTL_MS` | `600000` | `jira parent cache` | `operator` | `low` | `configurable` | `pm.parent-ttl` | `10m` |
| `ts:src/watch+server+gh` | `src/pm/jira.ts:22` | `MAX_LINEAGE 5, MAX_ANCESTORS 10` | `jira epic walk depth` |  | `operator` | `low` | `configurable` | `pm.max-ancestors` | `also src/pm/github.ts:17` |
| `ts:src/watch+server+gh` | `src/pm/board-github.ts:47` | `MAX_PAGES` | `50` | `board pages cap` | `operator` | `low` | `configurable` | `pm.board-max-pages` |  |
| `ts:src/watch+server+gh` | `src/server-worklist.ts:11` | `BOARD_STALE_MS` | `600000` | `board stale` | `operator` | `low` | `configurable` | `obd.cache.board-stale` | `10m` |
| `ts:src/watch+server+gh` | `src/worklist-data.ts:19` | `WORKLIST_REFRESH_MS` | `60000` | `worklist refresh` | `operator` | `low` | `configurable` | `ui.worklist.refresh` | `60s` |
| `ts:src/watch+server+gh` | `src/worklist-run.ts:39` | `FROZEN_REFRESH_MS` | `30000` | `frozen refresh` | `user` | `low` | `configurable` | `ui.frozen.refresh` | `30s` |
| `ts:src/guard+request+review+history+ui` | `src/request-policy.ts:7` | `ARGV_MAX_ITEMS 64, ARGV_ITEM_MAX 4096, ARGV_TOTAL_MAX 32768, WHY_MAX 1000 (lines 7-10)` | `limits on requested commands` |  | `operator` | `high` | `keep` | `-` | `security-boundary` |
| `ts:src/guard+request+review+history+ui` | `src/request-policy.ts:38` | `PRIVILEGE` | `sudo,sudoedit,doas,su,pkexec,run0` | `privilege escalators always denied` | `nobody` | `high` | `keep` | `-` | `security-boundary` |
| `ts:src/guard+request+review+history+ui` | `src/request-policy.ts:102` | `GIT_GLOBAL_OK, GIT_LONG, GIT_PUSH_OK, GH_DENIED, NIX_DENIED, FIND_DENIED, TAR_DENIED, RECURSIVE_CHECKED (102-181)` | `per-tool allow/deny option lists` |  | `nobody` | `high` | `keep` | `-` | `security-boundary: hard deny list (user allow list is request.allow)` |
| `ts:src/guard+request+review+history+ui` | `src/request-policy.ts:260` | `HOME_PROTECTED, ETC_PROTECTED, COMPONENT_PROTECTED, BASENAME_PROTECTED, GIT_GUARDED (260-264)` | `protected paths` |  | `nobody` | `high` | `keep` | `-` | `security-boundary` |
| `ts:src/guard+request+review+history+ui` | `src/request-run.ts:82` | `KEEP` | `HOME,USER,LOGNAME,LANG,LC_ALL,LC_CTYPE,TZ` | `env passed to request command` | `nobody` | `high` | `keep` | `-` | `security-boundary (extend via request.env)` |
| `ts:src/guard+request+review+history+ui` | `src/request-run.ts:85` | `GIT_HARDENING, GIT_RUNNING_KEY (85-140)` | `git config hardening` |  | `nobody` | `high` | `keep` | `-` | `security-boundary` |
| `ts:src/guard+request+review+history+ui` | `src/request-run.ts:172` | `DRAIN_GRACE_MS 2000, OVERLAP_BYTES 512` | `output drain` |  | `nobody` | `low` | `keep` | `-` | `internal` |
| `ts:src/guard+request+review+history+ui` | `src/request-redact.ts:7` | `SECRETS` | `regex list of secret shapes` | `redaction patterns` | `operator` | `med` | `configurable` | `request.redact[{name,pattern}]` | `extend only; built-ins stay` |
| `ts:src/guard+request+review+history+ui` | `src/request-store.ts:85` | `ID_RE` | `[0-9a-f]{32}` | `request id syntax` | `nobody` | `low` | `keep` | `-` | `format` |
| `ts:src/guard+request+review+history+ui` | `src/request-store.ts:86` | `KEEP_MS 24h, RUNNER_SLACK_MS 60000, LOCK_WAIT_MS 5000, LOCK_STALE_MS 10000 (86-98)` | `request store` |  | `operator` | `low` | `configurable` | `request.store.{keep,lock-wait,lock-stale}` |  |
| `ts:src/guard+request+review+history+ui` | `src/request-cmd.ts:25` | `EXIT_PENDING 75, EXIT_EXPIRED 76, EXIT_REFUSED 77` | `exit code protocol` |  | `nobody` | `high` | `keep` | `-` | `protocol` |
| `ts:src/guard+request+review+history+ui` | `src/request-cmd.ts:71` | `DEFAULT_WAIT_SECONDS` | `100` | `how long request waits for approval` | `user` | `low` | `configurable` | `request.wait` | `100s` |
| `ts:src/guard+request+review+history+ui` | `src/requests-run.ts:13` | `REQUESTS_REFRESH_MS` | `1000` | `inbox refresh` | `user` | `low` | `configurable` | `ui.requests.refresh` | `1s` |
| `ts:src/guard+request+review+history+ui` | `src/proposal.ts:33` | `WHY_LIMIT 2000, PATCH_LIMIT 65536, OPEN_LIMIT 20` | `propose-change limits` |  | `operator` | `med` | `configurable` | `proposal.{why-limit,patch-limit,open-limit}` |  |
| `ts:src/guard+request+review+history+ui` | `src/proposal.ts:38` | `CONFIG_NAME` | `config.yml` | `root config protected from proposals` | `nobody` | `high` | `keep` | `-` | `security-boundary` |
| `ts:src/guard+request+review+history+ui` | `crates/ob-propose/src/cmd.rs:358` | `DEFAULT_TIMEOUT_SECONDS` | `1800` | `proposal review wait` | `user` | `low` | `configurable` | `proposal.timeout` | `30m` |
| `ts:src/guard+request+review+history+ui` | `crates/ob-propose/src/review.rs:15` | `REVIEW_POLL_MS 500, UI_GRACE_MS 15000` | `poll and grace` |  | `operator` | `low` | `configurable` | `proposal.{poll,ui-grace}` |  |
| `ts:src/guard+request+review+history+ui` | `crates/ob-propose-ui/src/tty.rs:19` | `PANE_POLL_MS` | `400` | `pane poll` | `nobody` | `low` | `keep` | `-` | `internal` |
| `ts:src/guard+request+review+history+ui` | `crates/ob-propose/src/apply.rs:10` | `APPLY_TIMEOUT_MS` | `30000` | `git apply timeout` | `operator` | `low` | `configurable` | `-` | `use timeouts.git` |
| `ts:src/guard+request+review+history+ui` | `src/rm-allow.ts:11` | `RM_TOOL` | `mcp__overbridge__rm` | `tool name guard permits` | `nobody` | `med` | `keep` | `-` | `protocol` |
| `ts:src/guard+request+review+history+ui` | `src/denial.ts:11` | `MAX_REASON` | `160` | `denial reason cap` | `nobody` | `low` | `keep` | `-` | `internal` |
| `ts:src/guard+request+review+history+ui` | `src/hooks.ts:25` | `OUTPUT_TAIL_CHARS` | `400` | `hook output kept` | `operator` | `low` | `configurable` | `guard.hook-output-chars` |  |
| `ts:src/guard+request+review+history+ui` | `src/scaffold.ts:217` | `GUARD_TIMEOUT 30, HOOK_TIMEOUT 15, STATE_HOOK_TIMEOUT 60 seconds (217-223)` | `timeouts written into Claude settings hooks` |  | `operator` | `med` | `configurable` | `guard.hook-timeouts (map keyed by hook kind)` |  |
| `ts:src/guard+request+review+history+ui` | `src/scaffold.ts:19` | `MCP_SERVER` | `overbridge` | `mcp server name` | `nobody` | `high` | `keep` | `-` | `protocol` |
| `ts:src/guard+request+review+history+ui` | `src/scaffold.ts:71` | `FINISH_ASK_ONLY` | `rule text for CLAUDE.md` | `template text` | `nobody` | `low` | `keep` | `-` | `template` |
| `ts:src/guard+request+review+history+ui` | `src/bash-pattern.ts:13` | `MAX_PATTERN` | `200` | `bash permission pattern length` | `nobody` | `low` | `keep` | `-` | `internal` |
| `ts:src/guard+request+review+history+ui` | `src/bash-pattern.ts:16` | `SUBCOMMANDS` | `git,gh,cargo,nix,docker,kubectl,systemctl,go,brew,terraform,helm,...` | `programs whose 2nd word matters` | `user` | `med` | `configurable` | `guard.subcommand-programs (list)` | `same list in history.ts:64` |
| `ts:src/guard+request+review+history+ui` | `src/bash-pattern.ts:27` | `RUNNERS` | `bunx,npx,pnpx,xargs,timeout,env,time,nice,sudo` | `wrapper programs unwrapped` | `user` | `low` | `configurable` | `guard.wrappers (list)` |  |
| `ts:src/guard+request+review+history+ui` | `src/bash-pattern.ts:112` | `TARGETS` | `build,test,lint,typecheck,serve,e2e,format,dev,start,...` | `task names recognised` | `user` | `low` | `configurable` | `guard.task-names (list)` |  |
| `ts:src/guard+request+review+history+ui` | `src/bash-pattern.ts:294` | `WRITES` | `regex of write idioms` | `detects writes in scripts` | `dev` | `low` | `keep` | `-` | `format` |
| `ts:src/guard+request+review+history+ui` | `src/history.ts:64` | `SUBCOMMAND_PROGRAMS` | `git,gh,cargo,nix,docker,...` | `duplicate of bash-pattern SUBCOMMANDS` | `user` | `low` | `configurable` | `history.subcommand-programs` | `dedupe with guard list` |
| `ts:src/guard+request+review+history+ui` | `src/history.ts:95` | `PASSIVE_PROGRAMS` | `sed,awk,rg,grep,fd,find,cat,bat,ls,eza,head,tail,wc,echo,...` | `programs classed passive (read-only)` | `user` | `low` | `configurable` | `history.classes.passive (list)` |  |
| `ts:src/guard+request+review+history+ui` | `src/history.ts:182` | `TASK_RUNNERS, PACKAGE_MANAGERS, VALUE_FLAGS, EXEC_WORDS (182-191)` | `just,make,task,nx,turbo,mise; bun,npm,pnpm,yarn` | `runner classification` | `user` | `low` | `configurable` | `history.runners[{name,kind,value-flags}]` | `list of objects` |
| `ts:src/guard+request+review+history+ui` | `src/history.ts:179` | `REDACTED_MAX_CHARS` | `500` | `command text kept` | `operator` | `med` | `configurable` | `history.redacted-max-chars` | `privacy: lowering is safe` |
| `ts:src/guard+request+review+history+ui` | `src/history.ts:682` | `MAX_FILE_BYTES` | `4194304` | `history file rotation` | `operator` | `med` | `configurable` | `history.max-file` | `4MiB` |
| `ts:src/guard+request+review+history+ui` | `src/history.ts:1169` | `AWAY_AFTER_MS` | `1800000` | `idle gap counted as away` | `user` | `low` | `configurable` | `history.away-after` | `30m` |
| `ts:src/guard+request+review+history+ui` | `src/history.ts:23` | `CLAUDE_EVENTS` | `SessionStart,UserPromptSubmit,PreToolUse,...` | `hook events recorded` | `nobody` | `med` | `keep` | `-` | `protocol: Claude hook events` |
| `ts:src/guard+request+review+history+ui` | `src/history.ts:992` | `BLOCKING_NOTICES, QUESTION_TOOLS` | `permission_prompt,elicitation_dialog; AskUserQuestion,ExitPlanMode` | `events counted as user-wait` | `nobody` | `med` | `keep` | `-` | `protocol (tool names)` |
| `ts:src/guard+request+review+history+ui` | `src/hook-timing.ts:12` | `HOOK_TIMING_MAX_BYTES` | `1048576` | `hook timing file cap` | `operator` | `low` | `configurable` | `history.hook-timing-max` | `1MiB` |
| `ts:src/guard+request+review+history+ui` | `src/job-record.ts:14` | `JOB_HISTORY_MAX_BYTES` | `1048576` | `job history cap` | `operator` | `low` | `configurable` | `history.job-max` | `1MiB` |
| `ts:src/guard+request+review+history+ui` | `src/usage-stats.ts:28` | `USAGE_MAX_BYTES` | `16777216` | `usage file cap` | `operator` | `low` | `configurable` | `history.usage-max` | `16MiB` |
| `ts:src/guard+request+review+history+ui` | `src/usage-stats.ts:47` | `SERIES_BUCKETS` | `60` | `usage chart buckets` | `user` | `low` | `configurable` | `ui.perf.series-buckets` |  |
| `ts:src/guard+request+review+history+ui` | `src/usage.ts:224` | `FRESH_TRANSCRIPT_BYTES 256KiB, MAX_READ_BYTES 8MiB` | `transcript read caps` |  | `operator` | `low` | `configurable` | `history.transcript.{fresh,max-read}` |  |
| `ts:src/guard+request+review+history+ui` | `src/usage-series.ts:72` | `GAP_INTERVALS` | `2.5` | `gap multiple that breaks chart` | `nobody` | `low` | `keep` | `-` | `internal` |
| `ts:src/guard+request+review+history+ui` | `src/usage-series.ts:220` | `PRESSURE_MEM_PERCENT` | `90` | `memory pressure colour threshold` | `user` | `low` | `configurable` | `ui.perf.pressure-mem` |  |
| `ts:src/guard+request+review+history+ui` | `src/limits.ts:27` | `FIVE_HOUR_SECS 18000, WEEK_SECS 604800` | `Claude limit windows` |  | `nobody` | `high` | `keep` | `-` | `protocol: Anthropic limits` |
| `ts:src/guard+request+review+history+ui` | `src/limits.ts:34` | `LIMITS_STALE_MS` | `21600000` | `limits sample stale` | `operator` | `low` | `configurable` | `history.limits-stale` | `6h` |
| `ts:src/guard+request+review+history+ui` | `src/prices.ts:39` | `PER_MILLION` | `1000000` | `price unit` | `nobody` | `low` | `keep` | `-` | `invariant` |
| `ts:src/guard+request+review+history+ui` | `src/stats-defaults.ts:22` | `default sort columns per table` | `in turns, run time, p95, wall, run, took` | `default sort` | `user` | `low` | `configurable` | `ui.stats.default-sort (map table to column)` | `map keyed by table` |
| `ts:src/guard+request+review+history+ui` | `src/perf-views.ts:403` | `*_PRESETS and *_DEFAULT in perf-*.ts` | `sort presets and defaults per perf view` |  | `user` | `low` | `configurable` | `ui.perf.views[{name,default-sort,presets}]` | `list keyed by view` |
| `ts:src/guard+request+review+history+ui` | `src/review-record.ts:9` | `SUMMARY_MAX_CHARS` | `160` | `review summary cap` | `user` | `low` | `configurable` | `review.summary-chars` |  |
| `ts:src/guard+request+review+history+ui` | `src/review-aggregate.ts:22` | `LINE_WINDOW` | `3` | `lines apart findings merge` | `operator` | `med` | `configurable` | `review.dedupe.line-window` |  |
| `ts:src/guard+request+review+history+ui` | `src/review-aggregate.ts:25` | `STYLE_PERSONAS` | `readability,structure,tests` | `personas treated as style` | `operator` | `med` | `configurable` | `review.personas[{name,class}]` | `list of objects with class style or behaviour` |
| `ts:src/guard+request+review+history+ui` | `src/review-aggregate.ts:261` | `BEHAVIOUR_PERSONAS` | `failure-paths,ui-input` | `personas treated as behaviour` | `operator` | `med` | `configurable` | `review.personas[{name,class}]` | `same list` |
| `ts:src/guard+request+review+history+ui` | `src/review-aggregate.ts:109` | `DEFAULT_PREFIX` | `persona-` | `skill name prefix of personas` | `nobody` | `med` | `keep` | `-` | `protocol: skill naming` |
| `ts:src/guard+request+review+history+ui` | `src/review-aggregate.ts:208` | `SIMILAR_LINE_WINDOW 8, SIMILAR_SHARE 0.6, SIMILAR_MIN_SHARED 3` | `similarity threshold for duplicate findings` |  | `operator` | `med` | `configurable` | `review.dedupe.{similar-line-window,share,min-shared}` |  |
| `ts:src/guard+request+review+history+ui` | `src/review-aggregate.ts:214` | `STOP_WORDS` | `the,and,for,...` | `stop words for similarity` | `nobody` | `low` | `keep` | `-` | `format (same list in findings.ts:262)` |
| `ts:src/guard+request+review+history+ui` | `src/findings.ts:282` | `SPOT_LINES 3, REGION_LINES 10, SPOT_MIN .1, REGION_MIN .25, FILE_MIN .4, NO_FILE_MIN .5` | `finding-to-fix matching thresholds` |  | `operator` | `med` | `configurable` | `findings.match.{spot-lines,region-lines,spot-min,region-min,file-min,no-file-min}` |  |
| `ts:src/guard+request+review+history+ui` | `src/review-metrics.ts:11` | `REVIEW_CACHE_PANELS` | `300` | `panels cached` | `operator` | `low` | `configurable` | `review.metrics.cache-panels` |  |
| `ts:src/guard+request+review+history+ui` | `src/review-metrics.ts:77` | `NEVER_MIN_RUNS` | `5` | `runs before 'never finds' verdict` | `user` | `low` | `configurable` | `review.metrics.never-min-runs` |  |
| `ts:src/guard+request+review+history+ui` | `src/review-metrics.ts:79` | `DROPPED` | `duplicate,copilot-duplicate,style-dropped` | `dispositions counted dropped` | `nobody` | `low` | `keep` | `-` | `format` |
| `ts:src/guard+request+review+history+ui` | `src/review-enrich.ts:13` | `MATCH_WINDOW 20s, PANEL_LOOKBACK 45m, TRIGGER_LOOKBACK 3h` | `history join windows` |  | `operator` | `low` | `configurable` | `review.enrich.{match-window,panel-lookback,trigger-lookback}` |  |
| `ts:src/guard+request+review+history+ui` | `src/review-enrich.ts:21` | `TRIGGER_SKILLS` | `ship-pr,review-pr,mob-review` | `skills that trigger a panel` | `operator` | `low` | `configurable` | `review.triggers[{skill,kind}]` | `list of objects` |
| `ts:src/guard+request+review+history+ui` | `src/review-infer.ts:6` | `INFER_MAX_AGE_MS` | `259200000` | `inferred disposition window` | `operator` | `low` | `configurable` | `review.infer-max-age` | `3d` |
| `ts:src/guard+request+review+history+ui` | `src/review-plan.ts:233` | `SPLIT_LINES 400, CLEARLY_SMALLER 0.8` | `chunking of diff for personas` |  | `operator` | `med` | `configurable` | `review.plan.{split-lines,smaller-ratio}` |  |
| `ts:src/guard+request+review+history+ui` | `src/review-batch.ts:35` | `REVIEW_PAGE_SIZE` | `50` | `review rows page` | `nobody` | `low` | `keep` | `-` | `internal` |
| `ts:src/guard+request+review+history+ui` | `src/review-post.ts:164` | `GH_TIMEOUT_MS` | `30000` | `gh timeout for posting review` | `operator` | `low` | `configurable` | `-` | `use timeouts.gh` |
| `ts:src/guard+request+review+history+ui` | `src/review-env.ts:24` | `REVIEW_ROWS_MAX_AGE_MS` | `900000` | `review rows cache` | `operator` | `low` | `configurable` | `review.rows-max-age` | `15m` |
| `ts:src/guard+request+review+history+ui` | `src/review-cmd.ts:24` | `DEFAULT_STATS_DAYS` | `30` | `stats window` | `user` | `low` | `configurable` | `review.stats-days` | `also findings-cmd.ts:11` |
| `ts:src/guard+request+review+history+ui` | `src/review-run.ts:99` | `OUT_MARKER` | `.overbridge-review` | `output dir marker` | `nobody` | `med` | `keep` | `-` | `protocol` |
| `ts:src/guard+request+review+history+ui` | `src/coderabbit.ts:13` | `CODERABBIT coderabbit-cli, CODERABBIT_BIN coderabbit` | `reviewer id and binary` |  | `operator` | `low` | `configurable` | `review.external[{name,command,args}]` | `list of objects so other review CLIs plug in` |
| `ts:src/guard+request+review+history+ui` | `src/coderabbit.ts:32` | `DEFAULT_CODERABBIT_TIMEOUT_SECONDS 1200, MAX 7200` | `CodeRabbit CLI timeout` |  | `operator` | `low` | `configurable` | `-` | `already configurable (review.coderabbit.timeout-seconds); max is a ceiling` |
| `ts:src/guard+request+review+history+ui` | `src/coderabbit.ts:39` | `OWNED_FLAGS` | `--agent,--api-key,--remote,...` | `flags user may not pass` | `nobody` | `med` | `keep` | `-` | `security-boundary` |
| `ts:src/guard+request+review+history+ui` | `src/coderabbit.ts:110` | `SEVERITY` | `critical,major -> change-requested ...` | `severity map` | `operator` | `low` | `configurable` | `review.external[].severity-map` | `map` |
| `ts:src/guard+request+review+history+ui` | `src/coderabbit-run.ts:44` | `AUTH_TIMEOUT_MS` | `30000` | `auth probe timeout` | `operator` | `low` | `configurable` | `-` | `use timeouts.query` |
| `ts:src/guard+request+review+history+ui` | `src/comment-detect.ts:116` | `HEADER_LINES` | `10` | `diff header lines skipped` | `nobody` | `low` | `keep` | `-` | `format` |
| `ts:src/guard+request+review+history+ui` | `src/comment-recommend.ts:8` | `MAX_PER_FILE` | `3` | `recommended comments cap per file` | `user` | `low` | `configurable` | `comments.max-per-file` |  |
| `ts:src/guard+request+review+history+ui` | `src/persona-guard.ts:26` | `GUARD_KEYS` | `guard-paths,guard-files,guard-lines,...` | `persona frontmatter keys` | `nobody` | `low` | `keep` | `-` | `format` |
| `ts:src/guard+request+review+history+ui` | `src/focused-rules.ts:99` | `DOCS_EXT, INSTRUCTION_FILES, INSTRUCTION_DIRS (99-103)` | `md,mdx,...; claude.md,agents.md,skill.md,...` | `files treated as docs or instructions in focused diff` | `user` | `low` | `configurable` | `diff.kinds[{kind,extensions,files,dirs}]` | `list of objects` |
| `ts:src/guard+request+review+history+ui` | `src/focused-diff.ts:306` | `language tables` | `per-language comment and import regexes` | `syntax rules for focused diff` | `dev` | `med` | `configurable` | `diff.languages[{lang,line-comment,block-comment,import}]` | `list keyed by lang` |
| `ts:src/guard+request+review+history+ui` | `src/focused-diff.ts:509` | `MOVED_MIN_KEY 16, MOVED_MIN_LINES 3` | `moved-block detection` |  | `user` | `low` | `configurable` | `diff.focused.{moved-min-key,moved-min-lines}` |  |
| `ts:src/guard+request+review+history+ui` | `src/focused-diff.ts:750` | `RENAME_MIN_USES 3, THREADED_MIN 3, MIN_REPEATS 3 (750-838)` | `focused-diff collapsing thresholds` |  | `user` | `low` | `configurable` | `diff.focused.{rename-min-uses,threaded-min,min-repeats}` |  |
| `ts:src/guard+request+review+history+ui` | `src/focused-diff.ts:949` | `CONTEXT_LINES 2, MAX_TARGETS 4, MAX_WHOLE_FILE_LINES 20` | `focused-diff output` |  | `user` | `low` | `configurable` | `diff.focused.{context,max-targets,max-whole-file-lines}` |  |
| `ts:src/guard+request+review+history+ui` | `src/diff-view.ts:24` | `DEFAULT_VIEW` | `branch, focused, relaxed false` | `default diff view` | `user` | `low` | `configurable` | `diff.default-view{scope,mode,relaxed}` |  |
| `ts:src/guard+request+review+history+ui` | `src/diff-panel-data.ts:25` | `EDIT_CONTEXT` | `99` | `context lines for edit patches` | `user` | `low` | `configurable` | `diff.edit-context` |  |
| `ts:src/guard+request+review+history+ui` | `src/diff-panel.ts:31` | `PANEL_IDLE_MS` | `30000` | `panel closes after idle` | `user` | `low` | `configurable` | `diff.panel-idle` | `30s; footer text diff-viewer-run.ts:24 hardcodes "30 s"` |
| `ts:src/guard+request+review+history+ui` | `src/diff-viewer.ts:369` | `WHEEL_LINES` | `3` | `lines per wheel tick` | `user` | `low` | `configurable` | `ui.wheel-lines` |  |
| `ts:src/guard+request+review+history+ui` | `src/panes.ts:166` | `SIDE_BY_SIDE_MIN_COLUMNS 140, DIFFT_SIDE_BY_SIDE_MIN_COLUMNS 100` | `width to switch side-by-side` |  | `user` | `low` | `configurable` | `diff.side-by-side-min-columns` |  |
| `ts:src/guard+request+review+history+ui` | `src/diff-focus.ts:17` | `RECENT_MAX` | `30` | `recent focused diffs` | `user` | `low` | `configurable` | `diff.recent-max` |  |
| `ts:src/guard+request+review+history+ui` | `src/diff-focus.ts:49` | `LOCK_WAIT 2000, LOCK_STALE 5000` | `lock` |  | `nobody` | `low` | `keep` | `-` | `internal (same pattern in progress-facts.ts:18, orchestration-keep.ts:10)` |
| `ts:src/guard+request+review+history+ui` | `src/difft-facts.ts:18` | `TIMEOUT_MS` | `30000` | `difft run timeout` | `operator` | `low` | `configurable` | `-` | `use timeouts.git` |
| `ts:src/guard+request+review+history+ui` | `src/difft-options.ts:1` | `difft CLI options` | `difftastic flags` |  | `user` | `low` | `configurable` | `diff.difft-args (list)` |  |
| `ts:src/guard+request+review+history+ui` | `src/edit-patches.ts:12` | `EDIT_TOOLS` | `Edit,Write,MultiEdit` | `tools that produce patches` | `nobody` | `med` | `keep` | `-` | `protocol: Claude tool names (also agent-state.ts:316, turn-category.ts:45, context-track.ts:60)` |
| `ts:src/guard+request+review+history+ui` | `src/edit-patches.ts:15` | `EDITS_MAX_BYTES` | `1000000` | `edit patch cap` | `operator` | `low` | `configurable` | `history.edits-max` | `1MB` |
| `ts:src/guard+request+review+history+ui` | `src/turn-category.ts:46` | `READ_TOOLS, WAIT_TOOLS, PLAN_TOOLS (46-48)` | `Read,Grep,Glob,LSP,...; Poll,Monitor,...; EnterPlanMode,...` | `tool to category map` | `user` | `med` | `configurable` | `history.tool-categories[{category,tools}]` | `list of objects; new tools need no code` |
| `ts:src/guard+request+review+history+ui` | `src/turn-snapshot.ts:16` | `GIT_TIMEOUT 10000, SNAPSHOT_BUDGET 15000` | `snapshot time budget` |  | `operator` | `low` | `configurable` | `turn.snapshot.{git-timeout,budget}` |  |
| `ts:src/guard+request+review+history+ui` | `src/turn-snapshot.ts:116` | `PROMPT_TITLE_CHARS 200, MAX_TURN_FILES 100, TURN_RING_MAX 20` | `turn history size` |  | `user` | `low` | `configurable` | `turn.{title-chars,max-files,ring}` |  |
| `ts:src/guard+request+review+history+ui` | `src/turn-snapshot.ts:244` | `TURN_CLOCK_SKEW_MS` | `2000` | `clock skew` | `nobody` | `low` | `keep` | `-` | `internal` |
| `ts:src/guard+request+review+history+ui` | `src/turn-diff-cache.ts:62` | `CACHE_MAX_AGE_MS` | `259200000` | `turn diff cache age` | `operator` | `low` | `configurable` | `turn.cache-max-age` | `3d` |
| `ts:src/guard+request+review+history+ui` | `src/context-track.ts:55` | `MAX_CALLS 400, MAX_LOADS 100, MAX_SRC 160` | `context tracker caps` |  | `operator` | `low` | `configurable` | `history.context.{calls,loads,src}` |  |
| `ts:src/guard+request+review+history+ui` | `src/human-input.ts:21` | `MAX_TEXT_CHARS 8000, MAX_BYTES 1000000, KEEP_BYTES 500000` | `human input log` |  | `operator` | `low` | `configurable` | `history.human.{text-chars,max,keep}` |  |
| `ts:src/guard+request+review+history+ui` | `src/human-stats.ts:8` | `HUMAN_BUCKET_LIMITS` | `20,100,500,2000` | `char buckets` | `user` | `low` | `configurable` | `ui.perf.human-buckets (list)` |  |
| `ts:src/guard+request+review+history+ui` | `src/recent-calls.ts:41` | `CALLS_WINDOW 1h, CALLS_LIMIT 500, CALL_OPEN_MAX 10m` | `recent calls view` |  | `user` | `low` | `configurable` | `ui.perf.calls.{window,limit,open-max}` |  |
| `ts:src/guard+request+review+history+ui` | `src/call-filter.ts:22` | `SLOW_STEPS, LARGE_STEPS, DEFAULT_SLOW_MS 60000, DEFAULT_LARGE_CHARS 50000` | `call table thresholds` |  | `user` | `low` | `configurable` | `ui.perf.calls.{slow,large}` |  |
| `ts:src/guard+request+review+history+ui` | `src/checks.ts:193` | `RECENT_WINDOW 24h, RECENT_LIMIT 500` | `recent checks window` |  | `user` | `low` | `configurable` | `ui.checks.{window,limit}` |  |
| `ts:src/guard+request+review+history+ui` | `src/checks-run.ts:15` | `POLL 1000, RECENT_POLL 5000, SEED_WINDOW 7d` | `checks pane poll` |  | `user` | `low` | `configurable` | `ui.checks.{poll,recent-poll,seed-window}` |  |
| `ts:src/guard+request+review+history+ui` | `src/perf-run.ts:47` | `HOOKS_MAX_AGE 10000, HUMAN_MAX_AGE 10000, PERF_REFRESH 5000, PROCS_REFRESH 2000` | `perf pane refresh` |  | `user` | `low` | `configurable` | `ui.perf.{hooks-age,human-age,refresh,procs-refresh}` |  |
| `ts:src/guard+request+review+history+ui` | `src/perf-cache.ts:27` | `PERF_CACHE_MAX_AGE_MS` | `30000` | `perf cache` | `operator` | `low` | `configurable` | `ui.perf.cache-age` | `30s` |
| `ts:src/guard+request+review+history+ui` | `src/perf-hooks.ts:49` | `OFFENDERS` | `5` | `top offenders shown` | `user` | `low` | `configurable` | `ui.perf.offenders` |  |
| `ts:src/guard+request+review+history+ui` | `src/review-summary.ts:10` | `SUMMARY_TOP` | `12` | `summary rows` | `user` | `low` | `configurable` | `ui.perf.summary-top` |  |
| `ts:src/guard+request+review+history+ui` | `src/context-stats.ts:126` | `LIMIT` | `15` | `context table rows` | `user` | `low` | `configurable` | `ui.perf.context-rows` |  |
| `ts:src/guard+request+review+history+ui` | `src/sidebar.ts:87` | `POLL_MS` | `1000` | `sidebar poll` | `user` | `low` | `configurable` | `ui.sidebar.poll` | `1s` |
| `ts:src/guard+request+review+history+ui` | `src/sidebar.ts:220` | `STALE_CACHE_MS` | `900000` | `sidebar cache stale` | `user` | `low` | `configurable` | `ui.sidebar.stale-cache` | `15m` |
| `ts:src/guard+request+review+history+ui` | `src/sidebar.ts:251` | `GROUP_GLYPH` | `stage glyphs (quarter circles)` | `stage glyphs` | `user` | `low` | `configurable` | `ui.glyphs (map name to glyph)` | `map keyed by name` |
| `ts:src/guard+request+review+history+ui` | `src/sidebar.ts:95` | `Lane` | `waiting,checking,watching,working,needs you,...` | `lane labels` | `user` | `low` | `configurable` | `ui.sidebar.lanes[{name,label}]` |  |
| `ts:src/guard+request+review+history+ui` | `src/sidebar.ts:716` | `status texts and colours` | `no session, ended - unsaved work, asleep - machine busy` | `status strings` | `user` | `low` | `configurable` | `ui.text (map name to text)` | `map` |
| `ts:src/guard+request+review+history+ui` | `src/sidebar-card.ts:11` | `COMPACT_BELOW` | `36` | `columns below which card compacts` | `user` | `low` | `configurable` | `ui.sidebar.compact-below` |  |
| `ts:src/guard+request+review+history+ui` | `src/sidebar-history.ts:19` | `HISTORY_LIMIT` | `50` | `history rows` | `user` | `low` | `configurable` | `ui.sidebar.history-limit` |  |
| `ts:src/guard+request+review+history+ui` | `src/sidebar-keys.ts:48` | `DIGIT_MS` | `600` | `digit chord timeout` | `user` | `low` | `configurable` | `ui.keys.digit-timeout` |  |
| `ts:src/guard+request+review+history+ui` | `src/sidebar-keys.ts:7` | `PERF_TAB` | `@perf` | `special tab names` | `nobody` | `med` | `keep` | `-` | `invariant (also orchestration.ts:19-24 @explore,@local-review,@root)` |
| `ts:src/guard+request+review+history+ui` | `src/keys.ts:232` | `PRESS_KEYS` | `1-9, ipuwcetDCbymro` | `keys top press accepts` | `nobody` | `low` | `keep` | `-` | `invariant: keymap in code` |
| `ts:src/guard+request+review+history+ui` | `src/progress.ts:60` | `STAGE_LABEL` | `stage to label map` | `stage names in UI` | `nobody` | `low` | `keep` | `-` | `format` |
| `ts:src/guard+request+review+history+ui` | `src/progress.ts:468` | `CELL_LOOK` | `cell glyph and colour` | `progress bar glyphs` | `user` | `low` | `configurable` | `ui.glyphs.cells (map state to glyph and color)` | `map keyed by state` |
| `ts:src/guard+request+review+history+ui` | `src/checks.ts:298` | `CHECK_RUNNING_ICON, CHECK_WAITING_ICON` | `icon, colour` | `status icons` | `user` | `low` | `configurable` | `ui.icons (map name to icon and color)` | `see icons.ts` |
| `ts:src/guard+request+review+history+ui` | `src/anim.ts:3` | `SPINNER_FRAMES` | `braille 10 frames` | `spinner` | `user` | `low` | `configurable` | `ui.spinner.frames` |  |
| `ts:src/guard+request+review+history+ui` | `src/anim.ts:6` | `spinner stepMs 100, pulse periodMs 1000` | `animation speed` |  | `user` | `low` | `configurable` | `ui.spinner.step` |  |
| `ts:src/guard+request+review+history+ui` | `src/frame-budget.ts:38` | `MAX_FPS 10, RESIZE_QUIET_MS 40` | `render rate` |  | `user` | `low` | `configurable` | `ui.max-fps` |  |
| `ts:src/guard+request+review+history+ui` | `src/painter.ts:19` | `HEAL_MS` | `30000` | `full repaint heal interval` | `user` | `low` | `configurable` | `ui.heal-interval` |  |
| `ts:src/guard+request+review+history+ui` | `src/gauge.ts:11` | `CONTEXT_STALE 10m, COMPACT_SHOWN 30m, GAUGE_CELLS 5` | `context gauge` |  | `user` | `low` | `configurable` | `ui.gauge.{stale,compact-shown,cells}` |  |
| `ts:src/guard+request+review+history+ui` | `src/agent-state.ts:79` | `ACTION_MAX 30m, TOOLING_MAX 30m, SUBAGENT_MAX 6h (79-113)` | `how long a state may last before considered stuck` |  | `operator` | `med` | `configurable` | `agent.state.{action-max,tooling-max,subagent-max}` |  |
| `ts:src/guard+request+review+history+ui` | `src/agent-state.ts:50` | `ATTENTION` | `waiting,done,bg` | `states needing attention` | `nobody` | `low` | `keep` | `-` | `invariant` |
| `ts:src/guard+request+review+history+ui` | `src/agent-keep.ts:7` | `REOPEN_COOLDOWN_MS` | `10000` | `cooldown reopening agent tab` | `operator` | `low` | `configurable` | `agent.reopen-cooldown` | `10s` |
| `ts:src/guard+request+review+history+ui` | `src/agent-supervisor.ts:32` | `REQUEST_MAX_AGE_MS` | `60000` | `relaunch request freshness` | `nobody` | `low` | `keep` | `-` | `internal` |
| `ts:src/guard+request+review+history+ui` | `src/agent-supervisor.ts:35` | `RELAUNCH_SIGNAL` | `SIGUSR2` | `signal` | `nobody` | `med` | `keep` | `-` | `protocol` |
| `ts:src/guard+request+review+history+ui` | `src/agent-verify.ts:8` | `AGENT_UP_MS 60000, AGENT_STABLE_MS 2000, POLL_MS 500` | `agent start verification` |  | `operator` | `low` | `configurable` | `agent.verify.{up,stable,poll}` |  |
| `ts:src/guard+request+review+history+ui` | `src/orchestration-keep.ts:10` | `REOPEN_LOCK_STALE 30000, QUICK_EXIT 5000, QUICK_EXITS_BEFORE_BACKOFF 3, MAX_BACKOFF 30000, APPEAR_WAIT 2000` | `tab keeper backoff` |  | `operator` | `low` | `configurable` | `agent.keeper.{quick-exit,quick-exits,max-backoff,appear-wait}` |  |
| `ts:src/guard+request+review+history+ui` | `src/commands.ts:657` | `SPAWN_RETRY_MS 2000, RELAUNCH_KILL_MS 10000` | `relaunch timing` |  | `operator` | `low` | `configurable` | `agent.{spawn-retry,relaunch-kill}` |  |
| `ts:src/guard+request+review+history+ui` | `src/start-many.ts:92` | `DEFAULT_MAX_QUEUE_WAITING` | `6` | `start --many backs off when queue has this many waiting` | `user` | `low` | `configurable` | `start.max-queue-waiting` |  |
| `ts:src/guard+request+review+history+ui` | `src/start-many.ts:291` | `DEFAULT_STAGGER_SECONDS` | `10` | `start --many stagger` | `user` | `low` | `configurable` | `start.stagger` | `10s` |
| `ts:src/guard+request+review+history+ui` | `src/start-many.ts:288` | `START_TIMEOUT_MS` | `600000` | `start timeout` | `operator` | `low` | `configurable` | `start.timeout` | `10m` |
| `ts:src/guard+request+review+history+ui` | `src/app-command.ts:8` | `READY_TIMEOUT_MS` | `60000` | `app ready wait` | `user` | `low` | `configurable` | `apps.ready-timeout` | `per-app ready already in apps[]` |
| `ts:src/guard+request+review+history+ui` | `src/apps.ts:38` | `STOP_GRACE_MS` | `5000` | `app stop grace` | `user` | `low` | `configurable` | `apps.stop-grace` | `5s` |
| `ts:src/guard+request+review+history+ui` | `src/top-run.ts:23` | `POLL_MS 2000, REFRESH_MS 60000, READY_TIMEOUT_MS 60000` | `top pane timing` |  | `user` | `low` | `configurable` | `ui.top.{poll,refresh,ready-timeout}` |  |
| `ts:src/guard+request+review+history+ui` | `src/top.ts:210` | `BUTTON_MAX_AGE_MS` | `300000` | `button result age` | `user` | `low` | `configurable` | `ui.top.button-max-age` | `5m` |
| `ts:src/guard+request+review+history+ui` | `src/top.ts:577` | `REST_MERGE_CHECK_MS` | `300000` | `merge check cadence` | `operator` | `low` | `configurable` | `obd.passes.merge-sweep.rest-check` | `5m` |
| `ts:src/guard+request+review+history+ui` | `src/top.ts:1122` | `CLEANUP_ARM_MS` | `5000` | `double press window` | `user` | `low` | `configurable` | `ui.top.confirm-window` | `5s` |
| `ts:src/guard+request+review+history+ui` | `src/top.ts:128` | `FAILED, PENDING` | `CI state sets` | `state classes` | `nobody` | `low` | `keep` | `-` | `protocol` |
| `ts:src/guard+request+review+history+ui` | `src/bindings.ts:161` | `BINDING_TIMEOUT_MS` | `30000` | `binding command timeout` | `user` | `low` | `configurable` | `keys.binding-timeout` | `30s` |
| `ts:src/guard+request+review+history+ui` | `src/bindings-run.ts:28` | `STDERR_DRAIN_MS 200, STDERR_MAX_BYTES 65536` | `binding stderr` |  | `nobody` | `low` | `keep` | `-` | `internal` |
| `ts:src/guard+request+review+history+ui` | `src/decorators.ts:81` | `MAX_BADGES 4, MAX_BADGE_COLS 32, MAX_GROUP_COLS 24, MAX_FIELDS 3, MAX_FIELD_COLS 16, MAX_ERROR_COLS 200, MIN_RUN_GAP_MS 5000, NO_GROUP other` | `decorator display caps` |  | `user` | `low` | `configurable` | `decorators.limits.*` |  |
| `ts:src/guard+request+review+history+ui` | `src/decorators-run.ts:39` | `STALE_LOCK_MARGIN 30000, RUN_MARGIN 15000` | `decorator lock margins` |  | `nobody` | `low` | `keep` | `-` | `internal` |
| `ts:src/guard+request+review+history+ui` | `src/pr-context-store.ts:12` | `MAX_LOGS 6, LOG_LINES 120` | `CI log context for PR` |  | `user` | `low` | `configurable` | `watch.context.{logs,log-lines}` |  |
| `ts:src/guard+request+review+history+ui` | `src/pr-context.ts:17` | `MAX_THREADS 100, MAX_COMMENTS 50` | `PR context caps` |  | `user` | `low` | `configurable` | `watch.context.{threads,comments}` |  |
| `ts:src/guard+request+review+history+ui` | `src/pr-context.ts:14` | `CONTEXT_VERSION` | `2` | `cache format version` | `nobody` | `med` | `keep` | `-` | `format-version` |
| `ts:src/guard+request+review+history+ui` | `src/pr-context.ts:366` | `UNPROBED_TTL_MS` | `120000` | `unprobed ttl` | `operator` | `low` | `configurable` | `watch.context.unprobed-ttl` | `2m` |
| `ts:src/guard+request+review+history+ui` | `src/progress-facts.ts:13` | `FACTS_VERSION` | `2` | `facts file format version` | `nobody` | `high` | `keep` | `-` | `format-version` |
| `ts:src/guard+request+review+history+ui` | `src/gui-model.ts:18` | `GUI_SCHEMA_VERSION` | `1` | `gui model version` | `nobody` | `high` | `keep` | `-` | `format-version` |
| `ts:src/guard+request+review+history+ui` | `src/ci-logs.ts:16` | `KEPT_LINES 400, MAX_SECTIONS 6, KEPT_FILES 300` | `CI log trimming` |  | `user` | `low` | `configurable` | `watch.ci-logs.{lines,sections,files}` |  |
| `ts:src/guard+request+review+history+ui` | `src/ci-checks.ts:8` | `LOG_TAIL_LINES` | `40` | `CI log tail` | `user` | `low` | `configurable` | `watch.ci-logs.tail` |  |
| `ts:src/guard+request+review+history+ui` | `src/check-wake.ts:46` | `LOST_AFTER_MS 120000, WAKE_TAIL_LINES 40` | `check wake detection` |  | `operator` | `low` | `configurable` | `checkq.wake.{lost-after,tail-lines}` |  |
| `ts:src/guard+request+review+history+ui` | `src/check-wake-run.ts:51` | `REFUSED_RETRY 30000, REFUSED_RETRY_MAX 900000` | `wake retry` |  | `operator` | `low` | `configurable` | `checkq.wake.{retry,retry-max}` |  |
| `ts:src/guard+request+review+history+ui` | `src/check-wake-store.ts:84` | `SETTLE_ATTEMPTS` | `8` | `retries` | `nobody` | `low` | `keep` | `-` | `internal` |
| `ts:src/guard+request+review+history+ui` | `src/finish.ts:32` | `FINISH_RECHECK_MS` | `30000` | `finish recheck` | `operator` | `low` | `configurable` | `agent.finish-recheck` | `30s` |
| `ts:src/guard+request+review+history+ui` | `src/idle-workspaces.ts:37` | `DAY_MS` | `86400000` | `unit` | `nobody` | `low` | `keep` | `-` | `replace with ob-units` |
| `ts:src/guard+request+review+history+ui` | `src/mux-view.ts:13` | `VIEW_MAX_AGE_MS 1000, HIDDEN_POLL_MS 30000` | `mux view cache` |  | `user` | `low` | `configurable` | `ui.mux.{max-age,hidden-poll}` |  |
| `ts:src/guard+request+review+history+ui` | `src/session-host.ts:7` | `SESSION_HOST_ENV, TAG_OUTPUT 0, TAG_EXIT 1, MARKER, POLL_MS 250, CALL_TIMEOUT_MS 5000` | `session host protocol` |  | `nobody` | `med` | `keep` | `-` | `protocol (timings internal)` |
| `ts:src/guard+request+review+history+ui` | `src/tmux-layout.ts:11` | `FIT_HOOKS, BORDER_FORMAT` | `tmux hooks and pane border` |  | `user` | `low` | `configurable` | `ui.pane-border-format` |  |
| `ts:src/guard+request+review+history+ui` | `src/pane-paint.ts:25` | `FAULT_CAP 20, FAULT_WINDOW_MS 10000` | `paint fault circuit breaker` |  | `nobody` | `low` | `keep` | `-` | `invariant` |
| `ts:src/guard+request+review+history+ui` | `src/explore.ts:21` | `LIST_POLL_MS 2000, SYNC_MS 300000` | `explore polling` |  | `user` | `low` | `configurable` | `ui.explore.{poll,sync}` |  |
| `ts:src/guard+request+review+history+ui` | `src/explore.ts:141` | `PANEL_SIZE` | `75%` | `panel size` | `user` | `low` | `configurable` | `ui.explore.panel-size` |  |
| `ts:src/guard+request+review+history+ui` | `src/local-review-pane.ts:19` | `LOCAL_REVIEW_REFRESH_MS` | `2000` | `local review refresh` | `user` | `low` | `configurable` | `ui.local-review.refresh` | `2s` |
| `ts:src/guard+request+review+history+ui` | `src/local-review-diff.ts:7` | `DIFF_TIMEOUT_MS` | `20000` | `diff timeout` | `operator` | `low` | `configurable` | `-` | `use timeouts.git` |
| `ts:src/guard+request+review+history+ui` | `src/local-review.ts:9` | `LOCAL_REVIEW_NEXT` | `text` | `agent instruction text` | `user` | `low` | `keep` | `-` | `prompt template; revisit with messages map` |
| `ts:src/guard+request+review+history+ui` | `src/local-review-chunks.ts:19` | `SHIP_PROMPT` | `/ship-pr` | `prompt sent on approve` | `user` | `low` | `configurable` | `local-review.ship-prompt` |  |
| `ts:src/guard+request+review+history+ui` | `src/local-review-chunks.ts:56` | `QUOTED_LINES 3, QUOTED_CHARS 80` | `note quoting` |  | `user` | `low` | `configurable` | `ui.local-review.{quoted-lines,quoted-chars}` |  |
| `ts:src/guard+request+review+history+ui` | `src/handoff.ts:8` | `THAW_PROMPT` | `/read-handoff` | `prompt sent on thaw` | `user` | `low` | `configurable` | `agent.thaw-prompt` |  |
| `ts:src/guard+request+review+history+ui` | `src/missing-path.ts:59` | `MAX_LISTED_NAMES 8, MAX_SCANNED 500, MAX_TAIL_SEGMENTS 6` | `missing-path hint` |  | `nobody` | `low` | `keep` | `-` | `internal` |
| `ts:src/guard+request+review+history+ui` | `src/error-hint.ts:13` | `HINT_MAX_AGE_MS` | `86400000` | `hint age` | `operator` | `low` | `configurable` | `guard.hint-max-age` | `24h` |
| `ts:src/guard+request+review+history+ui` | `src/pass-owner.ts:15` | `MARKER_MAX_AGE_MS` | `60000` | `pass owner marker` | `nobody` | `low` | `keep` | `-` | `internal` |
| `ts:src/guard+request+review+history+ui` | `src/silence-refresh.ts:13` | `MENTION_REFRESH_MS` | `30000` | `mention refresh` | `user` | `low` | `configurable` | `ui.mentions.refresh` | `30s` |
| `ts:src/guard+request+review+history+ui` | `src/icebox-suggest.ts:8` | `DAY_MS` | `86400000` | `unit` | `nobody` | `low` | `keep` | `-` | `replace with ob-units` |
| `ts:src/guard+request+review+history+ui` | `src/ahead.ts:29` | `MAX_SUBJECTS` | `10` | `commit subjects shown` | `user` | `low` | `configurable` | `ui.ahead-subjects` |  |
| `ts:src/guard+request+review+history+ui` | `src/git.ts:40` | `FETCH_REUSE_MS` | `10000` | `reuse recent fetch` | `operator` | `low` | `configurable` | `git.fetch-reuse` | `10s` |
| `ts:src/guard+request+review+history+ui` | `src/git.ts:145` | `CHANGED_MAX` | `50` | `changed files listed` | `user` | `low` | `configurable` | `git.changed-max` |  |
| `ts:src/guard+request+review+history+ui` | `src/log.ts:12` | `RANK` | `error 0 ... debug 3` | `log level order` | `nobody` | `low` | `keep` | `-` | `invariant` |
| `ts:src/guard+request+review+history+ui` | `src/log.ts:97` | `MAX_MSG 2000, MAX_STACK 4000` | `log field caps` |  | `operator` | `low` | `configurable` | `logs.max-message` |  |
| `ts:src/guard+request+review+history+ui` | `src/log.ts:195` | `LIVE_MS` | `600000` | `log live window` | `operator` | `low` | `configurable` | `logs.live-window` | `10m` |
| `ts:src/guard+request+review+history+ui` | `src/log.ts:247` | `FLUSH_MS 200, FLUSH_BYTES 65536, MAX_PENDING_BYTES 1048576` | `log buffering` |  | `operator` | `low` | `configurable` | `logs.{flush,flush-bytes,max-pending}` |  |
| `ts:src/guard+request+review+history+ui` | `src/log-run.ts:73` | `PRUNE_EVERY_MS` | `600000` | `log prune cadence` | `operator` | `low` | `configurable` | `logs.prune-every` | `10m` |
| `ts:src/guard+request+review+history+ui` | `src/logs-cmd.ts:10` | `DEFAULT_TAIL_LINES` | `50` | `logs tail` | `user` | `low` | `configurable` | `logs.tail-lines` |  |
| `ts:src/guard+request+review+history+ui` | `src/working-hours.ts:19` | `DAY_MS, MINUTES_PER_DAY, CLOCK_RE` | `time units` |  | `nobody` | `low` | `keep` | `-` | `format` |
| `ts:src/guard+request+review+history+ui` | `src/proc.ts:322` | `PROC_ENV_NAMES` | `OVERBRIDGE_ROOT,OVERBRIDGE_NAME,OVERBRIDGE_TAB` | `env names read from procs` | `nobody` | `high` | `keep` | `-` | `protocol` |
| `ts:src/guard+request+review+history+ui` | `src/proc.ts:367` | `CLOCK_TICKS 100, PAGE_KB 4` | `Linux constants` |  | `nobody` | `med` | `keep` | `-` | `protocol: hardcoded; should read sysconf (bug risk)` |
| `ts:src/guard+request+review+history+ui` | `src/proc-usage.ts:76` | `LABEL_MAX` | `160` | `label cap` | `nobody` | `low` | `keep` | `-` | `internal` |
| `ts:src/guard+request+review+history+ui` | `src/job-meter.ts:54` | `REFRESH_JOBS` | `top, prs, reviews, worklist, ... to job names` | `job names` | `nobody` | `low` | `keep` | `-` | `internal` |
| `ts:src/guard+request+review+history+ui` | `src/agent-rules.ts:16` | `RULE_CRITERIA` | `priority,labels,parent` | `criteria for agent-rules` | `nobody` | `low` | `keep` | `-` | `invariant` |
| `ts:src/guard+request+review+history+ui` | `src/branch-unique.ts:4` | `UNIQUE_MODES, STAMP_WIDTH 6` | `branch uniqueness modes` |  | `user` | `low` | `configurable` | `-` | `already configurable (branch unique mode); width keep` |
| `ts:src/guard+request+review+history+ui` | `src/external.ts:9` | `EXTERNAL_PREFIX` | `overbridge-` | `external subcommand prefix` | `nobody` | `med` | `keep` | `-` | `protocol` |
| `ts:src/guard+request+review+history+ui` | `src/claude-trust.ts:13` | `TRUST_KEY` | `hasTrustDialogAccepted` | `claude config key` | `nobody` | `med` | `keep` | `-` | `protocol` |
| `ts:src/guard+request+review+history+ui` | `src/pre-commit.ts:21` | `MIN_LINT_STAGED` | `12,5,0` | `minimum lint-staged version` | `nobody` | `low` | `keep` | `-` | `protocol` |
| `ts:src/guard+request+review+history+ui` | `src/stack.ts:168` | `STACK_QUERY` | `GraphQL` | `query text` | `nobody` | `low` | `keep` | `-` | `protocol` |
| `ts:src/guard+request+review+history+ui` | `src/pr-stats.ts:100` | `SPANS` | `PR timeline spans` | `stat definitions` | `nobody` | `low` | `keep` | `-` | `format` |
| `ts:src/guard+request+review+history+ui` | `src/coderabbit.ts:18` | `INSTALL_HINT` | `curl https://cli.coderabbit.ai/install.sh` | `install hint URL` | `nobody` | `low` | `keep` | `-` | `text` |
| `ts:tools+mods+plugin+xtask+arch` | `mods/compact-work/hooks/poll-gate.ts:4` | `POLL_BUDGET_MS` | `60000` | `total wait Poll may spend per turn before gate trips` | `user` | `med` | `configurable` | `mods.compact-work.poll-budget` | `mod config; unit table at :25` |
| `ts:tools+mods+plugin+xtask+arch` | `mods/compact-work/hooks/register.tsx:70` | `MAX_TURNS` | `200` | `turns kept in compact view` | `user` | `low` | `configurable` | `mods.compact-work.max-turns` |  |
| `ts:tools+mods+plugin+xtask+arch` | `mods/compact-work/hooks/summary.ts:50` | `PATH_MAX_CHARS 60, TARGET_CHARS 70, GROUP_TARGET_CHARS 30, GROUP_TARGETS 2` | `summary widths` |  | `user` | `low` | `configurable` | `mods.compact-work.widths` |  |
| `ts:tools+mods+plugin+xtask+arch` | `mods/compact-work/hooks/summary.ts:49` | `EDIT_TOOLS` | `Edit,Write,MultiEdit,NotebookEdit` | `tool categories` | `user` | `low` | `configurable` | `mods.compact-work.tool-kinds[{kind,tools}]` |  |
| `ts:tools+mods+plugin+xtask+arch` | `mods/compact-work/hooks/summary.ts:717` | `DIFF_LANGUAGES` | `diff,patch,udiff` | `fence languages treated as diffs` | `user` | `low` | `configurable` | `mods.compact-work.diff-languages` |  |
| `ts:tools+mods+plugin+xtask+arch` | `mods/compact-work/hooks/summary.ts:545` | `MIN_SHOWN_MS` | `1000` | `hide durations under` | `user` | `low` | `configurable` | `mods.compact-work.min-shown` |  |
| `ts:tools+mods+plugin+xtask+arch` | `tools/bench-hooks.ts:12` | `WARMUP 5, RUN_TIMEOUT_MS 30000, OK_EXITS 0,2` | `bench harness` |  | `dev` | `low` | `keep` | `-` | `dev tooling only` |
| `ts:tools+mods+plugin+xtask+arch` | `tools/bench-status.ts:19` | `WARMUP 5, RUN_TIMEOUT_MS 30000` | `bench harness` |  | `dev` | `low` | `keep` | `-` | `dev tooling only` |
| `ts:tools+mods+plugin+xtask+arch` | `tools/bench-gui-model.ts:11` | `WORKSPACES 25, RUNS 2000, ROWS 50` | `bench harness` |  | `dev` | `low` | `keep` | `-` | `dev tooling only` |
| `ts:tools+mods+plugin+xtask+arch` | `tools/oxlint/anti-slop/rules/require-safety-comment-for-type-assertion.ts:7` | `DEFAULT_SAFETY_MARKERS` | `SAFETY` | `lint rule option` | `dev` | `low` | `keep` | `-` | `arch/lint-ceiling (already a rule option)` |
| `ts:tools+mods+plugin+xtask+arch` | `tools/oxlint/anti-slop/rules/no-shape-in-symbol-names.ts:4` | `FORBIDDEN_SYMBOL_NAME` | `shape` | `lint rule` | `dev` | `low` | `keep` | `-` | `arch/lint-ceiling` |
| `ts:tools+mods+plugin+xtask+arch` | `plugin/skills/whip/SKILL.md:115` | `draft hold hours` | `read from watch.draft-hold-hours` | `skill reads config get` | `user` | `low` | `configurable` | `-` | `already configurable` |
| `ts:tools+mods+plugin+xtask+arch` | `plugin/skills/optimize-usage/SKILL.md:12` | `history window` | `168 hours (7 days)` | `analysis window in skill text` | `user` | `low` | `configurable` | `history.report-hours` | `skill takes --hours; make default a key` |
| `ts:tools+mods+plugin+xtask+arch` | `plugin/skills/audit-reviews/SKILL.md:14` | `window and noise thresholds` | `30 days; noise above 50% with 10+ decided` | `skill heuristics` | `user` | `low` | `configurable` | `review.audit.{days,noise-share,min-decided}` |  |
| `ts:tools+mods+plugin+xtask+arch` | `plugin/skills/distill/SKILL.md:18` | `SKILL.md length ceiling` | `about 300 lines (150-200 good)` | `distill guidance` | `dev` | `low` | `keep` | `-` | `arch/lint-ceiling` |
| `ts:tools+mods+plugin+xtask+arch` | `plugin/skills/ship-pr/SKILL.md:68` | `commit subject limits` | `50 chars, guard refuses over 72` | `commit message check` | `user` | `low` | `configurable` | `guard.commit-subject-max` | `72 enforced by guard code; make key` |
| `ts:tools+mods+plugin+xtask+arch` | `plugin/skills/scope-item/SKILL.md:26` | `body truncation` | `4000 chars` | `item body cap in brief` | `user` | `low` | `configurable` | `pm.body-max-chars` |  |
| `ts:tools+mods+plugin+xtask+arch` | `plugin/skills/resolve-feedback/SKILL.md:43` | `default cut` | `600 chars, 8 hunk lines, 40 log lines` | `thread render cut` | `user` | `low` | `configurable` | `watch.context.{chars,hunk-lines,log-lines}` | `same keys as pr-context` |
| `ts:tools+mods+plugin+xtask+arch` | `plugin/skills/workspace/SKILL.md:54` | `index.lock age` | `60 s` | `repo unlock stale age` | `operator` | `low` | `configurable` | `git.index-lock-stale` | `60s` |
| `ts:tools+mods+plugin+xtask+arch` | `plugin/skills/workspace-admin/SKILL.md:93` | `sidebar width bounds` | `12 to 80` | `repos.toml sidebar.width range` | `nobody` | `low` | `keep` | `-` | `invariant` |
| `ts:tools+mods+plugin+xtask+arch` | `plugin/skills/optimize-usage/SKILL.md:37` | `heavy-max-parallel default` | `1` | `check-queue.heavy-max-parallel default` | `operator` | `med` | `configurable` | `-` | `already configurable` |
| `ts:tools+mods+plugin+xtask+arch` | `plugin-review/skills/mob-review/SKILL.md:1` | `persona list and guard globs` | `persona-* skill dirs (17)` | `which personas exist` | `user` | `low` | `configurable` | `-` | `already configurable (review.personas, review.exclude)` |
| `ts:tools+mods+plugin+xtask+arch` | `xtask/src/config.rs:85` | `default_max_lines` | `1000` | `file-lines max` | `dev` | `low` | `keep` | `-` | `arch/lint-ceiling (arch.toml [file-lines] max overrides)` |
| `ts:tools+mods+plugin+xtask+arch` | `xtask/src/workspace.rs:406` | `longest files report threshold` | `600 lines` | `informational report` | `dev` | `low` | `keep` | `-` | `arch/lint-ceiling` |
| `ts:tools+mods+plugin+xtask+arch` | `xtask/src/rules/shape.rs:24` | `MAX_REQUIRED_METHODS` | `5` | `trait size ceiling` | `dev` | `low` | `keep` | `-` | `arch/lint-ceiling` |
| `ts:tools+mods+plugin+xtask+arch` | `xtask/src/rules/errors.rs:87` | `SHOWN` | `8` | `violations printed per rule` | `dev` | `low` | `keep` | `-` | `output cosmetic` |
| `ts:tools+mods+plugin+xtask+arch` | `xtask/src/rules/primitives.rs:15` | `BARE` | `17 primitive type names` | `bare-primitive rule set` | `dev` | `low` | `keep` | `-` | `arch/lint-ceiling` |
| `ts:tools+mods+plugin+xtask+arch` | `xtask/src/budget/mod.rs:21` | `BUDGET_FILE` | `arch/budget.toml` | `budget path` | `dev` | `low` | `keep` | `-` | `arch/lint-ceiling` |
| `ts:tools+mods+plugin+xtask+arch` | `xtask/src/budget/shell.rs:11` | `TREE_TARGET` | `x86_64-unknown-linux-gnu` | `target for cargo tree` | `dev` | `low` | `keep` | `-` | `arch/lint-ceiling` |
| `ts:tools+mods+plugin+xtask+arch` | `arch/budget.toml:11` | `max-unique-crates 270, max-check-seconds 30, tolerance-percent 50` | `dependency and compile budget` |  | `dev` | `low` | `keep` | `-` | `arch/lint-ceiling` |
| `ts:tools+mods+plugin+xtask+arch` | `arch/arch.toml:14` | `layers map` | `crate to layer` | `layer ceilings` | `dev` | `low` | `keep` | `-` | `arch/lint-ceiling` |
| `ts:tools+mods+plugin+xtask+arch` | `arch/arch.toml:194` | `file-lines max/allow` | `per-file line ceilings` |  | `dev` | `low` | `keep` | `-` | `arch/lint-ceiling` |
| `ts:tools+mods+plugin+xtask+arch` | `arch/expect-budget.toml:1` | `per-crate expect budget` | `escape hatch ceilings` |  | `dev` | `low` | `keep` | `-` | `arch/lint-ceiling` |
