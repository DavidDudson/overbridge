+++
title = "Lint only the files a branch changed"
description = "With check-scope.lint set to changed, overbridge check refuses a whole-project lint and --changed lints the branch's files with typed rules off, so a local check does not run the typed lint of a whole app. It stays off until the next major release unless you set it."
date = 2026-12-30

[extra]
group = "changed"
breaking = true
docs = "migrations/changed-only-lint.md"
media = "demos/cli-changed-lint-9a55ad64.mp4"
+++
