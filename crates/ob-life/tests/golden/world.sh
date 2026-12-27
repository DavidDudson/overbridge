#!/usr/bin/env bash
# Builds the fixture root the lifecycle goldens run over: a bare clone of `app` and workspaces w1 (on feat/x) and w2
# (detached, already marked for cleanup), each with a real linked worktree. Usage: world.sh <root> [variant]
# The variants `send`, `go`, `layout*` and `frz*` add the workspaces w3 and w4 (iceboxed), which hold no worktree.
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
case "${2:-}" in send | layout* | go | next* | up* | gui* | rlagents* | frz*) extra=yes ;; *) extra= ;; esac
if [ -n "$extra" ]; then
  jq '.workspaces.w3 = {created: "2026-01-04T00:00:00.000Z", repos: {app: {}}}
    | .workspaces.w4 = {created: "2026-01-05T00:00:00.000Z", repos: {app: {}}, iceboxed: {since: "2026-01-06T00:00:00.000Z", reason: "frozen"}}' \
    "$root/.overbridge/state.json" > "$root/.overbridge/state.tmp"
  mv "$root/.overbridge/state.tmp" "$root/.overbridge/state.json"
fi

# next variants: what the agent hook left for each tab (a far-future "at" never goes stale)
agent() { mkdir -p "$root/.overbridge/agent"; printf '%s\n' "$2" > "$root/.overbridge/agent/$1.json"; }
future=4102444800000
case "${2:-}" in
  nextwaiting) agent w1 "{\"state\":\"done\",\"at\":$future}"; agent w2 "{\"state\":\"waiting\",\"at\":$future}" ;;
  nextdone) agent w1 "{\"state\":\"bg\",\"at\":$future}"; agent w2 "{\"state\":\"done\",\"at\":$future}" ;;
  nextbg) agent w1 "{\"state\":\"bg\",\"at\":$future}"; agent w2 "{\"state\":\"busy\",\"at\":$future}" ;;
  nextlive) agent w1 "{\"state\":\"done\",\"at\":$future,\"bg\":[1]}"; agent w2 "{\"state\":\"done\",\"at\":$future}" ;;
  nextstale) agent w1 '{"state":"waiting","at":1}'; agent w2 '{"state":"busy","at":1}' ;;
  nextproposal)
    mkdir -p "$root/.overbridge/propose"
    printf '%s\n' '{"v":1,"nextId":2,"proposals":[{"id":1,"dir":"/x","file":"CLAUDE.md","kind":"rules","why":"w","diff":"d","applied":false,"status":"pending","rev":1}]}' > "$root/.overbridge/propose/w2.json"
    printf '%s\n' '{"v":1,"nextId":2,"proposals":[{"id":1,"dir":"/x","file":"CLAUDE.md","kind":"rules","why":"w","diff":"d","applied":false,"status":"approved","rev":1}]}' > "$root/.overbridge/propose/w1.json" ;;
  nextnamespunct) for odd in a.b a-b; do agent "$odd" "{\"state\":\"waiting\",\"at\":$future}"; done ;;
  nextnamesties) for odd in 05 5 w01; do agent "$odd" "{\"state\":\"waiting\",\"at\":$future}"; done ;;
  nextice) agent w4 "{\"state\":\"waiting\",\"at\":$future}" ;;
  nextbad) agent w1 'not json'; agent w2 '{"state":"nonsense","at":1}' ;;
  nextroot) agent @root "{\"state\":\"waiting\",\"at\":$future}" ;;
  rlbusy | mdlbusy) agent w1 "{\"state\":\"busy\",\"at\":$future}" ;;
  mdlcfg) printf 'agent-launch:\n  claude:\n    args: ["--model", "opus"]\n' > "$root/config.yml" ;;
  mdlchk) mkdir -p "$root/bin"
    printf '#!/bin/sh\ncase "$2" in bogus) echo "[claude-code:unrecognized_model] {}" >&2; exit 1 ;; esac\necho ok\n' > "$root/bin/claude"
    chmod +x "$root/bin/claude"
    printf 'agent-launch:\n  claude:\n    args: ["--model", "opus"]\n' > "$root/config.yml"
    jq '.workspaces.w1.launch = {env: {}, args: ["--model", "bogus"]}' "$root/.overbridge/state.json" > "$root/.overbridge/state.tmp"; mv "$root/.overbridge/state.tmp" "$root/.overbridge/state.json" ;;
  mdlbadcfg) printf 'agent-launch: 5\n' > "$root/config.yml" ;;
  mdlws) jq '.workspaces.w1.launch = {env: {}, args: ["--model", "haiku"]}' "$root/.overbridge/state.json" > "$root/.overbridge/state.tmp"; mv "$root/.overbridge/state.tmp" "$root/.overbridge/state.json" ;;
esac

# layout variants: the sidebar width, the leader, and a transcript for resume
case "${2:-}" in
  layoutwide) printf '[sidebar]\nwidth = 80\n[keys]\nleader = "alt-x"\n' >> "$root/repos.toml" ;;
  layoutnarrow) printf '[sidebar]\nwidth = 5\n' >> "$root/repos.toml" ;;
  layoutoff) printf '[keys]\nleader = "off"\n' >> "$root/repos.toml" ;;
  layoutbadleader) printf '[keys]\nleader = "ctrl-c"\n' >> "$root/repos.toml" ;;
  layoutresume)
    real="$(cd "$root" && pwd -P)"
    for dir in "$real/w1/app" "$real/w3" "$real"; do
      folder="$real/claude-config/projects/$(printf '%s' "$dir" | sed 's/[^A-Za-z0-9]/-/g')"
      mkdir -p "$folder" && : > "$folder/a.jsonl"
    done ;;
  layoutempty) printf '{"version": 1, "workspaces": {}}\n' > "$root/.overbridge/state.json" ;;
  layoutscalar) { printf 'sidebar = 5\nkeys = 1\n'; cat "$root/repos.toml"; } > "$root/repos.tmp"; mv "$root/repos.tmp" "$root/repos.toml" ;;
  layoutfloat) printf '[sidebar]\nwidth = 80.0\n' >> "$root/repos.toml" ;;
  layoutfraction) printf '[sidebar]\nwidth = 80.5\n' >> "$root/repos.toml" ;;
  layoutstring) printf '[sidebar]\nwidth = "wide"\n' >> "$root/repos.toml" ;;
  layoutrecord) jq '.workspaces.w1 = 5' "$root/.overbridge/state.json" > "$root/.overbridge/state.tmp"; mv "$root/.overbridge/state.tmp" "$root/.overbridge/state.json" ;;
  layoutrepos) jq '.workspaces.w1.repos = "ab" | del(.workspaces.w2.repos) | .workspaces.w3.repos = [7]' "$root/.overbridge/state.json" > "$root/.overbridge/state.tmp"; mv "$root/.overbridge/state.tmp" "$root/.overbridge/state.json" ;;
  layoutnames | nextnames*)
    jq '.workspaces.a_b = .workspaces.w1 | .workspaces["a.b"] = .workspaces.w2 | .workspaces["a-b"] = .workspaces.w2 | .workspaces.w01 = .workspaces.w2 | .workspaces["05"] = .workspaces.w2 | .workspaces["5"] = .workspaces.w2 | .workspaces.W10 = .workspaces.w2 | .workspaces.w2x = .workspaces.w2' \
      "$root/.overbridge/state.json" > "$root/.overbridge/state.tmp"
    mv "$root/.overbridge/state.tmp" "$root/.overbridge/state.json" ;;
