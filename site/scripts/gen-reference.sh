#!/usr/bin/env bash
# Writes the reference pages that come from code into site/content (git-ignored, rebuilt on every `just docs`), so they cannot drift:
#   reference/cli.md            crates/ob-cli/tests/golden/help.txt  (the frozen `overbridge --help`)
#   reference/tools.md          proto/native-tools.json
#   reference/configuration.md  docs/config-sections-reference.md
#   reference/manual.md         docs/manual.md
#   reference/keys.md           crates/ob-life/tests/fixtures/key-owners.json
#   reference/gui-keys.md       crates/ob-gui/tests/fixtures/gui-keys.json
#   reference/skills.md         the front matter of plugin*/skills/*/SKILL.md
#   guides/stats-export.md      docs/stats-export.md
#   changelog.md                the latest GitHub releases
set -euo pipefail
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
out="$root/site/content/docs"
gh="https://github.com/DavidDudson/overbridge/blob/main"
mkdir -p "$out/reference" "$out/guides"

# A source ending in /** is a folder, matched by the same glob in pages.yml.
note() { printf '<div class="callout" role="note"><p>Generated from <a href="%s/%s"><code>%s</code></a>. Edit that file, not this page.</p></div>\n\n' "$gh" "${1%/\*\*}" "${1%/\*\*}"; }
head_of() { # title weight source
  printf '+++\ntitle = "%s"\nweight = %s\n\n[extra]\nsource = "%s"\n+++\n\n' "$1" "$2" "$3"
  note "$3"
}

