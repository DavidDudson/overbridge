#!/usr/bin/env bash
# Fails when a theme token pair in sass/_tokens.scss is under WCAG AA: 4.5:1 for text, 3:1 for control borders.
set -euo pipefail
here="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
awk '
function lin(c) { c /= 255; return c <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ^ 2.4 }
function lum(h,  r, g, b) {
  r = strtonum("0x" substr(h, 2, 2)); g = strtonum("0x" substr(h, 4, 2)); b = strtonum("0x" substr(h, 6, 2))
  return 0.2126 * lin(r) + 0.7152 * lin(g) + 0.0722 * lin(b)
}
function ratio(a, b,  x, y) { x = lum(a); y = lum(b); if (x < y) { t = x; x = y; y = t } return (x + 0.05) / (y + 0.05) }
function check(fg, bg, min,  r) {
  r = ratio(v[fg], v[bg]); n++
  if (r < min) { printf "%s: %s on %s is %.2f:1, needs %.1f:1\n", theme, fg, bg, r, min; bad = 1 }
}
function flush() {
  if (theme == "") return
  split("text muted accent cyan alert", fgs, " ")
  split("bg surface raised", bgs, " ")
  for (i in fgs) for (j in bgs) check(fgs[i], bgs[j], 4.5)
  check("accent-ink", "accent", 4.5)
  check("line", "bg", 3); check("line", "raised", 3)
}
/\/\*theme:/ { flush(); match($0, /theme:[a-z-]+/); theme = substr($0, RSTART + 6, RLENGTH - 6); delete v }
/^ *--[a-z-]+: #[0-9a-fA-F]{6};/ { split($0, p, ":"); k = p[1]; gsub(/[ -]*-/, "", k); sub(/^ */, "", p[1]); k = p[1]; sub(/^--/, "", k); h = p[2]; gsub(/[ ;]/, "", h); v[k] = tolower(h) }
END { flush(); if (n == 0) { print "contrast: no tokens found"; exit 1 } exit bad }
' "$here/sass/_tokens.scss"
echo "contrast: ok"
