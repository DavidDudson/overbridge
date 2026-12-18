#!/usr/bin/env bash
# Builds the fixture root the lifecycle goldens run over: a bare clone of `app` and workspaces w1 (on feat/x) and w2
# (detached, already marked for cleanup), each with a real linked worktree. Usage: world.sh <root> [variant]
# The variant `send` adds the agy workspaces w3 and w4 (iceboxed), which hold no worktree.
set -euo pipefail
root="$1"
export GIT_AUTHOR_NAME=t GIT_AUTHOR_EMAIL=t@t GIT_COMMITTER_NAME=t GIT_COMMITTER_EMAIL=t@t GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_SYSTEM=/dev/null
mkdir -p "$root/.overbridge" "$root/.bare" "$root.src"
git -C "$root.src" init -q -b main
git -C "$root.src" commit -q --allow-empty -m one
git clone -q --bare "$root.src" "$root/.bare/app.git"
printf '[repos.app]\nurl = "%s"\n' "$root.src" > "$root/repos.toml"
mkdir -p "$root/w1" "$root/w2"
git -C "$root/.bare/app.git" worktree add -q -b feat/x "$root/w1/app" main
git -C "$root/.bare/app.git" worktree add -q --detach "$root/w2/app" main
sha="$(git -C "$root/w2/app" rev-parse HEAD)"
cat > "$root/.overbridge/state.json" <<JSON
{
  "version": 1,
  "workspaces": {
    "w1": {
      "created": "2026-01-01T00:00:00.000Z",
      "repos": {
        "app": {
          "branch": "feat/x"
        }
      }
    },
    "w2": {
      "created": "2026-01-02T00:00:00.000Z",
      "repos": {
        "app": {}
      },
      "cleanup": {
        "reason": "old",
        "at": "2026-01-03T00:00:00.000Z",
        "heads": {
          "app": "$sha"
        }
      },
      "agent": "claude"
    }
  }
}
JSON
if [ "${2:-}" = "send" ]; then
  jq '.workspaces.w3 = {created: "2026-01-04T00:00:00.000Z", repos: {app: {}}, agent: "agy"}
    | .workspaces.w4 = {created: "2026-01-05T00:00:00.000Z", repos: {app: {}}, agent: "agy", iceboxed: {since: "2026-01-06T00:00:00.000Z", reason: "frozen"}}' \
    "$root/.overbridge/state.json" > "$root/.overbridge/state.tmp"
  mv "$root/.overbridge/state.tmp" "$root/.overbridge/state.json"
fi
