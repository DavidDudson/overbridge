+++
title = "Start no longer leaves a workspace with no agent"
description = "`overbridge start` opens its tab in the running tmux session from any terminal. With no session it stops before creating a workspace and says to run `overbridge up --fresh`. With no tmux installed the server still runs the agent. With the window as the default (`gui.default`), it still creates the workspace for the window to run."
date = 2026-12-28

[extra]
group = "fixed"
+++
