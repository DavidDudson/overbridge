# A terminal demo: real commands against a throwaway skill file. `just demo-tui cli-skills-lint-size`.
kind=tui
description="In a terminal, overbridge skills lint fails a skill whose body is over 25000 bytes and reports its size and the limit."
poster_at_seconds=20

play() {
  pause 3
  run " mkdir -p p/skills/demo"
  run " head -c 26000 /dev/zero | tr '\\0' a > p/skills/demo/SKILL.md; clear"
  pause 2
  run "wc -c p/skills/demo/SKILL.md"
  pause 3
  run "overbridge skills lint p"
  pause 6
}
