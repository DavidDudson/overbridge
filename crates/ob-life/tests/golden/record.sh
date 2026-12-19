#!/usr/bin/env bash
# Records the goldens in this folder from the TypeScript CLI (run it from the repo root, at a commit that still has it):
#   [ONLY=<case prefix>] crates/ob-life/tests/golden/record.sh [ts-cli-command...]   default: bun src/cli.ts
# ONLY records just the cases whose name starts with it (a command whose TypeScript is gone keeps its recorded goldens).
# Each case runs over a fresh world.sh root; the golden is the exit code, stderr and state.json, with the root, commit ids and
# ISO times replaced by @ROOT@, <sha> and <at>. What a case prints on stdout follows an "--- out" line, when it prints any.
# The world variant is the case name up to its first "-"; tmux is pointed at a session that does not exist, and the run is outside tmux.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
repo="$PWD"
cli=("$@")
[ "$#" -eq 0 ] && cli=(bun "$repo/src/cli.ts")
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
grep -v '^#' "$here/cases.txt" | while IFS='|' read -r name bound args; do
  name="$(echo "$name" | xargs)"; bound="$(echo "$bound" | xargs)"
  case "$name" in "${ONLY:-}"*) ;; *) continue ;; esac
  root="$work/$name"
  "$here/world.sh" "$root" "${name%%-*}"
  root="$(cd "$root" && pwd -P)"
  eval "set -- $args"
  [ "$bound" = "-" ] && bound=""
  # the newtab cases run inside a tmux whose session is gone, so the tab fails to open; the others run outside tmux
  case "$name" in newtab* | upinside*) tmux=/tmp/ob-golden,1,0 ;; *) tmux= ;; esac
  # the claudecode cases run as an agent's shell does, and the refusals made to an agent do not depend on whether stdin is a terminal;
  # the others run as a user's, whatever shell records them
  case "$name" in *-claudecode-*|*-for-the-user) agent=1 ;; *) agent= ;; esac
  set +e
  err="$(cd "$root" && OVERBRIDGE_ROOT="$root" OVERBRIDGE_NAME="$bound" OVERBRIDGE_SESSION=ob-golden-none OVERBRIDGE_SELF=ob TMUX="$tmux" CLAUDECODE="$agent" OVERBRIDGE_NO_SERVER=1 PATH="$root/bin:$PATH" CLAUDE_CONFIG_DIR="$root/claude-config" OVERBRIDGE_AGY_SETTINGS="$root/agy-settings.json" HOME="$root/home" XDG_CACHE_HOME="$root/cache" OVERBRIDGE_HOOK_BIN=/opt/ob-hook "${cli[@]}" "$@" 2>&1 >"$work/out")"
  code=$?
  set -e
  {
    echo "exit $code"
    echo "$err"
    [ -s "$work/out" ] && { echo "--- out"; cat "$work/out"; }
    echo "--- state"
    cat "$root/.overbridge/state.json"
    # the add, new, start and thawdrop cases also keep the files the scaffold writes, in this order
    case "$name" in add*|new*|start*|thawdrop*)
      for file in $(cd "$root" && LC_ALL=C ls -d */CLAUDE.md */AGENTS.md */.claude/settings.json */.agents/hooks.json .overbridge/workspaces/*.settings.json .overbridge/agent/*.zero-comments 2>/dev/null); do
        echo "--- file $file"
        cat "$root/$file"
      done ;;
    esac
    # the up cases also keep which files its scaffolds wrote (their text is pinned by the add cases), the tmux files it wrote and what the tmux stub heard
    case "$name" in up* | gui*)
      echo "--- scaffolded"
      (cd "$root" && LC_ALL=C ls -d */CLAUDE.md */AGENTS.md */.claude/settings.json */.agents/hooks.json .overbridge/workspaces/*.settings.json .overbridge/agent/*.zero-comments 2>/dev/null) || true ;;
    esac
    case "$name" in up* | gui*)
      files=".overbridge/launch.log tmux.log gui.log"
      # the script is pinned whole by the layout cases, so only a few up cases keep it; the server config only where the leader or include moves it
      case "$name" in up-* | upresume* | upwidth*) files=".overbridge/layout.tmux $files" ;; esac
      case "$name" in up-* | upleader* | upinclude* | upoff* | upbadleader*) files=".overbridge/tmux.conf $files" ;; esac
      for file in $files; do
        if [ -f "$root/$file" ]; then echo "--- file $file"; cat "$root/$file"; fi
      done ;;
    esac
    # the rm cases keep what is left on disk, the trust files and the worktrees the bare clones still register
    case "$name" in rm*)
      echo "--- files"
      (cd "$root" && find . -path ./.bare -prune -o -path ./cache -prune -o -name state.lock -prune -o -print | LC_ALL=C sort)
      for file in claude-config/.claude.json agy-settings.json; do
        if [ -f "$root/$file" ]; then echo "--- file $file"; cat "$root/$file"; fi
      done
      for repo in app lib; do
        if [ -d "$root/.bare/$repo.git" ]; then
          echo "--- worktrees $repo"
          git -C "$root/.bare/$repo.git" worktree list --porcelain | { grep '^worktree ' || true; } | LC_ALL=C sort
        fi
      done ;;
    esac
    # the new cases also keep the trust files, after the scaffold
    case "$name" in new*|start*)
      for file in claude-config/.claude.json agy-settings.json; do
        if [ -f "$root/$file" ]; then echo "--- file $file"; cat "$root/$file"; fi
      done ;;
    esac
    # the frz cases keep what the freeze left in each workspace folder: the file names, the handoffs and the stop log
    case "$name" in frz*)
      echo "--- files"
      (cd "$root" && LC_ALL=C find . -path './w*/.overbridge/*' -type f | sed 's#^\./##' | sort)
      for file in $(cd "$root" && LC_ALL=C ls w*/.overbridge/handoffs/*.md stop.log 2>/dev/null); do
        echo "--- file $file"
        cat "$root/$file"
      done ;;
    esac
  } | sed -e "s#$root#@ROOT@#g" -e "s#$repo#@PKG@#g" -E -e 's/pid=[0-9]+ ppid=[0-9]+/pid=<pid> ppid=<ppid>/' -e 's/[0-9a-f]{40}/<sha>/g' -e 's/[0-9]{8}-[0-9]{4}-icebox/<stamp>-icebox/g' -e 's/\| [0-9a-f]{7} \|/| <short> |/g' -e 's/20[0-9]{2}-[0-9]{2}-[0-9]{2}T[0-9:.]+Z/<at>/g' -e 's/"atMs": [0-9]+/"atMs": <at>/g' > "$here/$name.txt"
done
