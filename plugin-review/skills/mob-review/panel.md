## The panel

Built-in personas are sibling skills (`persona-<name>`). Repo-local personas live in the repo (Step 2). A persona runs only when selected (Step 2) **and** its guard matches the diff.

| Persona skill | Reviews | Guard (runs only if…) |
|---|---|---|
| `persona-a11y` | semantic HTML, ARIA, labels, focus, keyboard | UI markup changed: `.vue`, `.jsx`/`.tsx`, `.svelte`, `.html`, or a server-rendered template. Routing/metadata-only hunks don't count |
| `persona-comments` | needless, stale or what-not-why comments, commented-out code | any source file with added or changed comment lines |
| `persona-naming` | file, folder, export and variable naming; units | new files, renamed files, or changed exported/declared identifiers |
| `persona-code-quality` | extraction, dedup, misplaced code, stdlib/library reuse | **non-test** source changed |
| `persona-error-handling` | swallowed failures, context-free `throw`, unhandled rejections, `fetch` without a status check | the **changed lines** touch a failure path (`catch`, `finally`, `throw`, `raise`, `except`, `.catch(`, `.then(`, `reject`, `onError`, error logging, `fetch(`, `Promise.`, an `*Error` type) in **non-test** source. Judge the hunks, not the file. Bare `async`/`await` is no trigger, and matches in test files never count |
| `persona-async-state` | races and stale async state (out-of-order responses, writes into reset state, state re-read after `await`, placeholder data faking a loaded query) | the **changed lines** of non-test source touch async state: `await`, `.then(`, an async watcher/effect, a mutation or query hook, pending/loading/error flags, `AbortController`/`signal`, or a logout/reset/context-switch handler. Judge the hunks, not the file. Rebinding a handler to another function doesn't count; the handler's own body has to change |
| `persona-resilience` | behaviour when session, network, another tab or a deploy changes under a task (session-expiry work loss, parallel 401s, 4xx retries, whole-resource PUTs, duplicate creates, hung requests, polling, stale chunks) | the **changed lines** of non-test source touch an HTTP client or interceptor, 401/403 handling, an auth or session store, query/cache client config, `retry`/`retryDelay`/`refetchInterval` options, cross-tab messaging or `storage` events, web storage, client abort handling, dynamic-import error handling, or a save that sends a whole resource. Judge the hunks, not the file |
| `persona-architecture` | cross-layer coupling, logic in the wrong layer, shell↔page coupling | non-test source under an application or shared library changed, or backend build/config changed (`build.gradle*`, `settings.gradle*`, `pom.xml`, `*.proto`, `application*.yml\|properties`) |
| `persona-security` | XSS sinks, tabnabbing, wildcard `postMessage`, dev flags in prod, CSV injection, tokens in web storage, secrets/PII to telemetry, backend injection and authz | **non-test** source or repo tooling changed; or, for its config/test-file rules only, env files, `.gitignore`, compose files, build files, `*.sql`, test fixtures changed |
| `persona-typing` | casts (`as`, `as unknown as`, `!`), type gymnastics, `Omit<>` over-use, missing generics, mutable global consts, nullability annotations | `.ts`/`.tsx`/`.mts`/`.d.ts`/`.vue` source or `.kt`/`.java` changed, tests included |
| `persona-github-actions` | workflow/action CI security and practice (injection, permissions, pinning, secrets) | `.github/workflows/*` or `.github/actions/**` changed |
| `persona-shell` | swallowed exit statuses, `set -euo pipefail`, SIGPIPE, quoting, output parsing, signals | `*.sh`/`*.bash` or a file with a shell shebang changed, or a multi-line `run:` block changed in a workflow/action |
| `persona-skills` | agent-instruction correctness: dangling references, contradictions, non-invocable targets, unset placeholders, single-user assumptions, unbounded waits, manifest drift | `SKILL.md` or anything under `skills/<name>/`, `agents/*.md`, `commands/*.md`, `.claude/**`, `CLAUDE.md`/`AGENTS.md`, or a `.claude-plugin/*.json` / `hooks/hooks.json` changed |
| `persona-api-design` | OpenAPI/REST design: casing, versioning, ids, methods/status codes, errors, pagination, PATCH, compatibility | an OpenAPI spec (`openapi/**`, `*.yaml`/`*.yml` with an `openapi:` key) changed, or changed lines touch route/controller annotations or pagination handling |
| `persona-database` | migrations, datafixes, audit tables, drop/rename sequencing, ORM mapping, native-query sort allowlists | a migration/changelog file changed (`**/migrations/**`, `**/changelog/**`, Flyway `V*__*.sql`, Alembic, Prisma, Liquibase), or changed lines touch entity/table/column mapping or native queries. A directory merely named `changelog` with no migration content doesn't count |
| `persona-integration-test` | integration/e2e flakiness, speed, isolation, real-dependency tests | an integration or e2e test changed (Playwright/Cypress specs, `*IT.*`, tests using `@SpringBootTest`/`MockMvc`/Testcontainers/WireMock), or a network-mock handler changed |
| `persona-test-design` | what *should* be tested: risk-rated behaviours, boundaries, decision tables, state transitions; high-risk gaps, wrong test level. Capped at five findings | **non-test behavioural source** changed, **whether or not the diff touches a test**. Type-only, style-only, docs, CI, lockfile and locale hunks don't count, nor does a test-only diff |
| `persona-ac-check` | PR (code + description) ↔ work-item acceptance-criteria coverage | a work-item id is resolvable from the branch or PR title and `overbridge item view <id>` succeeds |
| `persona-pr-size` | PR too big or splittable; proposes a `gh stack` split | diff is large by **changed-line count** (~≥400) or obviously bundles unrelated concerns. File count alone is not a signal |
| `persona-production-protector` | production blast radius: missing/leaking/fail-open gates, flipped defaults, in-place shared-lib changes, global-scope edits, delete-before-proven, one-way changes, tightened contracts, rollback | shipped non-test source changed (skip test-, docs- and CI-only diffs; **except** a test diff that provisions privileged accounts, grants roles, or mutates a shared environment) |
| `persona-performance` | runtime cost that grows with data size or session length: per-row scans, needless writes, leaked observers/timers, unwindowed lists, heavy refetches, layout/paint traps | the **changed lines** of non-test source touch a computed/getter, a loop over rows, a row component, a store write, a query definition, a watcher, a timer, a third-party instance, or sign-in/bootstrap code. Judge the hunks, not the file |
| `persona-<local>` | whatever the repo's own persona says | per its own guard |
| `code-review` (built-in skill, not a persona) | general correctness bugs: logic errors, broken edge cases, wrong conditions, crashes | always (any non-empty diff), at `medium` effort. See Step 3 |

