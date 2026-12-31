#!/usr/bin/env bash
set -euo pipefail

judge() {
  local hooks=$1 transcript=$2

  if ! jq -es 'any(.[]; .hook_event_name == "PreToolUse" and .tool_name == "REPL")' "$hooks" >/dev/null 2>&1; then
    echo "inconclusive: the probe hooks saw no REPL call" >&2
    return 2
  fi

  local status=0
  jq -es 'any(.[]; .tool_name == "Poll" and ((.tool_use_id // "") | startswith("toolu_") | not))' "$hooks" >/dev/null || status=$?
  case $status in
    0)
      echo "changed: a hook ran on the harness's own Poll; set guard.lone-poll to off" >&2
      return 1
      ;;
    1) ;;
    *)
      echo "inconclusive: cannot read the Poll hooks" >&2
      return 2
      ;;
  esac

  if ! jq -es 'any(.[] | .. | objects; (.tool_use_id? // "") | tostring | startswith("poll_"))' "$transcript" >/dev/null 2>&1; then
    echo "inconclusive: the transcript holds no harness Poll (poll_ id)" >&2
    return 2
  fi

  echo "ok: the harness Poll ran no hook"
}

run() {
  local out log settings prompt command transcript
  if [[ $OSTYPE != linux* ]]; then
    echo "inconclusive: the probe needs Linux (util-linux script)" >&2
    return 2
  fi
  out=$(mktemp -d) || return 2
  log=$out/hooks.jsonl
  settings=$out/settings.json
  prompt='Make exactly one REPL call with timeout 60000 whose code is: await sleep(45000); "probe-done" -- then end your turn. Call no other tool. When its result arrives, reply ok.'
  jq -n --arg log "$log" '
    [{type: "command", command: "sh", args: ["-c", "cat >>\"$1\"; echo >>\"$1\"", "sh", $log]}] as $hooks
    | {hooks: {PreToolUse: [{matcher: "Poll|REPL", hooks: $hooks}],
        PostToolUse: [{matcher: "Poll|REPL", hooks: $hooks}], Stop: [{hooks: $hooks}]}}' >"$settings" || return 2
  command=$(printf '%q ' timeout 100 claude --settings "$settings" --permission-mode auto --model sonnet \
    --disallowedTools Bash Edit Write NotebookEdit Agent Task WebSearch Workflow -- "$prompt")

  claude --version || return 2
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