esac

# up and gui variants: a tmux that logs its words to tmux.log (a session is alive while tmux.alive exists), a GUI that reports and exits 3
case "${2:-}" in
  up* | gui*)
    mkdir -p "$root/bin" "$root/home" "$root/claude-config"
    cat > "$root/bin/tmux" <<'SH'
#!/bin/sh
here="$(cd "$(dirname "$0")/.." && pwd)"
printf '%s\n' "$*" >> "$here/tmux.log"
if [ "$1" = has-session ] && [ ! -e "$here/tmux.alive" ]; then exit 1; fi
exit 0
SH
    cat > "$root/bin/ob-gui" <<'SH'
#!/bin/sh
echo "gui theme=$OB_GUI_THEME args=$# root=$OB_GUI_ROOT sock=${OB_GUI_SOCKET:+set}" >> "$(dirname "$0")/../gui.log"
exit 3
SH
    chmod +x "$root/bin/tmux" "$root/bin/ob-gui" ;;
esac
case "${2:-}" in
  upfresh | upattach) : > "$root/tmux.alive" ;;
  upleader)
    printf '[keys]\nleader = "alt-x"\n' >> "$root/repos.toml"
    printf 'version: 1\ntmux-conf: extra.conf\n' > "$root/config.yml" ;;
  upinclude) printf 'version: 1\ntmux-conf: ~/tmux.extra\n' > "$root/config.yml" ;;
  upoff) printf '[keys]\nleader = "off"\n' >> "$root/repos.toml" ;;
  upbadleader) printf '[keys]\nleader = "ctrl-c"\n' >> "$root/repos.toml" ;;
  upbadconfig) printf 'version: 1\nagent: nope\n' > "$root/config.yml" ;;
  upwidth) printf '[sidebar]\nwidth = 80\n' >> "$root/repos.toml" ;;
  upempty) printf '{"version": 1, "workspaces": {}}\n' > "$root/.overbridge/state.json" ;;
  upresume)
    real="$(cd "$root" && pwd -P)"
    for dir in "$real/w1/app" "$real/w3" "$real"; do
      folder="$real/claude-config/projects/$(printf '%s' "$dir" | sed 's/[^A-Za-z0-9]/-/g')"
      mkdir -p "$folder" && : > "$folder/a.jsonl"
    done ;;
  upguioff) printf '[gui]\ndefault = true\n' >> "$root/repos.toml" ;;
  upguibad) printf '[gui]\ndefault = "yes"\n' >> "$root/repos.toml" ;;
  guirun) printf '[gui]\nenabled = true\ntheme = "dark.json"\n' >> "$root/repos.toml" ;;
  guimissing) printf '[gui]\nenabled = true\n' >> "$root/repos.toml"; rm -f "$root/bin/ob-gui" ;;
  guibad) printf '[gui]\nenabled = "yes"\n' >> "$root/repos.toml" ;;
  upguirun | upguifresh) printf '[gui]\nenabled = true\ndefault = true\ntheme = "dark.json"\n' >> "$root/repos.toml" ;;
  upguinotheme) printf '[gui]\nenabled = true\ndefault = true\ntheme = ""\n' >> "$root/repos.toml" ;;
esac

# keys variants: the leader in repos.toml and the bindings block of the root config
case "${2:-}" in
  keysleader) printf '[keys]\nleader = "alt-x"\n' >> "$root/repos.toml" ;;
  keysoff) printf '[keys]\nleader = "off"\n' >> "$root/repos.toml" ;;
  keysbadleader) printf '[keys]\nleader = "alt-w"\n' >> "$root/repos.toml" ;;
  keysbindings)
    cat > "$root/config.yml" <<'YAML'
version: 1
bindings:
  sidebar:
    N: { label: note, prompt: Note, run: 'overbridge note "$OVERBRIDGE_INPUT"' }
    j: { label: jump, run: echo hi }
    "1": { label: digit, run: echo one }
  tickets:
    T: { label: ticket sync, send: /ticket-sync, to: '@root' }
    o: { label: opener, run: open }
  prs:
    C: { label: copy link, run: 'printf %s "$OVERBRIDGE_PR_URL" | pbcopy' }
    A: { label: auto, send: /auto }
    w: { label: watching, send: /watch, prompt: Why }
YAML
    ;;
  keysbadbindings)
    printf 'version: 1\nbindings:\n  sidebar:\n    N: { label: note, run: 7 }\n    P: { label: both }\n' > "$root/config.yml" ;;
  keysbadconfig) printf 'version: 1\nnope: 1\n' > "$root/config.yml" ;;
esac

# add variants: two more registered repos (lib is not cloned yet, docs is), the empty workspaces w5, w6 and w7 (admin)
# (the new variants share them)
case "${2:-}" in
  add*|new*|start*)
    for extra in lib docs; do
      git init -q -b main "$root.$extra.src"
      git -C "$root.$extra.src" commit -q --allow-empty -m one
      printf '[repos.%s]\nurl = "%s"\n' "$extra" "$root.$extra.src" >> "$root/repos.toml"
    done
    git clone -q --bare "$root.docs.src" "$root/.bare/docs.git"
    git -C "$root/.bare/docs.git" config remote.origin.fetch '+refs/heads/*:refs/remotes/origin/*'
    git -C "$root/.bare/docs.git" fetch -q origin --prune
    jq '.workspaces.w5 = {created: "2026-01-04T00:00:00.000Z", repos: {}}
      | .workspaces.w6 = {created: "2026-01-05T00:00:00.000Z", repos: {}}
      | .workspaces.w7 = {created: "2026-01-06T00:00:00.000Z", repos: {}, admin: {at: "2026-01-06T00:00:00.000Z"}}' \
      "$root/.overbridge/state.json" > "$root/.overbridge/state.tmp"
    mv "$root/.overbridge/state.tmp" "$root/.overbridge/state.json"
    mkdir -p "$root/home" "$root/claude-config"
    ;;
