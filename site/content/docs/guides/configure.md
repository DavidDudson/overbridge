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

Check the result with `overbridge config check` and `overbridge config show`. Every key is under [overbridge.yml](@/docs/reference/manual.md#overbridge-yml) in the manual.
