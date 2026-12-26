---
name: plan
description: 'Plan a change before building it: grill the open decisions, gather designs, example contracts and benchmarks, and present the essence for approval. Use for "plan this", "design this", "grill me", or from loop-item.'
---

# Plan

The reader approves the shape of a change: what it achieves, the core architecture, the pattern it follows and the choices that are hard to undo. Specifics such as file lists and step detail are for the agent that builds it, so keep them out of the way.

A change that touches none of the surfaces in step 3, crosses no module boundary and whose diff you could describe in one sentence needs no plan page and no questions: state it and ask for approval. Follow anything the caller says a plan must cover, such as `loop-item`'s `ext.plan`, from the first question.

## 1. Look first

Read the code the change touches until you can say how it works today and where the pattern you would follow already lives. Never ask what the repo, the item or the conversation already answers. Finding facts is your job; decisions are the user's.

## 2. Grill

Treat the plan as a tree of decisions. Each round, ask every question whose prerequisites are settled, with `AskUserQuestion`:

- The number of questions is the number of open decisions: none, one or twenty. One call holds four, so make as many calls as the round needs. Never pad a round or trim it to a habitual count.
- Put your recommended option first and say what each option costs.
- Ask only what would change what gets built. A question that depends on an open one waits for the next round.
- Cover, where they apply: the user and the goal, what is out of scope, behaviour on empty, error, loading and limit cases, data ownership and lifetime, compatibility and rollout, and how success is measured.
- Stop when no decision is open and nothing is silently assumed.

In an unattended run (`loop.approve: auto`), take your recommended answer and record it under assumptions.

When the change crosses a module or crate boundary, give two approaches and pick one, as a question.

## 3. Gather what the change owes

| The change touches | The plan carries |
| --- | --- |
| anything visual (`ui`) | a design to build from |
| an API (`api`) | an example request and response, errors included |
| a schema or stored data (`db`) | an example schema with sample rows, and the migration path as a decision |
| performance (`perf`) | a baseline measured now and a target |

- **Design.** Use the one the item or the user gave (a mock, a Figma link, a screenshot of the target). With none, make one with Claude Design before asking for approval: the artifact tool's Design type (its `guide`, intent `design`), from the app's own components, showing each new state including empty, loading and error. Approving the plan approves the design. In an unattended run, make it, link it and carry on; the PR body links it too. With no Design type, draw the states as SVG mockups in the scratch folder, set them as `designs[].image` and say they are not Claude Design files.
- **Contracts.** Real values, not type names.
- **Baseline.** At least three runs on a stated data size and build, with a command that can be run again. The same command and setup close the work, and these runs are the `before` in the PR's receipts.

## 4. The page

Publish a page when the change touches a surface above or crosses a module boundary. Write `plan.json` in the scratch folder, with paths relative to it:

```json
{
  "title": "Saved filters",
  "goal": "A user keeps a filter and applies it again in one click.",
  "architecture": "One store owns saved filters. The list reads it, the filter panel writes it.",
  "pattern": "Repository over the existing settings table, as saved searches do.",
  "diagram": "flow.svg",
  "touches": ["ui", "api", "db", "perf"],
  "decisions": [{"question": "Who sees a filter?", "choice": "Its author", "rejected": "The team: needs permissions"}],
  "designs": [{"title": "Filter menu", "url": "https://claude.ai/...", "image": "menu.png"}],
  "contracts": [
    {"kind": "api", "title": "Save a filter", "request": "POST /filters {\"name\": \"Mine\"}", "response": "201 {\"id\": 7}"},
    {"kind": "db", "title": "saved_filter", "schema": "id | owner | name | query\n7 | 12 | Mine | status:open"}
  ],
  "metrics": [{"name": "list load", "unit": "ms", "better": "lower", "setup": "10k rows, release build", "baseline": [930, 902, 911], "target": 500}],
  "steps": ["Add the store", "Wire the panel"],
  "assumptions": [],
  "not_doing": ["Sharing filters"],
  "open_questions": []
}
```

`goal` is at most 200 characters, `architecture` 600, `pattern` 300, and there are at most 8 `steps`. Write them in plain words a teammate who has not read the code can follow. `diagram` is an SVG file, worth it when the flow is easier seen than read.

```text
mcp__overbridge__plan_page {"manifest": "<scratch>/plan.json", "check": true}  # the plan_page tool
mcp__overbridge__plan_page {"manifest": "<scratch>/plan.json"}                 # writes plan.html beside it
```

Fix every gap it reports; never drop a surface from `touches` to pass. Publish `plan.html` with the session's artifact tool, and publish a changed plan to the same artifact. With no artifact tool, put the same sections in the plan text.

Do all of the above before entering plan mode, which is read-only. To revise a rejected plan, leave plan mode, update `plan.json` and the artifact, then enter it and ask again. If you cannot leave it, put the changes in the plan text and say the page is out of date.

## 5. Ask for approval

The plan text leads with the page link, then goal, architecture, pattern and the decisions, each in a few lines. Anything else the caller requires goes below. Do not repeat the page's examples in it.
