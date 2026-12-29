# A terminal demo: the numbers audit-ci computes, from stub runs. `just demo-tui cli-audit-ci`.
kind=tui
description="In a terminal, the jq program behind the audit-ci skill turns recorded CI runs into red rate, wall clock, critical path, billed minutes and failure causes."
poster_at_seconds=28

play() {
  cp "$DEMO_ROOT/plugin/skills/audit-ci/ci-stats.jq" .
  cat >runs.json <<'EOF'
[
  {"databaseId":1,"workflowName":"ci","headBranch":"a","headSha":"s1","conclusion":"success","createdAt":"2026-01-01T00:00:00Z"},
  {"databaseId":2,"workflowName":"ci","headBranch":"b","headSha":"s2","conclusion":"failure","createdAt":"2026-01-01T01:00:00Z"}
]
EOF
  cat >jobs.jsonl <<'EOF'
{"id":11,"run_id":1,"run_attempt":1,"name":"lint","conclusion":"success","labels":["ubuntu-latest"],"created_at":"2026-01-01T00:00:00Z","started_at":"2026-01-01T00:01:00Z","completed_at":"2026-01-01T00:02:00Z"}
{"id":12,"run_id":1,"run_attempt":1,"name":"build","conclusion":"success","labels":["macos-14"],"created_at":"2026-01-01T00:02:00Z","started_at":"2026-01-01T00:03:00Z","completed_at":"2026-01-01T00:07:30Z"}
{"id":13,"run_id":1,"run_attempt":1,"name":"docs","conclusion":"skipped","labels":[],"created_at":"2026-01-01T00:00:00Z","started_at":"2026-01-01T00:00:00Z","completed_at":"2026-01-01T00:00:00Z"}
{"id":21,"run_id":2,"run_attempt":1,"name":"test","conclusion":"failure","labels":["ubuntu-latest"],"created_at":"2026-01-01T01:00:00Z","started_at":"2026-01-01T01:00:00Z","completed_at":"2026-01-01T01:03:00Z","steps":[{"name":"cargo test","conclusion":"failure"}]}
{"id":22,"run_id":2,"run_attempt":2,"name":"test","conclusion":"success","labels":["ubuntu-latest"],"created_at":"2026-01-01T01:10:00Z","started_at":"2026-01-01T01:10:00Z","completed_at":"2026-01-01T01:13:00Z"}
EOF
  pause 2
  run "jq -n --slurpfile runs runs.json --slurpfile jobs jobs.jsonl -f ci-stats.jq >stats.json; clear"
  pause 2
  run "jq -c '.workflows[] | {workflow, red_rate, billed_minutes}' stats.json"
  pause 3
  run "jq -c '.workflows[] | {wall, critical_path}' stats.json"
  pause 3
  run "jq -c '.failures[] | {job, step, count, sole, flaky}' stats.json"
  pause 7
}
