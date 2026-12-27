+++
title = "Environment"
weight = 9
+++

| Variable | Default | Purpose |
|---|---|---|
| `OVERBRIDGE_ROOT` | `~/workspaces` | the workspaces root |
| `OVERBRIDGE_NAME` | none | binds the process to a workspace |
| `OVERBRIDGE_SESSION` | `workspaces` | the tmux session name |
| `OVERBRIDGE_SELF` | the running executable | how generated hooks and layouts invoke `overbridge` |
| `OVERBRIDGE_PACKAGE` | the running build's own package | a package folder to use instead, the one holding `.claude-plugin/marketplace.json` |
| `OVERBRIDGE_GUI_BIN` | `ob-gui` beside the running `overbridge`, else on `PATH` | the program `overbridge gui` opens |

`overbridge` finds its package beside its own binary, or beside the `overbridge` on `PATH`. Set `OVERBRIDGE_PACKAGE` to use another folder, such as a checkout. A value ending in `share/overbridge` is ignored when the running build has its own package, so a value left over from before an upgrade does no harm.

The root `config.yml` holds `guard`, `sandbox`, `watch`, `agent` and the other root-only blocks. Its sections are in [Configuration sections](@/docs/reference/configuration.md).