esac
case "${2:-}" in
  addexists) mkdir -p "$root/w1/docs" ;;
  addleak) mkdir -p "$root/.overbridge/agent"; printf 'app\n' > "$root/.overbridge/agent/w1.shell" ;;
  addhook) printf 'defaults:\n  hooks:\n    post-add:\n      - '"'"'echo "hooked $OVERBRIDGE_NAME $OVERBRIDGE_REPO" >&2'"'"'\n' > "$root/config.yml" ;;
  addhookfail) printf 'defaults:\n  hooks:\n    post-add:\n      - '"'"'echo nope >&2; exit 3'"'"'\n' > "$root/config.yml" ;;
  addcfg) printf 'version: 1\ndefaults:\n  ide: zed\n  agent:\n    approvals: { docs: true }\n' > "$root/config.yml" ;;
  addbadcfg) printf 'version: 1\nnope: 1\n' > "$root/config.yml" ;;
  addshell) printf 'shell: nix develop\n' > "$root/w1/app/overbridge.yml" ;;
  newexists) mkdir -p "$root/w9" ;;
  newbadcfg) printf 'version: 1\nagent: nope\n' > "$root/config.yml" ;;
  newhook) printf 'defaults:\n  hooks:\n    post-add:\n      - '"'"'echo "hooked $OVERBRIDGE_NAME $OVERBRIDGE_REPO" >&2'"'"'\n' > "$root/config.yml" ;;
  newtrust)
    mkdir -p "$root/claude-config"
    printf '{"numStartups":3,"projects":{"/x":{"allowedTools":["a"]}}}\n' > "$root/claude-config/.claude.json" ;;
  newbadtrust) mkdir -p "$root/claude-config"; printf '{ not json' > "$root/claude-config/.claude.json" ;;
  addbadrepo) printf '[repos.lib]\nurl = "%s"\n[repos.nourl]\nbranch = "x"\n' "$root.lib.src" >> "$root/repos.toml" ;;
esac

# checkout variants: app tracks origin (so origin/main and origin/feat/remote exist), a PR head for the fork PR, an empty workspace w5
# (it adds app on its first checkout) and a fake gh that knows PRs 5 (same repo), 6 (a fork) and 7 (the top of a two-layer stack)
case "${2:-}" in
  checkout*)
    git -C "$root.src" branch feat/remote
    git -C "$root.src" update-ref refs/pull/6/head HEAD
    git -C "$root/.bare/app.git" config remote.origin.fetch '+refs/heads/*:refs/remotes/origin/*'
    git -C "$root/.bare/app.git" fetch -q origin --prune
    jq '.workspaces.w5 = {created: "2026-01-04T00:00:00.000Z", repos: {}}' "$root/.overbridge/state.json" > "$root/.overbridge/state.tmp"
    mv "$root/.overbridge/state.tmp" "$root/.overbridge/state.json"
    mkdir -p "$root/home" "$root/bin"
    cat > "$root/bin/gh" <<'GH'
#!/usr/bin/env bash
here="$(cd "$(dirname "$0")" && pwd)"
case "$1 $2" in
  "pr view")
    case "$3" in
      5 | https://github.com/o/r/pull/5) echo '{"number":5,"url":"https://github.com/o/r/pull/5","headRefName":"feat/five","isCrossRepository":false}' ;;
      6) echo '{"number":6,"url":"https://github.com/o/r/pull/6","headRefName":"patch-1","isCrossRepository":true}' ;;
      7) echo '{"number":7,"url":"https://github.com/o/r/pull/7","headRefName":"feat/layer-b","isCrossRepository":false}' ;;
      feat/five) echo '{"number":5}' ;;
      feat/layer-b) echo '{"number":7}' ;;
      *) echo "no pull requests found for branch \"$3\"" >&2; exit 1 ;;
    esac ;;
  "api graphql")
    if [[ " $* " == *" number=7 "* ]]; then
      echo '{"data":{"repository":{"pullRequest":{"stack":{"number":70,"baseRefName":"main","entries":{"nodes":[{"position":2,"pullRequest":{"number":7,"headRefName":"feat/layer-b"}},{"position":1,"pullRequest":{"number":8,"headRefName":"feat/layer-a"}}]}}}}}}'
    else
      echo '{"data":{"repository":{"pullRequest":{"stack":null}}}}'
    fi ;;
  "stack --version") [ -e "$here/no-stack" ] && exit 1; echo "gh-stack 1" ;;
  "stack checkout")
    git symbolic-ref -q HEAD >/dev/null || { echo "finding current branch: git: not on any branch" >&2; exit 1; }
    [ -e "$here/stack-fails" ] && { echo "stack refused" >&2; exit 1; }
    git branch feat/layer-a main
    git switch -q feat/layer-b 2>/dev/null || git switch -q --no-track -c feat/layer-b main
    printf '{"stacks":[{"number":70,"trunk":{"branch":"main"},"branches":[{"branch":"feat/layer-a","pullRequest":{"number":8}},{"branch":"feat/layer-b","pullRequest":{"number":7}}]}]}\n' > "$(git rev-parse --path-format=absolute --git-common-dir)/gh-stack" ;;
  *) echo "fake gh: $*" >&2; exit 2 ;;
esac
GH
    chmod +x "$root/bin/gh"
    ;;
esac
case "${2:-}" in
  checkoutnostack*) : > "$root/bin/no-stack" ;;
  checkoutstackfails*) : > "$root/bin/stack-fails" ;;
  checkoutheld*) jq '.workspaces.w1.repos.app.branch = "feat/layer-a"' "$root/.overbridge/state.json" > "$root/.overbridge/state.tmp"; mv "$root/.overbridge/state.tmp" "$root/.overbridge/state.json" ;;
  checkoutremoving*) jq '.workspaces.w1.removing = {since: "2100-01-01T00:00:00.000Z"}' "$root/.overbridge/state.json" > "$root/.overbridge/state.tmp"; mv "$root/.overbridge/state.tmp" "$root/.overbridge/state.json" ;;
  checkoutcatalog*) printf '{"stacks":[{"number":70,"trunk":{"branch":"main"},"branches":[{"branch":"feat/layer-a","pullRequest":{"number":8}},{"branch":"feat/layer-b","pullRequest":{"number":7}}]}]}\n' > "$root/.bare/app.git/gh-stack" ;;
  checkouthook*) printf 'defaults:\n  hooks:\n    post-checkout:\n      - '"'"'echo "hooked $OVERBRIDGE_NAME $OVERBRIDGE_REPO $OVERBRIDGE_BRANCH pr=$OVERBRIDGE_PR" >&2'"'"'\n' > "$root/config.yml" ;;