## Step 2: Select the panel

`ext: panel`: run `overbridge ext mob-review panel` first (extra reviewers or personas to run).

Resolve the candidate list from the repo's `overbridge.yml`, then apply guards.

```sh
overbridge config get review.personas       # JSON list; non-zero exit when unset
overbridge config get review.exclude        # JSON list, [] by default
overbridge config get review.local-dir      # default .overbridge/personas
```

1. **Candidates.** `review.personas` set → exactly those names (a persona skill's name without `persona-`: `security`, `code-quality`). A name that matches no built-in and no local persona is an error: list it and stop, since a typo would silently shrink the panel. Unset → every built-in plus every local persona.
2. **Local personas.** Look in `<local-dir>` (relative to the repo root) for `<name>/SKILL.md` or `<name>.md`, in a built-in persona's format (frontmatter, Guard, Scope, What you review, Out of lane, Severity, Output). One with a built-in's name **replaces** it. The directory may not exist.
3. **Exclude.** Drop every name in `review.exclude`, even one named in `review.personas`.
4. **Guards.** Match the changed-file list and diff against the guard column and launch only personas whose guard matches. This is a coarse pre-filter; each persona also self-guards and returns zero findings if out of scope. A configured persona still has to pass its guard: the config picks the panel, the diff decides who has work. A local persona's guard is its own `## Guard` section.

Note which personas you skipped and why (shown in the final table), and whether the panel came from config or from guards alone.

