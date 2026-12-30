# A terminal demo: `pr-label-rules` labelling a PR from its issue, over a stub gh. `just demo-tui cli-pr-labels`.
kind=tui
description="In a terminal, a pr-label-rules entry matches a bug issue, and overbridge pr adds the triage label to the pull request."
poster_at_seconds=19

play() {
  export OVERBRIDGE_NO_SERVER=1
  "$DEMO_WORK/bin/overbridge" new 12-checkout-button -r webshop >/dev/null 2>&1
  (cd "$OVERBRIDGE_ROOT/12-checkout-button" && "$DEMO_WORK/bin/overbridge" checkout webshop 12-checkout-button) >/dev/null 2>&1
  cat >"$DEMO_WORK/bin/gh" <<'EOF'
#!/bin/sh
case "$*" in
  'pr view 12-checkout-button --json number') echo '{"number":7}' ;;
  'api repos/acme/webshop/issues/12') echo '{"labels":[{"name":"bug"}]}' ;;
  'api user --jq .login') echo me ;;
  'api repos/{owner}/{repo}/pulls/7 --jq {author'*) echo '{"author":"me","state":"open","labels":[]}' ;;
  'api -X POST '*) ;;
  *) exit 1 ;;
esac
EOF
  printf '%s\n' 'defaults: { project-management: { name: github, project: acme/webshop } }' \
    'pr-label-rules:' '  - { labels: [bug], add: [triage] }' >"$OVERBRIDGE_ROOT/config.yml"
  pause 2
  run " clear"
  pause 1
  run 'cat "$OVERBRIDGE_ROOT/config.yml"'
  pause 4
  run "OVERBRIDGE_NO_SERVER=1 overbridge pr --ws 12-checkout-button"
  pause 8
}
