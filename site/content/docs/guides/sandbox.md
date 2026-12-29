+++
title = "Sandbox (observe mode)"
weight = 5
+++

An audit of what agents reach for is on by default. It blocks and prompts nothing. Set `mode: off` in the root `config.yml` to stop it. Each access the policy would prompt for or refuse is recorded as `would-prompt` or `would-block` under `<meta>/sandbox/<workspace>.jsonl`.

```yaml
sandbox:
  mode: observe          # observe (default) or off
  allow-mcp: []          # MCP servers whose tools pass; claude-in-chrome is would-block unless listed
  web-ports: ["47821", "3000-3999"]
  allow-exec: [overbridge, git, rg]
  allow-paths: ["~/.cache/nix"]
  rules:                 # first match wins
    - { id: gh-api, kind: net, match: ["api.github.com"], programs: [gh], action: allow }
```

Without a rule, a workspace may also reach its own saved tool results (`<claude config>/projects/<its folders>/<session>/tool-results`). Its transcripts and other workspaces' results are still recorded.

A rule's `kind` is `net`, `localhost`, `fs`, `exec` or `tool`; its `action` is `allow`, `prompt` or `block`. `programs` limits a rule to what those programs reach, matched by file name (`gh`, `python*`). The commands `find -exec` and `fd -x` run are judged like any other. Events keep the workspace, agent, tool, target and rule, never an argument or command line.

`overbridge sandbox` prints the summary (default), the latest `events`, or `suggest` (allow rules for the most frequent would-prompt targets, ready for `guard propose`).