esac

# cleanup variants: a fake gh that answers the reads the scan makes from files beside it (pulls-<branch>.json, pull-<n>.json, search.json,
# issue-<n>.state, repo.txt); a read with no file answers as GitHub does for nothing found. w9 (cleanuporphan) is a folder state does not list.
case "${2:-}" in
  cleanup*)
    git -C "$root/.bare/app.git" config remote.origin.fetch '+refs/heads/*:refs/remotes/origin/*'
    git -C "$root/.bare/app.git" fetch -q origin --prune
    mkdir -p "$root/home" "$root/bin"
    cat > "$root/bin/gh" <<'GH'
#!/usr/bin/env bash
here="$(cd "$(dirname "$0")" && pwd)"
[ -e "$here/gh-down" ] && { echo "gh: down" >&2; exit 1; }
case "$1 $2" in
  "api repos/{owner}/{repo}/pulls?head="*)
    branch="${2#*head={owner\}:}"; branch="${branch%%&*}"
    if [ -e "$here/pulls-$branch.json" ]; then cat "$here/pulls-$branch.json"; else echo '[]'; fi ;;
  "api repos/{owner}/{repo}/pulls/"*)
    [ -e "$here/pull-${2##*/}.json" ] && cat "$here/pull-${2##*/}.json" || { echo "gh: Not Found" >&2; exit 1; } ;;
  "api search/issues?"*) if [ -e "$here/search.json" ]; then cat "$here/search.json"; else echo '{"items":[]}'; fi ;;
  "api repos/{owner}/{repo}/commits/"*) echo '[]' ;;
  "issue view")
    [ -e "$here/issue-$3.state" ] && cat "$here/issue-$3.state" || { echo "gh: Not Found" >&2; exit 1; } ;;
  *) echo "fake gh: $*" >&2; exit 2 ;;
esac
GH
    chmod +x "$root/bin/gh"
    ;;
esac
merged='[{"number":5,"state":"closed","merged_at":"2026-01-01T00:00:00Z","head":{"ref":"feat/x"},"html_url":"https://github.com/o/r/pull/5","title":"x"}]'
case "${2:-}" in
  cleanupmerged*) printf '%s\n' "$merged" > "$root/bin/pulls-feat%2Fx.json" ;;
  cleanupleft*)
    head=$(git -C "$root/w1/app" rev-parse HEAD)
    printf '[{"number":5,"state":"closed","merged_at":"2026-01-01T00:00:00Z","head":{"ref":"feat/x","sha":"%s"},"html_url":"https://github.com/o/r/pull/5","title":"x"}]\n' "$head" > "$root/bin/pulls-feat%2Fx.json"
    echo late > "$root/w1/app/late.txt"
    git -C "$root/w1/app" add late.txt
    git -C "$root/w1/app" -c user.name=t -c user.email=t@example.com -c core.hooksPath=/dev/null commit -q -m "left behind"
    git -C "$root/w1/app" update-ref refs/remotes/origin/feat/x HEAD ;;
esac
case "${2:-}" in
  cleanupdirty*) printf '%s\n' "$merged" > "$root/bin/pulls-feat%2Fx.json"; echo hi > "$root/w1/app/dirty.txt" ;;
  cleanupstray*) printf '%s\n' "$merged" > "$root/bin/pulls-feat%2Fx.json"; echo hi > "$root/w1/notes.txt" ;;
  cleanupbusy*) printf '%s\n' "$merged" > "$root/bin/pulls-feat%2Fx.json"; mkdir -p "$root/.overbridge/agent"; echo '{"state":"busy","at":4102444800000}' > "$root/.overbridge/agent/w1.json" ;;
  cleanupopen*) printf '[{"number":6,"state":"open","merged_at":null,"head":{"ref":"feat/x"},"html_url":"https://github.com/o/r/pull/6","title":"x"}]\n' > "$root/bin/pulls-feat%2Fx.json" ;;
  cleanupdown*) : > "$root/bin/gh-down" ;;
  cleanuporphan*)
    mkdir -p "$root/w9/.claude"
    git -C "$root/.bare/app.git" worktree add -q --detach "$root/w9/app" main
    echo hi > "$root/w9/notes.txt" ;;
  cleanupitem*)
    mkdir -p "$root/gh-app-12"
    git -C "$root/.bare/app.git" worktree add -q -b 12-thing "$root/gh-app-12/app" main
    jq '.workspaces["gh-app-12"] = {created: "2026-01-04T00:00:00.000Z", repos: {app: {branch: "12-thing"}}}' "$root/.overbridge/state.json" > "$root/.overbridge/state.tmp"
    mv "$root/.overbridge/state.tmp" "$root/.overbridge/state.json"
    mkdir -p "$root/.bare/app.git/info" && echo overbridge.yml >> "$root/.bare/app.git/info/exclude"
    printf 'project-management:\n  name: github\n  project: o/r\n' > "$root/gh-app-12/app/overbridge.yml"
    printf 'project-management:\n  name: github\n  project: o/r\n' > "$root/w1/app/overbridge.yml"
    case "${2:-}" in
      cleanupitemdone*) echo CLOSED > "$root/bin/issue-12.state" ;;
      *) echo OPEN > "$root/bin/issue-12.state" ;;
    esac ;;
esac

# start variants: app commits an overbridge.yml that names GitHub issues of o/r, tracks origin, and a fake gh answers for issues 5 ("Fix the
# thing"), 6 ("Add more things") and 7 (labelled bug); a fake claude program, and the gh-stack skill the new tab's Claude needs.
# The workspaces w9 (and gh-app-5) are the ones a variant adds.
case "${2:-}" in
  start*)
    printf 'project-management:\n  name: github\n  project: o/r\n' > "$root.src/overbridge.yml"
    git -C "$root.src" add overbridge.yml
    git -C "$root.src" commit -q -m config
    git -C "$root/.bare/app.git" config remote.origin.fetch '+refs/heads/*:refs/remotes/origin/*'
    git -C "$root/.bare/app.git" fetch -q origin --prune
    mkdir -p "$root/bin" "$root/claude-config/skills/gh-stack"
    : > "$root/claude-config/skills/gh-stack/SKILL.md"
    cat > "$root/bin/claude" <<'CLAUDE'
#!/usr/bin/env bash
[ "$1 $2 $3" = "plugin marketplace list" ] && echo '[]'
exit 0
CLAUDE
    cat > "$root/bin/gh" <<'GH'
