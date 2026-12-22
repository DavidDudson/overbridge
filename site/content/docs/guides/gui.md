+++
title = "GUI"
weight = 4
+++

`overbridge gui` opens the native window `ob-gui`. It is off until you turn it on, and tmux stays the default interface.

```toml
# repos.toml
[gui]
enabled = true
```

Set `[gui] default` to make it the default. The program is `ob-gui` from your PATH, or the one named by `OVERBRIDGE_GUI_BIN`. On Nix, the package wraps `ob-gui` with the display, font and GPU libraries it loads.

To change the window, see [GUI development](@/docs/guides/gui-development.md).

If the window opens blank, see [Troubleshooting](@/docs/project/faq.md).
