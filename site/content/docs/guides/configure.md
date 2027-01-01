+++
title = "Configure a repo"
weight = 4
+++

A repo's rules live in `overbridge.yml` at its root. For a repo you can't commit to, and for your own settings, use `<root>/config.yml`: `overbridge start` reads the repo's file from its default branch, and the root file layers over it.

## A GitHub repo with one app

```yaml
version: 1
project-management:
  name: github
  project: owner/repo
commands:
  test: npm test
  lint: npm run lint
apps:
  - id: web
    start: npm run dev -- --port {port}
    ports: [3000, 3001]
    ready: { http: "http://localhost:{port}" }
    open: true
ide: vscode
```

## A Jira repo with a tech-debt label

```yaml
version: 1
project-management:
  name: jira
  project: ENG
  url: https://example.atlassian.net
  tech-debt: label:tech-debt
commands:
  test: make test
review:
  exclude: [performance]
```

## Settings outside the repo

```yaml
# <root>/config.yml
version: 1
defaults:                  # under every repo's overbridge.yml
  ide: zed
owners:                    # every repo a GitHub owner holds
  my-org:
    commands:
      lint: pnpm lint
repos:                     # over one repo's overbridge.yml
  app:
    commands:
      test: pnpm test --run
  infra:
    project-management: ~  # null removes a key
```

The app saves its own settings in `<root>/app-settings.json`, with the same keys as `config.yml` except `owners`. `config.yml` wins key by key, so what you write there is read-only in the app. One exception: a per-repo value the app saves also beats that repo's `overbridge.yml` and the `defaults` and `owners` lines of `config.yml`; a `repos.<name>` line of `config.yml` still wins. If the app file does not load, delete it to return to `config.yml` alone.

## Providers

overbridge detects the languages, build tools, reviewers, CI and trackers a checkout uses. To see which are active and why, run:

```sh
overbridge providers ls
```

To correct what it detects, set `providers.<id>.enabled` in `overbridge.yml`, or in `config.yml` under `defaults`, `owners.<owner>` or `repos.<name>`:

```yaml
providers:
  typescript:
    enabled: false
```

The root `config.yml` wins over the repo file, and the repo file wins over detection. A repo file can switch a review, CI or ticket provider on, never off. A declared `project-management.name` decides the tracker over both. For now these settings change only what `providers ls` reports.

## Cron schedules

Declare schedules in `<root>/config.yml`. A repo's `overbridge.yml` cannot set them. None are set by default, and nothing runs them yet.

```yaml
# <root>/config.yml
schedules:
  time-zone: Europe/London       # default UTC
  jobs:
    nightly-audit:
      cron: "0 3 * * *"          # minute, hour, day of month, month, weekday
      repo: app                  # a registered repo
      task: Audit the dependencies
```

A time the clocks skip counts that much later, and a time they repeat counts once. `overbridge config check` reports a bad expression or time zone and a repo that is not registered.

## How a repo releases

Set `release` in `<root>/config.yml`, for every repo or under `repos.<name>`. A repo's `overbridge.yml` cannot set it, and a repo with no `start` has no release information.

```yaml
# <root>/config.yml
repos:
  app:
    release:
      start: push-tag            # ci-tags, push-tag or every-merge
      workflow: release.yml
      tag-pattern: "v*"
      ask-before-production: true
      released-when: published   # tagged, published or deployed
      production-environment: production   # the deployments "deployed" and the Production step read
      staging-environment: staging         # adds a Staging step; unset shows none
      stale-after: 7d
```

Check the result with `overbridge config check` and `overbridge config show`. Every key is under [overbridge.yml](@/docs/reference/manual.md#overbridge-yml) in the manual.