#!/usr/bin/env bash
here="$(cd "$(dirname "$0")" && pwd)"
case "$1 $2" in
  "issue view")
    case "$3" in
      5) echo "Fix the thing" ;;
      6) echo "Add more things" ;;
      7) echo "Rules item" ;;
      *) echo "could not resolve to an issue" >&2; exit 1 ;;
    esac ;;
  "api repos/o/r/issues/7") echo '{"title":"Rules item","state":"open","labels":[{"name":"bug"}],"parent_issue_url":"https://api.github.com/repos/o/r/issues/70"}' ;;
  "api repos/o/r/issues/70") echo '{"title":"Epic","state":"open","labels":[]}' ;;
  "api repos/o/r/issues/5" | "api repos/o/r/issues/6") echo '{"title":"An item","state":"open","labels":[{"name":"docs"}]}' ;;
  "pr view") echo "no pull requests found for branch \"$3\"" >&2; exit 1 ;;
  "stack --version") [ -e "$here/no-stack" ] && exit 1; echo "gh-stack 1" ;;
  "stack init")
    [ -e "$here/init-fails" ] && { echo "init refused" >&2; exit 1; }
    shift 2
    for branch in "$@"; do git show-ref --verify --quiet "refs/heads/$branch" || git branch "$branch" HEAD; done
    jq -nc '{stacks: [{number: 1, trunk: {branch: "main"}, branches: ($ARGS.positional | map({branch: .}))}]}' --args "$@" > "$(git rev-parse --path-format=absolute --git-common-dir)/gh-stack"
    git switch -q "${@: -1}" ;;
  "stack unstack") rm -f "$(git rev-parse --path-format=absolute --git-common-dir)/gh-stack" ;;
  *) echo "fake gh: $*" >&2; exit 2 ;;
esac
GH
    chmod +x "$root/bin/gh" "$root/bin/claude"
    ;;
esac
# start --many: the children are `ob start <repo> <id> ...`, so `ob` is a stub in bin/ that answers by item id: 5 and 6 start gh-app-5 and gh-app-6,
# 4 prints the words it was given, 8 is refused, 9 fails with noise and exit 3, 7 makes its workspace in state.json and then fails. `ob rm` drops
# a workspace from state.json.
many_world() {
  local real
  real="$(cd "$root" && pwd -P)"
  cat > "$root/bin/ob" <<STUB
#!/usr/bin/env bash
state="$real/.overbridge/state.json"
case "\$1" in
  start)
    case "\$3" in
      5) echo "gh-app-5" ;;
      6) echo "gh-app-6" ;;
      4) echo "args: \$*" ;;
      8) echo "overbridge: 8: not found in github" >&2; exit 1 ;;
      9) echo "noise" >&2; echo "partial" ; echo "overbridge: explosion" >&2; exit 3 ;;
      7)
        jq '.workspaces["gh-app-7"] = {created: "2026-01-07T00:00:00.000Z", repos: {}}' "\$state" > "\$state.tmp"
        mv "\$state.tmp" "\$state"
        echo "overbridge: gh-app-7 died" >&2
        exit 1 ;;
      *) echo "stub: unknown item \$3" >&2; exit 1 ;;
    esac ;;
  rm)
    jq --arg name "\$2" 'del(.workspaces[\$name])' "\$state" > "\$state.tmp"
    mv "\$state.tmp" "\$state"
    echo "removed \$2" >&2 ;;
esac
STUB
  chmod +x "$root/bin/ob"
}
# a worktree of app on a branch off main, for the workspace named: w9 <branch> [claim]
holds() {
  mkdir -p "$root/w9"
  git -C "$root/.bare/app.git" worktree add -q --no-track -b "$1" "$root/w9/app" origin/main
  jq --arg branch "$1" '.workspaces.w9 = {created: "2026-01-07T00:00:00.000Z", repos: {app: {branch: $branch}}}' "$root/.overbridge/state.json" > "$root/.overbridge/state.tmp"
  mv "$root/.overbridge/state.tmp" "$root/.overbridge/state.json"
}
case "${2:-}" in
  startrebind)
    holds task/spike
    printf 'carried\n' > "$root/w9/app/spike.txt"
    git -C "$root/w9/app" add spike.txt
    git -C "$root/w9/app" commit -q -m spike
    printf 'uncommitted\n' > "$root/w9/app/wip.txt" ;;
  startclean) holds feat/clean ;;
  startdirty) holds feat/dirty; printf 'dirty\n' > "$root/w9/app/wip.txt"; git -C "$root/w9/app" add wip.txt ;;
  startheld) holds 5-fix-the-thing ;;
  startconflict)
    holds 5-fix-the-thing
    git -C "$root/w9/app" commit -q --allow-empty -m ahead
    jq '.workspaces.w9.repos.app = {}' "$root/.overbridge/state.json" > "$root/.overbridge/state.tmp"
    mv "$root/.overbridge/state.tmp" "$root/.overbridge/state.json" ;;
  startclaimed)
    jq '.workspaces.w9 = {created: "2026-01-07T00:00:00.000Z", repos: {app: {branch: "task/spike"}}}' "$root/.overbridge/state.json" > "$root/.overbridge/state.tmp"
    mv "$root/.overbridge/state.tmp" "$root/.overbridge/state.json" ;;
  startremoving)
    jq '.workspaces.w9 = {created: "2026-01-07T00:00:00.000Z", removing: {since: "2100-01-01T00:00:00.000Z"}, repos: {app: {branch: "5-fix-the-thing"}}}' "$root/.overbridge/state.json" > "$root/.overbridge/state.tmp"
    mv "$root/.overbridge/state.tmp" "$root/.overbridge/state.json" ;;
  startnamed | startnamedtask)
    topic=item:app:5
    [ "${2:-}" = startnamedtask ] && topic=task:app:gh-app-5
    jq --arg topic "$topic" '.workspaces["gh-app-5"] = {created: "2026-01-07T00:00:00.000Z", repos: {}, topic: $topic}' "$root/.overbridge/state.json" > "$root/.overbridge/state.tmp"
    mv "$root/.overbridge/state.tmp" "$root/.overbridge/state.json" ;;
  startrules) printf 'version: 1\nagent-rules:\n  - agent: claude\n    labels: [bug]\n' > "$root/config.yml" ;;
  startnoskill | startstacknoskill) rm -r "$root/claude-config/skills" ;;
  startstacknogh) : > "$root/bin/no-stack" ;;
  startstackfail) : > "$root/bin/init-fails" ;;
  startstackrules) printf 'version: 1\nagent-rules:\n  - agent: claude\n    labels: [bug]\n' > "$root/config.yml" ;;
  startstackexists)
    jq '.workspaces["gh-app-5-stack"] = {created: "2026-01-07T00:00:00.000Z", repos: {}, topic: "stack:app:5,6"}' "$root/.overbridge/state.json" > "$root/.overbridge/state.tmp"
    mv "$root/.overbridge/state.tmp" "$root/.overbridge/state.json" ;;
  startstacknever)
    printf 'project-management:\n  name: github\n  project: o/r\nbranch:\n  unique: never\n' > "$root.src/overbridge.yml"
    git -C "$root.src" commit -qam never
    git -C "$root/.bare/app.git" fetch -q origin --prune
    git -C "$root/.bare/app.git" branch 5-fix-the-thing origin/main ;;
  startstackmoved)
    holds 6-add-more-things
    jq '.workspaces["gh-app-5-stack-2"] = (.workspaces.w9 + {topic: "stack:app:5,6"}) | del(.workspaces.w9)' "$root/.overbridge/state.json" > "$root/.overbridge/state.tmp"
    mv "$root/.overbridge/state.tmp" "$root/.overbridge/state.json" ;;
  startstackremote)
    git -C "$root.src" branch 6-add-more-things
    git -C "$root/.bare/app.git" fetch -q origin --prune ;;
  startstackheld) holds 5-fix-the-thing ;;
  startstackheldtop) holds 6-add-more-things ;;
  startstackcover)
    holds feat/other
    printf '{"stacks":[{"number":70,"trunk":{"branch":"main"},"branches":[{"branch":"5-fix-the-thing"},{"branch":"feat/other"}]}]}\n' > "$root/.bare/app.git/gh-stack" ;;
  startstackremoving)
    holds 5-fix-the-thing
    jq '.workspaces.w9.removing = {since: "2100-01-01T00:00:00.000Z"}' "$root/.overbridge/state.json" > "$root/.overbridge/state.tmp"
    mv "$root/.overbridge/state.tmp" "$root/.overbridge/state.json" ;;
  startmany*) many_world "${2:-}" ;;
