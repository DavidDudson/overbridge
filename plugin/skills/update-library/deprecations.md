# Deprecations are a judgment call (optional)

- **Small, mechanical, localised** (few callsites, no behaviour change, no design decision): apply it now, in this PR.
- **Large** (many callsites, behaviour change, or needs a design decision): don't balloon this PR. Recommend a **separate tech-debt item** per deprecation cluster in chat. File each the user approves (`overbridge item create --tech-debt`) and link it in the template's Deprecations and Migration plan sections; the PR body never mentions an unfiled one. Do not start them from here while this PR is open unless the user asks. A follow-up that builds on this PR is a stacked layer in this workspace; anything else is its own workspace (`overbridge start <repo> <id>`). For a filed item, leave a `// TODO(1234): migrate off <deprecated API>` at the callsites, with the item's number or tracker key in the brackets; for an unfiled one, add no TODO.
- State the reasoning for each apply-vs-defer decision in the template.