# CLI: one section per heading of the help text, its lines kept verbatim in a code block.
{
  head_of "CLI" 1 "crates/ob-cli/tests/golden/help.txt"
  awk '
    function close_block() { if (open_block) { print "```\n"; open_block = 0 } }
    NR == 1 { print $0 "\n"; next }
    NR == 2 && $0 == "" { prev_blank = 1; next }
    {
      is_head = ($0 !~ /^ / && $0 != "" && (prev_blank || want_more))
      if (is_head) {
        text = $0
        if (want_more) { rest = rest " " text } else { close_block(); rest = ""; title = text; sub(/ \(.*$/, "", title); r = text; if (index(text, " (") > 0) { r = substr(text, index(text, " (") + 1) } else { r = "" } rest = r; print "## " title "\n" }
        depth = gsub(/\(/, "(", rest) - gsub(/\)/, ")", rest)
        want_more = (depth > 0)
        if (!want_more) { if (rest != "") print rest "\n"; rest = "" }
        prev_blank = 0
        next
      }
      if ($0 == "") { prev_blank = 1; if (open_block) held++; next }
      prev_blank = 0
      if (!open_block) { print "```text"; open_block = 1; held = 0 }
      while (held > 0) { print ""; held-- }
      print $0
    }
    END { close_block() }
  ' "$root/crates/ob-cli/tests/golden/help.txt"
} > "$out/reference/cli.md"

# Tools: one section per native tool.
{
  head_of "Tools" 2 "proto/native-tools.json"
  printf 'Agents call these as `mcp__overbridge__<tool>` instead of running the CLI through a shell. A workspace agent sees the `any` and `workspace` tools, the orchestrator the `any` and `orchestrator` tools.\n\n'
  jq -r '
    def esc: gsub("&"; "&amp;") | gsub("<"; "&lt;") | gsub(">"; "&gt;") | gsub("\\|"; "\\|") | gsub("\n"; " ");
    .tools[] |
    "## `\(.tool)`\n\n" +
    "Replaces `overbridge \(.cli | join(" "))`. Who: \(.scope)." + (if .readOnly then " Read-only." else "" end) + "\n\n" +
    (.description | esc) + "\n\n" +
    (( (.positionals // []) + (.flags // []) ) as $a |
      if ($a | length) == 0 then "No arguments.\n"
      else "| argument | type | required | description |\n|---|---|---|---|\n" +
        ($a | map("| `\(.name)` | \(.type // "string") | \(if .required then "yes" else "no" end) | \((.description // "") | esc) |") | join("\n")) + "\n"
      end)
  ' "$root/proto/native-tools.json"
} > "$out/reference/tools.md"

# Configuration: the generated section reference, minus its title and its pointer line.
{
  head_of "Configuration sections" 3 "docs/config-sections-reference.md"
  tail -n +4 "$root/docs/config-sections-reference.md"
} > "$out/reference/configuration.md"

# Keys: the shared list keys, the leader chord's keys and what each pane uses, from the data the key tests pin.
{
  head_of "Keys" 4 "crates/ob-life/tests/fixtures/key-owners.json"
  jq -r '
    def shown: if . == " " then "space" elif . == "|" then "\\|" else . end;
    def code: "`" + shown + "`";
    def pane($title; $owners):
      "## \($title)\n\n| key | does |\n|---|---|\n" +
      ($owners | to_entries | map(select(.value != "a number key") | "| \(.key | code) | \(.value) |") | join("\n")) + "\n";
    "## Shared list keys\n\nThe lists share these keys. The first key of an action is the one a legend shows.\n\n| keys | action |\n|---|---|\n" +
    (.table | map("| " + (.[1] | map(code) | join(", ")) + " | \(.[0]) |") | join("\n")) + "\n",
    "## Leader chord\n\nPress the leader, `C-Space` by default, then a top panel button key: " + (.press | map(code) | join(" ")) + ". `[keys] leader` in `repos.toml` changes the leader.\n",
    "The tables below list one use per key. A key with two uses, such as `A` in Pull Requests, shows one of them. The number keys are taken in every pane. [Key bindings](@/docs/reference/manual.md#key-bindings) covers adding your own.\n",
    pane("Sidebar"; .owners.sidebar),
    pane("Work tab"; .owners.tickets),
    pane("Pull Requests tab"; .owners.prs)
  ' "$root/crates/ob-life/tests/fixtures/key-owners.json"
} > "$out/reference/keys.md"

# GUI keys: the window's shortcuts sheet, from the data its test pins.
{
  head_of "GUI keys" 7 "crates/ob-gui/tests/fixtures/gui-keys.json"
  printf 'The keys of the [native window](@/docs/guides/gui.md), as its `?` sheet lists them with the default leader, `Ctrl-Space`. `[keys] leader` in `repos.toml` changes it. The Work screen also lists the keys your config binds.\n\n'
  jq -r '
    def code: split(" ") | map("`" + gsub("\\|"; "\\|") + "`") | join(" ");
    .[] |
    "## \(.title)\n\n| key | does |\n|---|---|\n" +
    (.rows | map("| \(.[0] | code) | \(.[1] | gsub("\\|"; "\\|")) |") | join("\n")) + "\n"
  ' "$root/crates/ob-gui/tests/fixtures/gui-keys.json"
} > "$out/reference/gui-keys.md"

# Skills: each plugin's skills, named and described by their front matter.
skill_rows() { # folder plugin-name
  printf '## `%s`\n\n| skill | use |\n|---|---|\n' "$2"
  for f in "$root/$1"/skills/*/SKILL.md; do
    awk -v plugin="$2" '
      /^---$/ { if (++fence == 2) exit; next }
      sub(/^name: */, "") { name = $0 }
      sub(/^description: */, "") {
        if ($0 ~ /^\047.*\047$/) { $0 = substr($0, 2, length($0) - 2); gsub(/\047\047/, "\047") }
        else if ($0 ~ /^".*"$/) { $0 = substr($0, 2, length($0) - 2); gsub(/\\"/, "\"") }
        # Escape HTML outside code spans only: Markdown prints an entity inside one literally.
        n = split($0, part, "`"); text = ""
        for (i = 1; i <= n; i++) {
          if (i % 2) { gsub(/&/, "\\&amp;", part[i]); gsub(/</, "\\&lt;", part[i]); gsub(/>/, "\\&gt;", part[i]) }
          text = text (i > 1 ? "`" : "") part[i]
        }
        gsub(/\|/, "\\|", text)
      }
      END { printf "| `/%s:%s` | %s |\n", plugin, name, text }
    ' "$f"
  done
  printf '\n'
}
{
  head_of "Skills" 6 "plugin/skills/**"
  skill_rows plugin overbridge
  skill_rows plugin-review overbridge-review
} > "$out/reference/skills.md"

# Stats export: the format document, minus its title; the sample file link points at GitHub.
{
  head_of "Stats export" 5 "docs/stats-export.md"
  tail -n +2 "$root/docs/stats-export.md" | sed "s#(stats-export.sample.jsonl)#($gh/docs/stats-export.sample.jsonl)#"
} > "$out/guides/stats-export.md"
# Manual: the long reference (every key, pane and command), links to repo files pointed at GitHub.
{
  head_of "Full manual" 10 "docs/manual.md"
  tail -n +2 "$root/docs/manual.md" | sed -e "s#](stats-export.md)#](@/docs/guides/stats-export.md)#g" -e "s#](\.\./\([A-Za-z.-]*\))#]($gh/\1)#g" -e "s#](config-sections-reference.md#](@/docs/reference/configuration.md#g" -e "s/#root-configyml/#root-config-yml/g"
} > "$out/reference/manual.md"

# Changelog: the latest GitHub releases. Offline or unauthenticated builds get a link instead, so the build never fails on the network.
{
  printf '+++\ntitle = "Changelog"\ntemplate = "page.html"\n+++\n\n'
  if releases=$(gh api --paginate "repos/DavidDudson/overbridge/releases?per_page=100" 2>/dev/null); then
    jq -rs '[add[] | select((.draft or .prerelease) | not)][:30][] | "## \(.tag_name)\n\n*\(.published_at[:10])*\n\n" + ((.body // "") | gsub("\\r"; "") | gsub("\\{\\{"; "{ {") | gsub("\\{%"; "{ %") | gsub("^#+ "; "### ")) + "\n"' <<<"$releases"
  else
    printf 'Release notes are on the [releases page](https://github.com/DavidDudson/overbridge/releases).\n'
  fi
} > "$root/site/content/changelog.md"
echo "gen-reference: ok"