esac

# rm variants: app tracks origin (so the HEAD of w1 and w2 is on a remote branch), the per-workspace files an agent leaves, and
# Claude's trust of the folders. Variants add what each case needs: a dirty or unpushed w1, a locked worktree, the second repo
# lib with the workspace w5, an orphan folder w9, a pre-remove hook.
case "${2:-}" in
  rm*)
    git -C "$root/.bare/app.git" config remote.origin.fetch '+refs/heads/*:refs/remotes/origin/*'
    git -C "$root/.bare/app.git" fetch -q origin --prune
    real="$(cd "$root" && pwd -P)"
    meta="$root/.overbridge"
    mkdir -p "$root/home" "$root/claude-config" "$root/w6" "$meta"/{agent/w1.sub,top,context,phase,progress,sidebars,workspaces,pr-view/w1,tmp/w1/scratch,artifacts/w1,propose}
    printf '{"numStartups":3,"projects":{"/x":{"allowedTools":["a"]},"%s/w1":{"hasTrustDialogAccepted":true},"%s/w1/app":{"hasTrustDialogAccepted":true,"allowedTools":["b"]},"%s/w9":{"hasTrustDialogAccepted":true}}}\n' "$real" "$real" "$real" > "$root/claude-config/.claude.json"
    for file in agent/w1.json agent/w1.launcher.json agent/w1.relaunch.json agent/w1.shell agent/w1.approvals agent/w1.approvals.seen.json agent/w1.turn.json agent/w1.sub/one context/w1.json phase/w1.json progress/w1.json progress/w1.stage.json sidebars/w1 workspaces/w1.settings.json pr-view/w1/a.json tmp/w1/scratch/note artifacts/w1/a.html propose/w1.json agent/w2.json agent/w9.json; do
      # above Linux's pid_max (4194304) and macOS's (99999), so no process has them and nothing can be signalled
      printf '{"pid":2000000000,"child":2000000001}\n' > "$meta/$file"
    done
    agent=null
    case "${2:-}" in rm-agy) agent='"agy"' ;; esac # a record from when overbridge ran agy
    jq --argjson agent "$agent" '.workspaces.w6 = ({created: "2026-01-04T00:00:00.000Z", repos: {}} + if $agent then {agent: $agent} else {} end)' "$meta/state.json" > "$meta/state.tmp"
    mv "$meta/state.tmp" "$meta/state.json"
    ;;
esac
# rmfinish variants: the removal worker over a w1 marked removing; the network is down (a fake gh that fails), so the recheck reads what is cached
case "${2:-}" in
  rmfinish*)
    mkdir -p "$root/bin"
    printf '#!/usr/bin/env bash\necho "gh: down" >&2\nexit 1\n' > "$root/bin/gh"
    chmod +x "$root/bin/gh"
    cause=cleanup
    case "${2:-}" in rmfinishkill*) cause=kill ;; esac
    jq --arg cause "$cause" '.workspaces.w1.removing = {since: "2026-01-05T00:00:00.000Z", cause: $cause}' "$root/.overbridge/state.json" > "$root/.overbridge/state.tmp"
    mv "$root/.overbridge/state.tmp" "$root/.overbridge/state.json"
    printf '{"stage":"ci","at":1900000000000}\n' > "$root/.overbridge/progress/w1.stage.json"
    case "${2:-}" in
      rmfinishclean* | rmfinishlocked*)
        # cleanable with no network: the user closed the session on purpose
        printf '{"state":"end","reason":"prompt_input_exit","at":1700000000000}\n' > "$root/.overbridge/agent/w1.json"
        printf '{"links":[],"at":1700000000000,"title":"feat(ui): add dark mode"}\n' > "$root/.overbridge/top/w1.json" ;;
      rmfinishkill*)
        git -C "$root/w1/app" commit -q --allow-empty -m two
        echo hi > "$root/w1/app/dirty.txt" ;;
      rmfinishreview*)
        jq '.workspaces.w1.review = true' "$root/.overbridge/state.json" > "$root/.overbridge/state.tmp"
        mv "$root/.overbridge/state.tmp" "$root/.overbridge/state.json" ;;
    esac
    case "${2:-}" in rmfinishlocked*) git -C "$root/.bare/app.git" worktree lock "$root/w1/app" ;; esac ;;
