#!/usr/bin/env bash
# The harness's own delivery Poll must run no hook, or guard.lone-poll could stop a script result.
# Run after a Claude Code upgrade: `just harness-poll-check`. Needs a logged-in claude and util-linux
# `script`, from a folder Claude already trusts, so CI cannot run it.
# Usage: harness-poll.sh run | judge <hook payloads.jsonl> <transcript.jsonl>
# Exit: 0 holds, 1 a hook ran on a harness Poll, 2 the probe showed nothing either way.
set -euo pipefail

judge() {
  local hooks=$1 transcript=$2

  if ! jq -es 'any(.[]; .hook_event_name == "PreToolUse" and .tool_name == "REPL")' "$hooks" >/dev/null 2>&1; then
    echo "inconclusive: the probe hooks saw no REPL call" >&2
    return 2
  fi

  # A Poll of the model's own has an API call id (toolu_); any other one is the harness's.
  if jq -es 'any(.[]; .tool_name == "Poll" and ((.tool_use_id // "") | startswith("toolu_") | not))' "$hooks" >/dev/null; then
    echo "changed: a hook ran on the harness's own Poll; set guard.lone-poll to off" >&2
    return 1
  fi

  if ! jq -es 'any(.[] | .. | objects; (.tool_use_id? // "") | tostring | startswith("poll_"))' "$transcript" >/dev/null 2>&1; then
    echo "inconclusive: the transcript holds no harness Poll (poll_ id)" >&2
    return 2
  fi

  echo "ok: the harness Poll ran no hook"
}

run() {
  local out log settings prompt command transcript
  # A setup failure says nothing about the harness, so it must not exit 1.
  out=$(mktemp -d) || return 2
  log=$out/hooks.jsonl
  settings=$out/settings.json
  # The script outlasts the 30 s after which REPL detaches, so the harness has to Poll for it.
  prompt='Make exactly one REPL call with timeout 60000 whose code is: await sleep(45000); "probe-done" -- then end your turn. Call no other tool. When its result arrives, reply ok.'
  jq -n --arg log "$log" '
    [{type: "command", command: "sh", args: ["-c", "cat >>\"$1\"; echo >>\"$1\"", "sh", $log]}] as $hooks
    | {hooks: {PreToolUse: [{matcher: "Poll|REPL", hooks: $hooks}],
        PostToolUse: [{matcher: "Poll|REPL", hooks: $hooks}], Stop: [{hooks: $hooks}]}}' >"$settings" || return 2
  command=$(printf '%q ' timeout 100 claude --settings "$settings" --permission-mode auto --model sonnet \
    --disallowedTools Bash Edit Write NotebookEdit Agent Task WebSearch Workflow -- "$prompt")

  claude --version || return 2
  # Only an interactive session has Code Mode. The markers of a surrounding session are dropped.
  env -u OVERBRIDGE_NAME -u CLAUDECODE -u CLAUDE_CODE_CHILD_SESSION -u CLAUDE_CODE_SESSION_ID \
    -u CLAUDE_CODE_MESSAGING_SOCKET -u CLAUDE_CODE_MESSAGING_TOKEN -u CLAUDE_CODE_ENTRYPOINT \
    CLAUDE_CODE_EXPERIMENTAL_CODE_MODE=1 TERM=xterm-256color \
    script -qfec "$command" "$out/tty.log" >/dev/null 2>&1 </dev/null || true

  transcript=$(jq -rs 'map(.transcript_path // empty) | last // ""' "$log" 2>/dev/null || true)

  if [[ -z $transcript ]]; then
    echo "inconclusive: no hook ran; see $out/tty.log" >&2
    return 2
  fi

  judge "$log" "$transcript" || {
    local code=$?
    echo "probe files: $out" >&2
    return "$code"
  }
  rm -rf "$out"
}

case ${1:-} in
  run) run ;;
  judge) judge "$2" "$3" ;;
  *)
    echo "usage: harness-poll.sh run | judge <hooks.jsonl> <transcript.jsonl>" >&2
    exit 64
    ;;
esac
