# A terminal demo: the audits and the report audit-everything asks for, read from the skill. `just demo-tui cli-audit-everything`.
kind=tui
description="In a terminal, the audit-everything skill lists the eight audits it runs and the sections of the one report it gives. No audit runs."
poster_at_seconds=8

play() {
  cp "$DEMO_ROOT/plugin/skills/audit-everything/SKILL.md" .
  pause 2
  run "clear; sed -n '/^| Audit /,/^\$/p' SKILL.md"
  pause 7
  run "clear; sed -n '/^## 3. Report/,/^Publish/p' SKILL.md | fold -sw 90"
  pause 9
}
