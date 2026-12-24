# persona-structure diff signals

One line per diff-visible case this persona owns. After applying your numbered rules, check every changed hunk against these lines. Report a match only when you can name the changed line, the input or steps that break it, and the wrong result. Otherwise, drop it. Lines marked `(code quality N)` are already covered by that rule.

## Falsy-but-valid values

- `||` defaults on numbers, `v-if="num"`, or `filter(Boolean)` on a numeric array. This drops a real 0 → Use `??`, `!= null`, or `Number.isFinite(x)` [default: change-requested] (code quality 10)
- `|| '-'` on a numeric field, `v-if="x.price"`, `v-show="total"`, `if (!price)` or `filter(Boolean)` where 0 is a real value → Use `??`, `x != null` or `Number.isFinite` [default: nit] (code quality 10)

## Dates and time

- Millisecond arithmetic for days such as `+ 86400000`, or `setHours` across a DST change → Calendar arithmetic with the repo's date library (`add({ days: 1 })`, `addDays`) [default: change-requested]

## Lifecycle

- `addEventListener` in mount or a watcher with no removal on unmount/scope dispose. Uncleared `setInterval` → Use an auto-cleaning listener helper, or remove on dispose [default: nit] (code quality 9)

## Formatting

- New inline formatting of speed, money, or another unit in a template or computed. This applies where a shared `format*` helper already exists → Reuse the shared formatter [default: nit] (code quality 11)
