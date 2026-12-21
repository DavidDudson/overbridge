+++
title = "Claude Code or Antigravity"
weight = 3
+++

Each workspace runs one agent: Claude Code (`claude`, the default) or Google's Antigravity CLI (`agy`).

```yaml
# root config.yml
agent: claude
agent-rules:
  - { agent: agy, priority: [Low, Lowest], labels: [tech-debt] }
```

Pick one for a single workspace with `overbridge start … --agent agy`. The choice is stored when the workspace is created, so changing the default never switches an existing workspace.