esac
case "${2:-}" in
  rm) printf '{"links":[],"at":1700000000000}\n' > "$root/.overbridge/top/w1.json" ;;
  rmdirty*) echo hi > "$root/w1/app/dirty.txt" ;;
  rmunpushed*) git -C "$root/w1/app" commit -q --allow-empty -m two ;;
  rmmerged*)
    git -C "$root/w1/app" commit -q --allow-empty -m two
    printf '{"links":[],"at":1700000000000,"merged":{"app":"%s"},"branches":{"app":"feat/x"}}\n' "$(git -C "$root/w1/app" rev-parse HEAD)" > "$root/.overbridge/top/w1.json" ;;
  rmhook) printf 'defaults:\n  hooks:\n    pre-remove:\n      - '"'"'echo "hooked $OVERBRIDGE_NAME $OVERBRIDGE_REPO $OVERBRIDGE_BRANCH" >&2'"'"'\n' > "$root/config.yml" ;;
  rmhookfail*) printf 'defaults:\n  hooks:\n    pre-remove:\n      - '"'"'echo nope >&2; exit 3'"'"'\n' > "$root/config.yml" ;;
  rmlocked*) git -C "$root/.bare/app.git" worktree lock "$root/w1/app" ;;
  rmmulti*|rmpartial*)
    git init -q -b main "$root.lib.src"
    git -C "$root.lib.src" commit -q --allow-empty -m one
    printf '[repos.lib]\nurl = "%s"\n' "$root.lib.src" >> "$root/repos.toml"
    git clone -q --bare "$root.lib.src" "$root/.bare/lib.git"
    git -C "$root/.bare/lib.git" config remote.origin.fetch '+refs/heads/*:refs/remotes/origin/*'
    git -C "$root/.bare/lib.git" fetch -q origin --prune
    mkdir -p "$root/w5"
    git -C "$root/.bare/app.git" worktree add -q --detach "$root/w5/app" main
    git -C "$root/.bare/lib.git" worktree add -q --detach "$root/w5/lib" main
    jq '.workspaces.w5 = {created: "2026-01-04T00:00:00.000Z", repos: {app: {}, lib: {}}}' "$root/.overbridge/state.json" > "$root/.overbridge/state.tmp"
    mv "$root/.overbridge/state.tmp" "$root/.overbridge/state.json"
    case "${2:-}" in rmpartial*) git -C "$root/.bare/lib.git" worktree lock "$root/w5/lib" ;; esac ;;
  rmorphan*)
    mkdir -p "$root/w9/.claude"
    case "${2:-}" in rmorphanbare*) ;; *) git -C "$root/.bare/app.git" worktree add -q --detach "$root/w9/app" main ;; esac
    case "${2:-}" in
      rmorphandirty*) echo hi > "$root/w9/app/dirty.txt" ;;
      rmorphanstray*) echo hi > "$root/w9/notes.txt" ;;
    esac ;;
esac

# thawdrop variants: w3 is iceboxed with its worktree dropped (so thaw restores it from the bare clone, which tracks origin as `add` expects)
case "${2:-}" in
  thawdrop*)
    git -C "$root/.bare/app.git" config remote.origin.fetch '+refs/heads/*:refs/remotes/origin/*'
    git -C "$root/.bare/app.git" fetch -q origin --prune
    mkdir -p "$root/home"
    case "${2:-}" in
      thawdropclaim) dropped='[{"repo": "app"}]'; claim='{"branch": "feat/y"}' ;;
      thawdropbare) dropped='[{"repo": "app"}]'; claim='{}' ;;
      thawdropempty) dropped='[]'; claim='{}' ;;
      thawdropbad) dropped='[{"repo": "app", "branch": "bad..name"}]'; claim='{}' ;;
      thawdropghost) dropped='[{"repo": "app", "branch": "feat/y"}, {"repo": "nope"}]'; claim='{}' ;;
      *) dropped='[{"repo": "app", "branch": "feat/y"}]'; claim='{"branch": "feat/y", "pr": 9}' ;;
    esac
    jq --argjson dropped "$dropped" --argjson claim "$claim" \
      '.workspaces.w3 = {created: "2026-01-04T00:00:00.000Z", repos: {app: $claim}, iceboxed: {since: "2026-01-06T00:00:00.000Z", reason: "frozen", dropped: $dropped}}' \
      "$root/.overbridge/state.json" > "$root/.overbridge/state.tmp"
    mv "$root/.overbridge/state.tmp" "$root/.overbridge/state.json"
    ;;
esac
case "${2:-}" in
  thawdropexists) mkdir -p "$root/w3/app" ;;
  thawdrophook) printf 'defaults:\n  hooks:\n    post-add:\n      - '"'"'echo "added $OVERBRIDGE_NAME $OVERBRIDGE_REPO" >&2'"'"'\n    post-checkout:\n      - '"'"'echo "checked $OVERBRIDGE_NAME $OVERBRIDGE_REPO $OVERBRIDGE_BRANCH pr=$OVERBRIDGE_PR" >&2'"'"'\n' > "$root/config.yml" ;;
esac

# frz variants (icebox; the frzblk ones are block's): w1 and w2 count as pushed (a remote-tracking ref holds their commit) unless the variant is frzunpushed
case "${2:-}" in
  frz*)
    mkdir -p "$root/home"
    [ "${2:-}" = frzunpushed ] || {
      git -C "$root/w1/app" update-ref refs/remotes/origin/feat/x HEAD
      git -C "$root/w2/app" update-ref refs/remotes/origin/main HEAD
    }
    ;;
esac
# frzcommit <path>...: commit those paths of w1/app and mark the commit pushed
frzcommit() {
  git -C "$root/w1/app" add -f "$@"
  git -C "$root/w1/app" commit -q -m two
  git -C "$root/w1/app" update-ref refs/remotes/origin/feat/x HEAD
}
case "${2:-}" in
  frzremoving) jq '.workspaces.w1.removing = {since: "2100-01-01T00:00:00.000Z"}' "$root/.overbridge/state.json" > "$root/.overbridge/state.tmp"; mv "$root/.overbridge/state.tmp" "$root/.overbridge/state.json" ;;
  frzpr) jq '.workspaces.w1.repos.app.pr = 7' "$root/.overbridge/state.json" > "$root/.overbridge/state.tmp"; mv "$root/.overbridge/state.tmp" "$root/.overbridge/state.json" ;;
  frzdirty) echo loose > "$root/w1/app/loose.txt" ;;
  frzlocked) git -C "$root/.bare/app.git" worktree lock "$root/w1/app" ;;
  frzprune*)
    mkdir -p "$root/.bare/app.git/info" "$root.out" "$root/w1/app/node_modules/pkg"
    printf 'node_modules\ntracked.txt\n' >> "$root/.bare/app.git/info/exclude"
    echo o > "$root.out/out.txt"
    echo x > "$root/w1/app/node_modules/pkg/a.js"
    echo t > "$root/w1/app/tracked.txt"
    echo r > "$root/w1/app/kept.md"
    ln -s "$root.out" "$root/w1/app/ex"
    case "${2:-}" in
      frzprunebad) printf 'icebox:\n  prune:\n    - ../x\n' > "$root/w1/app/overbridge.yml" ;;
      *) printf 'icebox:\n  prune:\n    - node_modules\n    - missing\n    - tracked.txt\n    - kept.md\n    - ex/out.txt\n    - ./target/\n' > "$root/w1/app/overbridge.yml" ;;
    esac
    frzcommit tracked.txt kept.md ex overbridge.yml
    ;;
  frzbadcfg)
    printf 'nope: 1\n' > "$root/w1/app/overbridge.yml"
    frzcommit overbridge.yml
    ;;
  frzapp)
    # web is running (port 4100) and has a stop command, job runs on a feature branch only, idle never started, and a browser panel runs too
    mkdir -p "$root/w1/.overbridge/apps/app"
    printf 'apps:\n  - id: web\n    start: sleep 60\n    ports: [4100]\n    stop: echo "stop {port}" >> %s/stop.log\n  - id: job\n    start: sleep 61\n    when: feature-branch\n    stop: echo "stop job" >> %s/stop.log\n  - id: idle\n    start: sleep 62\n    stop: echo "stop idle" >> %s/stop.log\n' "$root" "$root" "$root" > "$root/w1/app/overbridge.yml"
    frzcommit overbridge.yml
    for id in web job @browser; do
      # job control puts the job in its own group before `&` returns; a stop that runs before the group exists misses it
      set -m
      sleep 60 > /dev/null 2>&1 &
      set +m
      printf '{"pid": %s, "port": 4100, "startedAtMs": 1}\n' "$!" > "$root/w1/.overbridge/apps/app/$id.json"
    done
    ;;
