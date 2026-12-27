+++
title = "The orchestrator"
weight = 2
+++

`overbridge up` opens a tmux session whose first tab is the **orchestrator**: Claude running in the overbridge root under its own guard, which lets it coordinate but not do a workspace's work. Use it for work that spans workspaces, such as filing issues, starting workspaces, or asking every workspace what is still outstanding (the `whip` skill).

Each workspace gets its own tab: a sidebar down the left, the top panel across the top, then the agent with the turns panel above it. The diff opens to the agent's right, and a terminal opens from the top panel.

Alt+1 to 9 jump between tabs. Press `?` in the sidebar for every key.
