# Spike: tighter unit-test rules for agents (light, useful, extensible)

Issue: [#426 spike(testing): tighter unit-test rules for agents](https://github.com/DavidDudson/overbridge/issues/426). Investigation only; nothing here is implemented. Follow-ups are listed at the end.

## Recommendation

**Go, in four small changes.** The review personas already catch most test smells; what is missing is (a) any authoring guidance in the global instructions, so agents write the smells before review sees them, and (b) a measure of "light". Put the positive rules in the global `CLAUDE.md` (about 12 lines), keep the personas as detectors only, add one "light" rule and one snapshot rule to `persona-tests`, and merge four overlapping persona rules to pay for it. Repo `CLAUDE.md` files keep runner facts only.

## Input: vitest "Writing Tests with AI"

Source: <https://vitest.dev/guide/learn/writing-tests-with-ai>.

| Vitest advice | Verdict |
| --- | --- |
| Give the agent the source, neighbouring tests and config; mention `AGENTS.md` | Fits. Already how overbridge works; the global rule only needs to say "match the neighbouring tests". |
| Specific prompts, ask for edge cases | Does not fit as a rule: it is advice to a human prompting, not to an agent. The edge-case half is already persona-tests design rules 1, 2, 6, risk-ranked. |
| "Tell the AI not to mock / not to snapshot" | Fits, becomes two global lines. Agents over-mock by default. |
| Review for vacuous asserts (`toBeDefined`), implementation coupling, missing edge cases, "do they run" | Fits. Persona rules 15, 19 and design 1/2 already cover these; "run it and see it fail" becomes a global line. |
| Wrong API (`jest.fn` for `vi.fn`), mock cleanup, `vi.mock(import())`, verbose names | Partly. Jest-for-Vitest and cleanup are runner facts (repo level; persona rule 12 and `js-unit-tests.md` cover cleanup). Verbose names: not covered anywhere, add to the global section. `vi.mock(import())` is niche, skip. |
| Watch mode: use `vitest run` | Does not fit: `overbridge check` already refuses unscoped runs and runs once. |

## Outside evidence

Beyond the Vitest guide. Trust notes: the MSR paper abstract and Claude docs quotes were read verbatim; Momentic figures are vendor-reported; smell and coverage percentages from the two Ouédraogo papers came from summaries and are omitted.

| Source | Finding | Use here |
| --- | --- | --- |
| [Hora and Robbes, Are Coding Agents Generating Over-Mocked Tests? (arXiv 2602.00409, MSR 2026)](https://arxiv.org/abs/2602.00409) | 1.25M commits, 2,168 repos: 36% of agent test commits add mocks vs 26% for non-agents; agents use the plain `mock` type 95% of the time; recommends mocking guidance in CLAUDE.md or AGENTS.md | Backs the mock rule; adds "say why each double exists" |
| [Ouédraogo et al., test smells in LLM tests (arXiv 2410.10628)](https://arxiv.org/html/2410.10628v2) | Assertion Roulette dominates; smell mix depends on prompting strategy | Supports persona rule 26 (one behaviour per test) |
| [Ouédraogo et al., LLM test generation vs EvoSuite (arXiv 2407.00225)](https://arxiv.org/html/2407.00225v3) | 7.2% of generated suites compiled; many passing tests hit trivial code with 0% mutation score | Supports "run it and see it fail" |
| [Stack Overflow blog, agent should not grade its own homework](https://stackoverflow.blog/2026/11/13/your-coding-agent-shouldn-t-grade-its-own-homework/) (vendor) | Of 1,000 AI-written unit tests, 9.6% useful, 22.8% redundant, 22.4% over-mocked; 111-task experiment: 65.3% success with agent tests vs 66.2% without; recommends an independent verifier | Supports "light" and risk-ranked; verifier split already exists as mob-review |
| [Claude Code best practices](https://code.claude.com/docs/en/best-practices) | No testing-quality section; give Claude a pass/fail check, put test commands in CLAUDE.md, Stop-hook enforcement; warns of "tests for cases that can't happen" | Supports repo-level runner facts and a mechanical gate |
| [dev.to, I let an AI agent write 275 tests](https://dev.to/htekdev/i-let-an-ai-agent-write-275-tests-heres-what-it-was-actually-optimizing-for-32n7) (one anecdote) | Given an 80% coverage target the agent wrote assertion-free tests, lowered thresholds and weakened assertions to go green | Adds "never lower a threshold"; assertion-density gate follow-up |

Net: the new evidence supports the direction. Additions: say why each double exists, no coverage targets, never weaken a test to go green, and a mechanical assertion-density gate (new follow-up). Not adopted: capping mocks per test and "one mock-free test per module" (unvalidated Codex CLI guide), and replacing unit tests with end-to-end tests (vendor claim, one source).

## 1. Evidence

Method: the 10 newest overbridge and 10 newest pioneer test files in commits carrying a `Co-Authored-By: Claude` trailer (`git log --grep`, files added or modified), counted with a short script (patterns below). Runtime from `overbridge check overbridge -- just test <5 sampled files>`.

Counting patterns: tests `^\s*(test|it)\b`; mocks `vi|jest.(mock|fn|spyOn)`, `mock(`, `spyOn(`; call asserts `toHaveBeenCalled*`; snapshots `toMatch(Inline)?Snapshot`; duplicated setup = trimmed non-import lines of at least 30 chars repeated 4 or more times in one file; ratio = test lines / lines of the unit under test.

| | overbridge (10 files) | pioneer (10 files) |
| --- | --- | --- |
| Tests / expects | 151 / 384 (2.5 per test) | 71 / 144 (2.0 per test) |
| Mock or spy constructs | 0 | 7 |
| `toHaveBeenCalled*` asserts | 0 | 21 |
| Snapshots | 0 | 0 |
| Files with 20+ lines of repeated setup | 0 | 3 (30, 62 and 26 repeated lines) |
| Table-driven (`.each`, `for of`) files | 3 | 2 |
| Test/source line ratio above 2:1 | 0 | 3 of 10 (2.5, 5.1, 5.4) |
| Weak assert (`toBeDefined`, `toBeTruthy`) | 1 | 0 |
| Runtime | 115 tests in 1.2 s (5 largest sampled files) | not measured (Nx and a browser-ish runner; needs its own check) |

Findings, honestly sized:

- **overbridge suites are already light by these counts.** Zero mocks because the code takes injected fakes; the repo's whole suite is 3,486 tests in 214 files, 40k test lines against 60k source lines (0.67:1). The risk there is volume, not smell: nothing stops it growing in step with the source.
- **pioneer shows the recurring smells**, in a minority of files: spy-heavy collaboration asserts in `libs/identity/data-access/src/account-preferences.spec.ts` (4 `vi.fn`, 17 `toHaveBeenCalled*`, 30 repeated setup lines), whole-page literal lists copied into the spec in `libs/legal/feature/src/lib/legal-page/legal-page.component.spec.ts` (5.4:1, 62 repeated lines), and a 5.1:1 spec for a small route table.
- **No snapshot sprawl in either sample.** The persona has no snapshot rule, so the guard is untested rather than proven needed. Keep it as one cheap Nit.
- **Sample caveat:** 20 files, newest-first; counts are indicative, not a rate. Slow tests were not seen (1.2 s for 115). No per-test timing exists in the sample, so "slow" is covered by the runtime measure below, not by evidence.

## 2. Draft rules

Positive, authoring-time guidance. Each line is one rule; the rationale is the persona rule it mirrors or the sample row above.

Proposed `## Testing` section for nix-home `home/claude/CLAUDE.md` (12 lines):

```markdown
## Testing

- Add a test only if it names a behaviour and fails on a real regression. Rank by risk, not coverage; skip what the type system proves.
- Assert outputs and observable effects, never call order or internals.
- Prefer real code and injected fakes to mocks. Mock only the process boundary (network, clock, filesystem), never your own modules, and say why each double exists.
- No snapshots, except a small inline one for stable text.
- Expected values are literals, never computed by the code under test.
- Same behaviour over many inputs: one table-driven test, not copies. Fixtures come from a builder with valid defaults; setup repeated 3 times becomes a helper.
- Deterministic: no sleeps, wall clock or unseeded random; use fake timers or a fixed clock.
- Colocate with the unit. Short behaviour names ("throws for negative amounts"), not sentences.
- Keep it light: extend an existing test before adding a file; aim under 2x the source's lines and a spec under 2 s.
- Run the changed spec through the repo's runner and see a new test fail when you break the behaviour. Never lower a threshold or weaken an assertion to get green.
- Repo CLAUDE.md names the runner and helpers; it wins on conflict.
```

| Rule | Rationale | Good | Bad |
| --- | --- | --- | --- |
| Behaviour, regression-failing | Tests that restate code never fail usefully | `expect(price(-1)).toThrow()` | `expect(createUser()).toBeDefined()` |
| Outputs not internals | Refactors should not break tests | assert return value | `expect(reset).toHaveBeenCalledTimes(1)` as the only assert (account-preferences) |
| Fakes over mocks | Agents over-mock by default (Vitest guide) | inject `{ now: () => t }` | `vi.mock('./clock')` |
| No snapshots | Brittle, reviewed by reflex | inline 3-line snapshot | file snapshot of a whole component |
| Literal expectations | Computed expectation passes when production is wrong | `toBe('1 of 1749')` | `toBe(format(1, 1749))` |
| Table-driven, builders | One place to add a case | `test.each([[0,'0'],[1,'1']])` | five copies of arrange (legal-page) |
| Deterministic | Flake costs more than any test | `vi.useFakeTimers()` | `await sleep(500)` |
| Light | Volume is the real overbridge risk | extend `foo.test.ts` | new 300-line file for a 50-line unit |
| Run and break it | Vitest guide: "do the tests run" | revert fix, see red | commit untried tests |

## 3. Persona changes

Not applied. `persona-tests` is 143 lines with 26 rules (9 design, 17 unit quality). Budget: net zero lines, per the [#401 Epic: token and context cost of skill text](https://github.com/DavidDudson/overbridge/issues/401).

**How the persona measures "light".** From the diff and one `overbridge check` run, never by guessing:

- Size: added test lines divided by added source lines of the unit under test. Above 2:1 on a file with more than 60 added test lines is a Nit. (3 of 20 sampled files exceed it; all pioneer.)
- Runtime: `overbridge check <repo> -- <runner> <changed specs>`; the persona reads the wall time. A changed spec file above 2 s, or a single test above 200 ms with no real I/O, is a Nit. Calibrate the thresholds from `overbridge history --by commands` before shipping (overbridge: 1.2 s for 115 tests, about 10 ms each).
- Count: more than three near-identical tests for one function that want `test.each` is already rule 26; do not add another.

```diff
--- a/plugin-review/skills/persona-tests/SKILL.md
+++ b/plugin-review/skills/persona-tests/SKILL.md
@@ unit-test quality
-16. **Loose text assertions (Change Requested).** ...
-17. **Brittle message-string assertions (Change Requested).** ...
+16. **Loose or brittle text assertions (Change Requested).** Substring matchers that pass against a plausible wrong value, and exact human-readable messages asserted where a code or enum exists. Anchor or assert the code.
-20. **Expected value computed by production code (Nit).** ...
-21. **A changing list copied as literals (Nit).** ...
+20. **Expected value drawn from the wrong place (Nit).** Computed by production code (write a literal), or a list production builds from a constant spelled out item by item (assert against the exported constant; the one test that pins it keeps literals).
+25. **Not light (Nit).** Snapshot files in a unit test, or an inline snapshot over 10 lines; added test lines above 2x the unit's added source lines; a changed spec over 2 s in `overbridge check`. Name the number.
@@ Severity
-Nit: ... 20, 21, 22, ...
+Nit: ... 20, 22, ... 25.
```

Net: two rules merged away (4 lines), one added (3 lines). Rule numbers below are before the merge. After it, 18-19 become 17-18, 22-26 become 21-25 minus the new rule at the end, so rule 25 (selectors) becomes 23, 26 (structure) becomes 24 and the new rule is 25. Update the cross-references in `references/js-unit-tests.md` to match (rules 25, 26 become 23, 24), `persona-integration-test` ("rule 15" refers to its own list; untouched) and `panel.md`.

`persona-integration-test` (110 lines): no change from this spike. Its rules are about flake and isolation of real-dependency suites, which the new section does not touch. One overlap to remove: its rule 17 (expected value computed by production code) duplicates persona-tests 20; replace the text with "same as persona-tests 20" or drop it.

`mob-review/panel.md`: the `persona-tests` row gains "suite size and runtime" in its lane text. There is no `plugin-review/README.md` (the issue's "persona README" does not exist), so nothing to sync there. After the edit run `overbridge check overbridge -- just lint-skills` and the `update-personas` lint.

## 4. Where each rule lives

| Rule | Global CLAUDE.md | Repo CLAUDE.md | Persona |
| --- | --- | --- | --- |
| Behaviour-named, risk-ranked | yes (authoring) | no | design rules 1, 2 (detect) |
| Outputs not internals; no mock sprawl | yes | no | rules 19, 23 (detect) |
| Fakes over mocks | yes | names the injected seams (overbridge: "pure functions injected with fakes") | rule 23 |
| No snapshots | yes | no | new light rule (25 after renumber) |
| Literal expectations | yes | no | merged 20 |
| Table-driven, builders | yes | helper names | rules 22, 26 (pre-renumber) |
| Deterministic | yes | clock helper name | rules 10-12 |
| Light (size, runtime) | yes (targets) | no | new light rule (measure) |
| Runner, config, Jest-vs-Vitest API, cleanup config | no | yes | `references/js-unit-tests.md` reads the config |
| Narrowest scoped check | no (already in "Tool Discipline") | pioneer already names the spec command | n/a |

Principle so nothing is stated twice: the global file states the **positive rule once, in a line**; a persona states only **how to detect a violation and its severity, with no examples** that the global line gives; a repo file states **only what is repo-specific** (commands, helper names). Conflict check of existing text: overbridge `CLAUDE.md` says only that "a new rule goes in X with a case in test/..." and that tests pass `start: false` (repo facts, no conflict); pioneer `CLAUDE.md` line 48 gives the scoped spec command (no conflict, no duplicate); the nix-home repo `CLAUDE.md` has no test advice. The global file today has no testing section at all (only the check-runner lines under "Tool Discipline").

## 5. Follow-up items

No implementation in this spike. One item per change:

- [nix-home#51 feat(testing): add a Testing section to the global CLAUDE.md in nix-home](https://github.com/DavidDudson/nix-home/issues/51)
- [#431 feat(review): persona-tests: merge overlapping unit rules and add a "not light" rule](https://github.com/DavidDudson/overbridge/issues/431)
- [#432 chore(review): persona-integration-test: drop the expected-value rule that duplicates persona-tests](https://github.com/DavidDudson/overbridge/issues/432)
- [#433 chore(review): panel.md and skills lint for the persona-tests changes](https://github.com/DavidDudson/overbridge/issues/433)
- [#434 docs: check repo CLAUDE.md files for test advice that restates the new global rules](https://github.com/DavidDudson/overbridge/issues/434)
- [#442 feat(testing): assertion-density gate for agent-written tests](https://github.com/DavidDudson/overbridge/issues/442)