esac

# frzblk variants (block): the frz world with one thing changed. blkjq <jq program> edits state.json.
blkjq() {
  jq "$1" "$root/.overbridge/state.json" > "$root/.overbridge/state.tmp"
  mv "$root/.overbridge/state.tmp" "$root/.overbridge/state.json"
}
case "${2:-}" in
  frzblkpr) blkjq '.workspaces.w1.repos.app.pr = 7' ;;
  frzblktwo) blkjq '.workspaces.w1.repos.docs = {branch: "feat/d"}' ;;
  frzblkbare) blkjq '.workspaces.w1.repos.app = {}' ;;
  frzblkoddvalues) blkjq '.workspaces.w1.repos.app = {branch: 5, pr: "7"}' ;;
  frzblknoclaim) blkjq '.workspaces.w1.repos.app = "x"' ;;
  frzblkcycle) blkjq '.workspaces.w1.iceboxed = {since: "2026-01-06T00:00:00.000Z", reason: "blocked", blocked: {on: {ws: "w2"}}}' ;;
  frzblkchain) blkjq '.workspaces.w1.iceboxed = {since: "2026-01-06T00:00:00.000Z", reason: "blocked", blocked: {on: {ws: "w3"}}} | .workspaces.w3.iceboxed = {since: "2026-01-06T00:00:00.000Z", reason: "blocked", blocked: {on: {ws: "w2"}}}' ;;
  frzblkprwait) blkjq '.workspaces.w1.iceboxed = {since: "2026-01-06T00:00:00.000Z", reason: "blocked", blocked: {onPr: {slug: "o/r", pr: 3}}}' ;;
  frzblkremoving) blkjq '.workspaces.w1.removing = {since: "2100-01-01T00:00:00.000Z"}' ;;
  frzblkroot) blkjq '.workspaces["@root"] = {created: "2026-01-07T00:00:00.000Z", repos: {}}' ;;
  frzblknullice) blkjq '.workspaces.w2.iceboxed = null' ;;
  frzblkblocked) blkjq '.workspaces.w2.iceboxed = {since: "2026-01-06T00:00:00.000Z", reason: "blocked", blocked: {on: {ws: "w1"}}}' ;;
  frzblkdirty) echo loose > "$root/w2/app/loose.txt" ;;
esac

# frzblkgh variants (block --on-pr): a fake gh that answers the one items read with bin/reply.json; the suffix picks the PR 4 it describes
blkreply() { # state mergeable checks head
  cat > "$root/bin/reply.json" <<REPLY
{"data":{"repository":{"i4":{"__typename":"PullRequest","number":4,"title":"t","state":"$1","url":"https://github.com/acme/app/pull/4","closedAt":null,"mergedAt":null,"updatedAt":"2026-01-01T00:00:00Z","body":"","isDraft":false,"headRefName":"feat/o","baseRefName":"main","headRefOid":"$4","mergeable":"$2","mergeStateStatus":"CLEAN","reviewDecision":null,"author":{"login":"a"},"repository":{"nameWithOwner":"acme/app"},"labels":{"nodes":[]},"closingIssuesReferences":{"nodes":[]},"reviewThreads":{"nodes":[]},"commits":{"nodes":[{"commit":{"statusCheckRollup":{"state":"$3"}}}]}}}}}
REPLY
}
case "${2:-}" in
  frzblkgh*)
    mkdir -p "$root/bin"
    cat > "$root/bin/gh" <<'GH'
#!/usr/bin/env bash
here="$(cd "$(dirname "$0")" && pwd)"
[ -e "$here/gh-down" ] && { echo "gh: down" >&2; exit 1; }
case "$1 $2" in
  "api graphql") cat "$here/reply.json" ;;
  *) echo "fake gh: $*" >&2; exit 2 ;;
esac
GH
    chmod +x "$root/bin/gh"
    case "${2:-}" in
      frzblkghfail) blkreply OPEN MERGEABLE FAILURE abc123 ;;
      frzblkghconf) blkreply OPEN CONFLICTING SUCCESS def456 ;;
      frzblkghboth) blkreply OPEN CONFLICTING ERROR 789aaa ;;
      frzblkghmerged) blkreply MERGED UNKNOWN SUCCESS abc123 ;;
      frzblkghclosed) blkreply CLOSED UNKNOWN NONE abc123 ;;
      frzblkghmissing) printf '%s\n' '{"data":{"repository":{"i4":null}},"errors":[{"type":"NOT_FOUND","path":["repository","i4"],"message":"Could not resolve"}]}' > "$root/bin/reply.json" ;;
      frzblkghdown) : > "$root/bin/gh-down" ;;
      frzblkghbad) echo 'not json' > "$root/bin/reply.json" ;;
      *) blkreply OPEN MERGEABLE SUCCESS abc123 ;;
    esac
    case "${2:-}" in
      frzblkghnowatch) printf 'watch:\n  enabled: false\n' > "$root/config.yml" ;;
      frzblkghbadcfg) printf 'watch: 5\n' > "$root/config.yml" ;;
      frzblkghremoving) blkjq '.workspaces.w2.removing = {since: "2100-01-01T00:00:00.000Z"}' ;;
    esac ;;
esac
