# PR body template

Used for every PR in every repo instead of the repo's own `PULL_REQUEST_TEMPLATE.md`, unless the repo's `CLAUDE.md` says otherwise. Every PR has the same core; its type adds one block. No headings, no Yes/No fields, no checklists.

## Body

````markdown
<why: the problem or need, one or two sentences>

- <change in behaviour, one bullet per change>
- **Users:** <what they see once this merges>
- **Flag `<flag-key>`:** <state in production and staging>

<type block>

**Verified:** <what proves it>

[Acceptance criteria](<artifact url>)

<Closes #123>
````

## Filling rules

- **Write for the reviewer.** Say why, what changed and what proves it. No first person, no account of how the work went, nothing addressed to the author.
- **The diff covers how.** No file list or code walkthrough.
- Include a line only if it changes the review. Drop it otherwise: no "None", "N/A" or empty label.
- Aim for under 15 visible lines, not counting tables and images.
- Never write "gap" in a title or body. Name the missing test, behaviour or follow-up.
- The body never lists unfinished work or untested behaviour, and never mentions manual testing. Those go in the chat report (`check.md`). The one exception is the unfiled follow-up drafts of an unattended close-fully run (ship-pr, "Close fully").
- Never name a personal tool, skill, agent or review panel. Write the outcome ("covered by `Foo.spec.ts`").
- Strip every `<…>` placeholder before publishing.

### Core

- **Why:** first, unlabelled. State what is wrong or missing today, not what the PR does.
- **Bullets:** plain words a product manager would follow. A refactor, test, tooling or docs PR says which it is in the first bullet.
- **Users:** only when someone sees a difference on merge. Start the bullet that says it with `**Users:**`; don't repeat the change in a second bullet.
- **Flag:** `feat` PRs only, and only when the diff adds or reads a flag. Read the state from wherever the repo keeps it. A new flag is "new, off everywhere".
- **Verified:** one line naming the tests that fail without the change, or the before and after run. Add the variations covered when the change spans two or more (role, flag, state, locale). Drop it for docs-only and chore PRs.
- **Risk:** a `**Risk:**` line for a migration, a breaking change, a rollback that is more than a revert, or a rejected alternative the reviewer needs.
- **Assumptions:** a `**Assumptions:**` line per unverified guess from the plan, with what breaks if it is wrong.

### Type blocks

| PR type | Block |
| --- | --- |
| `feat` | Screenshots |
| `fix` | `**Cause:**` one line, then `**Before → after:**` the observed behaviour or error text |
| `perf` | Performance table |
| `refactor` | `**Unchanged:**` the behaviour that must stay the same |
| dependencies | Dependencies block |
| `docs`, `chore`, `test`, `ci` | none |

A PR that changes visible UI carries screenshots and one that changes a manifest or lockfile carries the Dependencies block, whatever its type. Performance work carries the Performance table, whatever its type.

### Screenshots

- Images from the visual-evidence step, never collapsed. A before/after table when existing UI changed; a single image with its route or story URL otherwise.

```markdown
| Before | After |
| --- | --- |
| ![<what it shows>](<url>) | ![<what it shows>](<url>) |
```

- No images → omit. The reason goes in the chat summary, not the body.

### Performance

```markdown
**Performance:** <data size, the action timed and where it ends, runs per side, and the build on each side>

| Metric | Target | Before (median) | Before runs | After (median) | After runs |
| --- | --- | --- | --- | --- | --- |
| <metric> | <the item's number, or None> | <value> | <run 1 / run 2 / run 3> | <value> | <run 1 / run 2 / run 3> |

<one or two sentences: whether the targets were met, and if not, where the time goes>
```

- **When:** the PR is performance work: a `perf` commit or PR type, an item whose ACs set a time, count or size target, or a parent about speed. Leave it out on any other PR.
- **Never collapse it.** The benchmark is the evidence for a performance change, so a reviewer must see it without expanding anything. **Verified** can point to it.
- **What to measure:** one row per metric the item sets a target for, plus the metrics that explain the result. **Target** is the item's number for that metric, or `None`.
- **How to measure:** the same data, the same steps and the same kind of build on both sides, medians of at least three runs. A dev build can't be compared with a production build. Name the test data by its size, never by the customer.
- **Missed target:** say so in the sentence under the table. It is an open item for the chat report.
- **Not measured yet:** keep the label and write `Not measured yet: <reason>` in place of the table. Each unmeasured target is an open item for the chat report.

### Acceptance criteria

The table lives on its own page, not in the body. Publish it as a private artifact with the session's artifact tool and link it. With no artifact tool or no criteria, leave the link out and say so in the chat summary. The page starts private: tell the user in the summary to share it with reviewers.

| # | AC | Tested by |
| --- | --- | --- |
| A | <AC, verbatim from the item> | <Unit / Integration / E2E>: `<test file>` › <test name> |

- One row per AC, keyed by the item's letters (`A`, `A.1`); letter an unlettered item in its own order.
- Sub-ACs get a row only when tested differently from their parent.
- Dropped: `Out of scope: <item>`. Delivered elsewhere: `Delivered in <PR link>`.
- A `—` row for each material behaviour the diff adds that no AC covers (a user-facing state, a flag gate, a permission check).
- Every row has an automated test before the PR opens.
- Republish to the same page when the criteria or tests change.

### Closing and follow-ups

- Closing keywords go on a line of their own at the very end (`Closes #123` on GitHub; `Refs #123` for a slice). A Jira key goes in the PR title or commit body.
- With `closeFully.on` (ship-pr, "Close fully"), add one `**Follow-up:**` line per follow-up ticket above the closing line: the ticket as a link, then what it covers.
- No other related or similar items.

### Dependencies

```markdown
<details>
<summary>Dependencies: <added / removed / upgraded / downgraded></summary>

<per-dependency detail>

</details>
```

A PR from `update-library` embeds that skill's filled template as it stands, checklists and criteria included, and has no criteria page.

Keep a blank line after `<summary>` and before `</details>`. Per dependency:

**New dependency**: a health table, then one-line verdicts:

```markdown
| Package | Version | License | Stars | Last release | Release cadence | Weekly downloads | Open issues | Audit | Size |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |

**Why needed:** <what it does that we can't reasonably do in-house><br>
**Alternatives considered:** <pkg> (<why not>); <in-house> (<why not>)<br>
**Risk:** <bus factor, maintenance, transitive deps, CVEs, licence compatibility>
```

Sources:
- The registry: `npm view <pkg> license time versions repository --json`, `cargo info`, `pip index versions`.
- `gh api repos/<owner>/<repo> --jq '{stars:.stargazers_count, pushed:.pushed_at, issues:.open_issues_count, archived:.archived, license:.license.spdx_id}'`.
- The ecosystem's audit command.
- Bundle size for front-end packages.

Flag copyleft licences (GPL/AGPL/LGPL), archived repos, no release in 12 months, or a single maintainer.

**Upgrade**: from → to, then:

```markdown
| Change | Affects us? | Callsites / evidence |
| --- | --- | --- |

**Migration guide:** <url or None><br>
**Release notes:** <url>
```

"Affects us?" is evidence-based: search the repo, cite `file:line` or say why it doesn't touch us. Deprecations: applied here, or the follow-up item. A PR from `update-library` embeds that skill's filled template here, heading demoted to `###`.

**Removal/downgrade**: one line on why, and confirm nothing still imports it.
