# Deprecations are a judgment call (optional)

4. **Deprecations are a judgment call (optional):**
   - **Small, mechanical, localised** (few callsites, no behaviour change, no design decision): apply it now, in this PR.
   - **Large** (many callsites, behaviour change, or needs a design decision): **do not** balloon this PR. Recommend a **separate tech-debt item** per deprecation cluster in chat. File each the user approves (`overbridge item create --tech-debt`) and link it in the template's Deprecations and Migration plan sections; the PR body never mentions an unfiled one. Do not start them from here while this PR is open unless the user asks: a follow-up that builds on this PR is a stacked layer in this workspace, anything else is its own workspace (`overbridge start <repo> <id>`). Leave a `// TODO(<item link>): migrate off <deprecated API>` at the callsites, naming the follow-up item.
   - State the reasoning for each apply-vs-defer decision in the template.
