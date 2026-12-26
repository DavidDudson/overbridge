#!/usr/bin/env bash
set -euo pipefail

repo=$GITHUB_REPOSITORY
owner=${repo%/*}
name=${repo#*/}

open_query='query($owner:String!,$name:String!,$endCursor:String){repository(owner:$owner,name:$name){issues(first:100,after:$endCursor,states:OPEN){pageInfo{hasNextPage endCursor} nodes{number body subIssuesSummary{total completed}}}}}'
parent_query='query($owner:String!,$name:String!,$number:Int!){repository(owner:$owner,name:$name){issue(number:$number){parent{number state stateReason}}}}'

if [ -n "${REOPENED:-}" ]; then
  child=$REOPENED
  while true; do
    parent=$(gh api graphql -f query="$parent_query" -F owner="$owner" -F name="$name" -F number="$child" |
      jq -r '.data.repository.issue.parent | select(.state == "CLOSED" and .stateReason == "COMPLETED") | .number')
    [ -n "$parent" ] || break
    gh issue reopen "$parent" --repo "$repo" --comment "Reopened: #$child is open again."
    child=$parent
  done
  exit 0
fi

for _ in 1 2 3 4 5 6 7 8; do
  ready=$(gh api graphql --paginate -f query="$open_query" -F owner="$owner" -F name="$name" |
    jq -r '.data.repository.issues.nodes[]
      | select(.subIssuesSummary.total > 0 and .subIssuesSummary.completed == .subIssuesSummary.total)
      | select((.body // "") | test("(^|\n)\\s*[-*] \\[ \\]") | not)
      | .number')
  [ -n "$ready" ] || break
  for number in $ready; do
    gh issue close "$number" --repo "$repo" --reason completed --comment "Closed: every sub-issue is closed."
  done
done
