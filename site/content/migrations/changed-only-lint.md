+++
title = "Local lint covers only changed files"
description = "From the next major release, overbridge check refuses a whole-project lint and lints the files the branch changed."
weight = 2

[extra]
release = "next major"
+++

## Who is affected

You run a whole-project `eslint` or `nx` lint through `overbridge check`.

## Steps

Until the next major release this is off. Turn it on early with `check-scope.lint: changed` in the root `config.yml`.

- Run `overbridge check <repo> --changed --targets lint` instead of the whole-project command.
- A repo without a flat ESLint config (`eslint.config.*`, ESLint 9 or later) needs `lint: project`, as a changed source file under no flat config fails the run.

```yaml
repos:
  app:
    check-scope:
      lint: project
```

## Check

Run `overbridge check <repo> --changed --targets lint` on a branch with a changed source file.

## Go back

Set `check-scope.lint: project`.
