# PR body template

Used for every PR in every repo instead of the repo's own `PULL_REQUEST_TEMPLATE.md`, unless the repo's `CLAUDE.md` says otherwise. Every PR has the same core; its type adds one block. No headings, no Yes/No fields, no checklists.

## Body

````markdown
<why: what happened or what was wanted>

- <change in behaviour that matters to the review; at most three bullets, none for a small PR>
- **Flag `<flag-key>`:** <state in production and staging>

<type block>

<!-- receipts -->

<Closes #123>
````

## Filling rules

- **Write for the reviewer.** Say why and what changed. No account of how the work went, nothing addressed to the author.
- **Sound like a person.** Write it as you would tell a teammate. Two plain sentences beat one packed one. Prefer the literal phrase to the neat one ("compare the lines by eye", not "takes a side-by-side hunt"). Cut balanced contrasts ("A, not B", "which hold a slot, and waits, which do not").
- Use "I" for a judgement call, such as where to look first or why one option was picked.
- **Small PRs are prose.** A `docs`, `chore`, `test` or `ci` PR, or a diff under about 50 changed lines, gets one to three plain sentences: no change bullets, no `Cause` or `Unchanged` line. A Flag line and an upgrade's mandatory migrations still apply.
- No sentence in the why or a bullet is over 25 words.
- No colon or semicolon joins parts of a sentence. Write two sentences. Bold labels, a short label that opens a paragraph line (`Not user-facing:`), a lead-in to a list, code, links and quoted text are fine.
- **The diff covers how.** No file list or code walkthrough.
- Include a line only if it changes the review. Drop it otherwise: no "None", "N/A" or empty label.
- Aim for under 15 visible lines, not counting tables and images.
- State only facts. An assumption the developer accepted is not restated as a risk or a caveat.
- The title and body never mention missing tests or behaviour, unfinished work, unfiled follow-ups, assumptions or manual testing. Those stay local: the chat report (`check.md`).
- Never name a personal tool, skill, agent or review panel. Write the outcome ("covered by `Foo.spec.ts`").
- Strip every `<…>` placeholder before publishing.

### Core

- **Why:** first, unlabelled. Say what happened or what you wanted, in short sentences, as many as it takes.
- **Bullets:** plain words a product manager would follow. Optional. At most three, not counting Flag or an upgrade's mandatory migrations: pick the changes a reviewer needs to know and leave the rest to the diff. Where someone sees a difference, say it in the bullet itself, with no audience label. A refactor, test, tooling or docs PR says which it is.
- **Flag:** `feat` PRs only, and only when the diff adds or reads a flag. Read the state from wherever the repo keeps it. A new flag is "new, off everywhere".
- **Opt-outs:** only where the repo's CI asks for docs, a changelog entry, a demo or a migration guide and the PR owes none. Use the repo's own wording, such as `Not user-facing: <reason>` or `Migration: no action needed`, on a line of its own. The reason says what a reviewer can check.
- **Risk:** a `**Risk:**` line for a migration, a breaking change, a rollback that is more than a revert, or a rejected alternative the reviewer needs.

### Type blocks

| PR type | Block |
| --- | --- |
| `feat` | Receipts |
| `fix` | `**Cause:**` one line, only when the text above doesn't give it |
| `perf` | Receipts |
| `refactor` | `**Unchanged:**` the behaviour that must stay the same, only when the text above doesn't give it |
| dependencies | Dependencies block |
| `docs`, `chore`, `test`, `ci` | none |

A PR that changes visible UI or does performance work carries receipts and one that changes a manifest or lockfile carries the Dependencies block, whatever its type.

### Receipts

- The `<!-- receipts -->` marker, straight after the type block. `overbridge pr receipts` fills it with screenshots, recordings and benchmark tables (`receipts.md`). Never write that block by hand.
- No manifest → omit the marker. The reason goes in the chat summary to the user, not the body.
- Performance targets and verdicts stay in the published table, outside every collapsed block.
- An entry waived without asking (`receipts.md`, Check) gets one `**Not captured:** <what it would show>` line after the marker, or in its place when the marker is omitted. It is the one mention of missing evidence the body carries.

### Closing and follow-ups

- Closing keywords go on a line of their own at the very end (`Closes #123` on GitHub; `Refs #123` for a slice). A Jira key goes in the PR title or commit body.
- With `closeFully.on` (ship-pr, `close-fully.md`), add one `**Follow-up:**` line per follow-up ticket above the closing line: the ticket as a link, then what it covers.
- No other related or similar items.

### Dependencies

```markdown
<details>
<summary>Dependencies: <added / removed / upgraded / downgraded></summary>

<per-dependency detail>

</details>
```

A PR from `update-library` embeds that skill's filled template, checklists and criteria included, without unfiled follow-ups or unfinished work.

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
- `overbridge gh api repos/<owner>/<repo> --jq '{stars:.stargazers_count, pushed:.pushed_at, issues:.open_issues_count, archived:.archived, license:.license.spdx_id}'`.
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