## The panel

Built-in personas are sibling skills (`persona-<name>`). Repo-local personas live in the repo (Step 2). A persona runs only when selected (Step 2) **and** its guard matches the diff. The guards below are the human description: `overbridge review plan` applies them from each persona's `guard-*` frontmatter, so change both together (`overbridge skills lint` checks the row exists).

| Persona skill | Reviews | Guard (runs only if…) |
|---|---|---|
| `persona-readability` | comments (noise, drift, over-length, reaching outside the codebase), names and file placement, type readability (casts, type gymnastics, nullability) | a changed line in a source file is a comment or doc line (`//`, `/* */`, `*`, `#`, `<!--`, docstring quotes). A diff with no such line skips it, naming and type lanes included |
| `persona-structure` | local code quality (extraction, dedup, misplaced code, library reuse), layering and coupling, API currency against the installed versions | **non-test** source changed, or backend build/config changed (`build.gradle*`, `settings.gradle*`, `pom.xml`, `*.proto`, `application*.yml\|properties`) |
| `persona-failure-paths` | error handling (swallowed or context-free failures, unhandled rejections, `fetch` without a status check), async state (races, stale or fake data), resilience (session expiry, other tabs, network, deploys) | the **changed lines** of non-test source touch a failure path or async state: `catch`, `throw`, `.then(`, `fetch`, `await`, a watcher/effect, a mutation, an abort signal, auth/session or storage. Judge the hunks, not the file |
| `persona-tests` | test design (risk-rated missing tests, wrong level; capped at five) and unit-test quality (flake, selectors, mocks and leakage, vacuous assertions, test data, suite size and runtime) | a test file changed (`*.test.*`, `*.spec.*`, `test_*.py`, `*Test.kt`, `*Test.java`, `tests/**`). A source-only diff skips it |
| `persona-ui` | accessibility and semantic HTML, plus the web interface guidelines (focus, input attributes, motion, typography, long content, images, theming, locale formats) | UI markup or styles changed (`.vue`, `.jsx`/`.tsx`, `.svelte`, `.html`, CSS), or class strings in `.ts`/`.js`. Judge the hunks |
| `persona-ui-input` | forms (Enter/Escape/submit, bounds, validation state), typed and pasted text, values shown when missing or awkward, URL and history state on lists, file pickers and imports | the **changed lines** of non-test UI source touch a form control, a schema rule, input wiring, a formatter, the route query or history, or a file input. Judge the hunks |
| `persona-performance` | runtime cost that grows with data or session length, reactivity correctness, query-cache use, shipped bytes (static imports of rare code, eager globs, heavy deps) | the **changed lines** of non-test frontend source touch derived state, a list render, a store write, a query, a watcher, a timer, an import or route, or `package.json`/bundler config changed. Judge the hunks |
| `persona-security` | XSS sinks, tabnabbing, wildcard `postMessage`, dev flags in prod, CSV injection, tokens in web storage, secrets/PII to telemetry, backend injection and authz | **non-test** source or repo tooling changed; or, for its config/test-file rules only, env files, `.gitignore`, compose files, build files, `*.sql`, test fixtures changed |
| `persona-production-protector` | production blast radius: missing/leaking/fail-open gates, flipped defaults, in-place shared-lib changes, global-scope edits, delete-before-proven, one-way changes, tightened contracts, rollback | shipped non-test source changed (skip test-, docs- and CI-only diffs; **except** a test diff that provisions privileged accounts, grants roles, or mutates a shared environment) |
| `persona-ac-check` | PR (code + description) ↔ work-item acceptance-criteria coverage | a work-item id is resolvable from the branch or PR title and `overbridge item view <id>` succeeds |
| `persona-skills` | agent-instruction correctness: dangling references, contradictions, non-invocable targets, unset placeholders, single-user assumptions, unbounded waits, manifest drift | `SKILL.md` or anything under `skills/<name>/`, `agents/*.md`, `commands/*.md`, `.claude/**`, `CLAUDE.md`/`AGENTS.md`, or a `.claude-plugin/*.json` / `hooks/hooks.json` changed |
| `persona-shell` | swallowed exit statuses, `set -euo pipefail`, SIGPIPE, quoting, output parsing, signals | `*.sh`/`*.bash` changed, or a multi-line `run:` block changed in a workflow/action |
| `persona-github-actions` | workflow/action CI security and practice (injection, permissions, pinning, secrets) | `.github/workflows/*` or `.github/actions/**` changed |
| `persona-api-design` | OpenAPI/REST design: casing, versioning, ids, methods/status codes, errors, pagination, PATCH, compatibility, spec-linter config | an OpenAPI spec or spec-linter config changed, or changed lines touch route/controller annotations or pagination handling |
| `persona-database` | migrations, datafixes, audit tables, drop/rename sequencing, ORM mapping, native-query sort allowlists | a migration/changelog file changed (`**/migrations/**`, `**/changelog/**`, Flyway `V*__*.sql`, Alembic, Prisma, Liquibase), or changed lines touch entity/table/column mapping or native queries |
| `persona-integration-test` | integration/e2e flakiness, speed, isolation, real-dependency tests, browser e2e retries and clocks | an integration or e2e test changed (Playwright specs, `*IT.*`, tests using `@SpringBootTest`/`MockMvc`/Testcontainers/WireMock), or a network-mock handler changed |
| `persona-<local>` | whatever the repo's own persona, or one from `persona-dirs`, says | per its own guard |
| addendum (`extends: <name>`) | house rules for `<name>`'s lane, read by `<name>`'s reviewer | rides with `<name>`; its own guard keys widen when `<name>` runs. Never spawned alone |
| `code-review` (built-in skill, not a persona) | general correctness bugs: logic errors, broken edge cases, wrong conditions, crashes | always (any non-empty diff), at `medium` effort. See Step 3 |

Whether the PR should be split is not a persona: `overbridge review plan` reports `size` (Step 1).

## Step 2: Select the panel

`ext: panel`: use `ext.panel` from `skill begin` if present (extra reviewers or personas to run).

`overbridge review plan` already resolved it: `review.personas` (unset means every built-in plus every local persona), repo-local personas from `review.local-dir` (`<name>/SKILL.md` or `<name>.md`; one with a built-in's name replaces it), `review.exclude`, then each persona's guard, which lives in its own frontmatter (`guard-*` keys, see `src/persona-guard.ts`); the table above is the human description of the same guards. Launch exactly `personas`. Each entry has the `path` of its skill, its `model`, whether it is `judge`, and any `addenda` (Step 3 hands them to its reviewer).

A `judge` persona's guard asks for a judgement the command cannot make (the changed lines must "touch a failure path", say) or has none (a local persona with no guard keys). Look at the hunks for it in `diff.patch` (grep, not a full read): when it plainly has no work, skip it and say `skipped (no <topic> in the hunks)`. In doubt, launch it; it self-guards.

Add the extra personas an `ext: panel` extension names. `skipped` lists the rest, each with its reason, for the final table; `panel` says whether config or the guards alone chose the panel.

