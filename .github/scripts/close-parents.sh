#!/usr/bin/env bash
set -euo pipefail

repo=$GITHUB_REPOSITORY
owner=${repo%/*}
name=${repo#*/}

open_query='query($owner:String!,$name:String!,$endCursor:String){repository(owner:$owner,name:$name){issues(first:100,after:$endCursor,states:OPEN){pageInfo{hasNextPage endCursor} nodes{number body labels(first:50){nodes{name}} subIssuesSummary{total completed}}}}}'
parent_query='query($owner:String!,$name:String!,$number:Int!){repository(owner:$owner,name:$name){issue(number:$number){parent{number state stateReason repository{nameWithOwner}}}}}'

if [ -n "${REOPENED_ISSUE:-}" ]; then
  child=$REOPENED_ISSUE
  while true; do
    parent=$(gh api graphql -f query="$parent_query" -F owner="$owner" -F name="$name" -F number="$child" |
      jq -r --arg repo "$repo" '.data.repository.issue.parent
        | select(.state == "CLOSED" and .stateReason == "COMPLETED" and .repository.nameWithOwner == $repo)
        | .number')
    [ -n "$parent" ] || break
    gh issue reopen "$parent" --repo "$repo" --comment "Reopened: #$child is open again."
    child=$parent
  done
  exit 0
fi

max_nesting_depth=8
for ((pass = 0; pass < max_nesting_depth; pass++)); do
  ready=$(gh api graphql --paginate -f query="$open_query" -F owner="$owner" -F name="$name" |
    jq -r '.data.repository.issues.nodes[]
      | select(.subIssuesSummary.total > 0 and .subIssuesSummary.completed == .subIssuesSummary.total)
      | select(any(.labels.nodes[]; .name == "keep-open") | not)
      | select((.body // "") | test("(^|\n)\\s*([-*+]|[0-9]+[.)]) \\[ \\]") | not)
      | .number')
  [ -n "$ready" ] || break
  for number in $ready; do
    gh issue close "$number" --repo "$repo" --reason completed --comment "Closed: every sub-issue is closed."
  done
done
