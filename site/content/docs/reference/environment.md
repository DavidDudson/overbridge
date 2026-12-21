+++
title = "Environment"
weight = 9
+++

| Variable | Default | Purpose |
|---|---|---|
| `OVERBRIDGE_ROOT` | `~/workspaces` | the workspaces root |
| `OVERBRIDGE_NAME` | none | binds the process to a workspace |
| `OVERBRIDGE_SESSION` | `workspaces` | the tmux session name |
| `OVERBRIDGE_SELF` | script path | how generated hooks and layouts invoke `overbridge` |
| `OVERBRIDGE_PACKAGE` | found from `PATH` | the installed package folder, the one holding `.claude-plugin/marketplace.json` (`share/overbridge` in the Nix build) |
| `OVERBRIDGE_GUI_BIN` | `ob-gui` on `PATH` | the program `overbridge gui` opens |

Set `OVERBRIDGE_PACKAGE` when `overbridge` on `PATH` is a wrapper that does not sit under the package folder, such as the Nix `overbridge` package in a home-manager profile. Without it a workspace loads no plugins.

The root `config.yml` holds `guard`, `sandbox`, `watch`, `agent` and the other root-only blocks. Its sections are in [Configuration sections](@/docs/reference/configuration.md).
