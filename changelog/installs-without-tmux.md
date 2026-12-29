+++
title = "Installing overbridge no longer installs tmux"
description = "The Homebrew formula and the Nix package no longer depend on tmux."
date = 2026-12-29

[extra]
group = "changed"
docs = "migrations/gui-only.md"
+++

overbridge runs no tmux command, so neither package pulls it in. If you use tmux yourself, install it separately.
