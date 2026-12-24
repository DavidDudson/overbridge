# JavaScript and TypeScript unit tests (Vitest, Jest, Testing Library)

Detail for persona-tests' unit-test lane. Rule numbers refer to [../SKILL.md](../SKILL.md).

## Before flagging

- **Read the runner config first.** Vitest's `restoreMocks`, `clearMocks` and `unstubGlobals` (Jest: `restoreMocks`, `clearMocks`, `resetMocks`) restore spies and globals between tests. If a project sets them, it needs no manual `afterEach` restore, so a missing one is not leakage (rule 12). From Vitest 3, `restoreMocks` only restores `vi.spyOn` originals and no longer clears call history on a plain `vi.fn()`. A `mockClear()` on a module-level `vi.fn()` under `restoreMocks` alone is needed, not redundant (rule 24).
- **Read the installed version** from the lockfile or root `package.json` before calling an API outdated (rule 24).
- **Check which `screen` the spec imports** before flagging a missing `await` on `findBy*` (rule 13). A project helper can wrap Testing Library's `screen` with synchronous `findBy*` on purpose.
- **A console-failing setup** (such as `vitest-fail-on-console`) turns any console output into a failure. A `vi.spyOn(console, …)` that swallows a real warning hides a defect (rule 15).

## Recurring shapes

- **Hard waits (rule 10):** `await new Promise(r => setTimeout(r, N))` with N > 0. Use `waitFor`/`vi.waitFor` or a promise flush.
- **Wall clock (rule 10):** `Date.now()` or `new Date()` with no `vi.setSystemTime(fixedDate)` (Jest: `jest.setSystemTime`).
- **Fake timers after mount (rule 10):** `vi.useFakeTimers()` called after `render`/`mount`, so timers scheduled during mount escape `runAllTimersAsync()`. Enable them before rendering.
- **Time zone (rule 10):** under Vitest's `pool: 'threads'`, Node applies a runtime `process.env.TZ` change (and so `vi.stubEnv('TZ', …)`) only on the main thread. So a worker keeps the runner's zone. Never suggest either as the fix. Point to a `TZ` env in the project's test config or `globalSetup`, a forks-pool project, or a test that doesn't depend on the zone. A spec that sets TZ this way is a false pass.
- **Real-time delays (rule 11):** a raised per-test timeout (`test('…', { timeout: 15_000 }, …)`, a bumped `testTimeout`) around a retry backoff, debounce or poll. The fix, scoped to the `describe` that needs it:
  - `vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] })` in `beforeEach` and `vi.useRealTimers()` in `afterEach`. When other tests in the block move `Date` with a spy or `vi.setSystemTime`, fake only the timer functions. Faking `Date` too breaks those.
  - Drive delays with `await vi.runAllTimersAsync()` or `await vi.advanceTimersByTimeAsync(ms)`, never the sync `runAllTimers`, which skips the promise work between retries.
  - Mark a call expected to reject as handled (`promise.catch(() => undefined)`) **before** advancing the timers, then await it. Otherwise the runner reports an unhandled rejection and fails the file.
  - A cooldown or cache path that rejects before any timer is scheduled needs no clock advance.
- **Leakage (rule 12):** `vi.stubGlobal(…)` (`FileReader`, `window.open`, `ResizeObserver`), `vi.setSystemTime`, or a `classList` mutation left unrestored with no `unstubGlobals`/`restoreMocks`. Also a hand-rolled `globalThis.x = …` that `vi.stubGlobal` would restore.
- **`waitFor` (rule 14):** put exactly one assertion inside and the rest after it. Put no clicks, events or renders inside. `eslint-plugin-testing-library`'s `no-wait-for-multiple-assertions` enforces the first half where it is on.
- **Vacuous (rule 15):** `wrapper.find('x').toBeDefined()` (a Vue Test Utils wrapper is always defined, found or not). `findByText('…-stub')` against a stub that renders nothing. Asserting a raw string where a select's model is an option object.
- **Selectors (rule 23):** prefer `getByRole`, `getByLabelText`, `getByText`, `getByPlaceholderText` over `getByTestId`. Before proposing `findByRole('alert')` or a similar role, confirm no other element in the rendered tree carries it, or the query throws "Found multiple elements". Field validation messages often carry it.
- **Mount depth (rule 24):** Vue Test Utils `shallowMount` stubs children and isolates the unit; `mount` renders them. Use the deep one only for parent and child interaction.
- **Style (rule 24):** prefer `test` over `it` when the repo does; `test.each`/`describe.each` for value-varied cases.
