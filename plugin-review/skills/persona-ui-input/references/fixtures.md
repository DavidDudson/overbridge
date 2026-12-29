# persona-ui-input fixtures

Test data for this persona's catalogues. Cite a value, string or file from here as a finding's failing input, or try it in the running app. Strings in the tables and code blocks are byte-exact; some hold invisible characters (non-breaking space, zero-width space, byte order mark, zero-width joiner, right-to-left override). Copy them, never retype them.

Case ids by file: `FM-` [forms.md](forms.md), `IN-` [text-input.md](text-input.md), `DS-` [value-display.md](value-display.md), `NV-` [url-state.md](url-state.md), `UP-` [file-upload.md](file-upload.md). Rule numbers are persona-ui-input's.

## Forms: boundary values and the per-form smoke script

### Boundary values for any bounded number or length

For a field with bounds `min` and `max` (value or length), try all of these. Take the bounds from the zod/yup schema, the OpenAPI spec, and the error copy. Check that all three agree (FM-D13, FM-E1).

| Value | Expect | Catches |
| --- | --- | --- |
| `min - 1` | rejected, with a message naming the bound | missing min, `<` versus `<=` (FM-D14) |
| `min` | accepted | exclusive bound where the copy says inclusive |
| `min + 1` | accepted | |
| `max - 1` | accepted | |
| `max` | accepted | off-by-one, message says one number and the rule enforces another |
| `max + 1` | rejected while typing or on blur, not only at checkout | min/max applied too late (FM-D12) |
| empty, `' '` | required error, not `0` | `v-model.number` empty is `''` (FM-D2), whitespace-only (IN-B1) |
| `0`, `-0`, `-1` | as the domain says | falsy zero (FM-D3), negative zero (FM-D4) |

Other number inputs, from the forms research: `1e3, 1e309, '1,5', '1.5', '1.50', '01', '007', '+5', '--5', '5-', '.5', '5.', 'NaN', 'Infinity', 9007199254740991, 9007199254740993, 0.1+0.2 → 0.30000000000000004, 1.005, '١٢٣' (Arabic-Indic digits), '１２３' (full-width digits), paste '1 000', paste '$100'`.

For lengths, run `max` and `max + 1` twice: once in ASCII and once with emoji (`👨‍👩‍👧‍👦` counts as 11 UTF-16 units). The reason is that `maxlength` and `.length` count UTF-16 code units (IN-C1).

### Per-form smoke script (about five minutes)

1. Open the form untouched. Expect no errors. Tab through: the order is logical and every focus is visible.
2. Press Enter in the first field. Check which action fires (submit, nothing, or something wrong).
3. Submit empty. Focus moves to the summary or the first error, and the errors are specific and announced.
4. For each field: try whitespace-only, max+1 length (with emoji), the boundary values above, `e`/`-0`/`1,5`, and an invalid date (`31/02`).
5. Fix one error without leaving the field. The error clears. Fix a cross-field pair from the other side.
6. Throttle to Slow 3G and double-click Submit. Expect one request. Make the API fail with a 500, then a 422: the button re-enables and the 422 maps to the field.
7. Edit, then press Esc in the dialog, click outside, press Back, click a nav link, and close the tab. Each time, the data survives or the app asks before discarding it.
8. Save, then navigate. Expect no false "unsaved" prompt. Reopen: the form is fresh and has no stale errors.
9. Change a controlling field (type, metro) and check the stale dependent values in the payload.
10. Switch locale (en, de, ja) and timezone (Sydney, LA, Kiritimati). Re-run the number and date steps.

## Text input: strings to paste into text fields

### Strings to paste into every text field a change touches

Paste each one into every text field the diff touches. A row names each invisible character (in brackets or in the last column). A `\uXXXX` stands for that one character: enter the character, not the escape. Copy the rest of the string from this file; never retype it.

| # | Input | What it probes |
| --- | --- | --- |
| T1 | `   ` (three spaces) | whitespace-only passes "required" |
| T2 | `  Acme  ` | trim on save and on compare |
| T3 | `Acme Corp` (NBSP) | NBSP not caught by naive `/ /` or `.split(' ')` |
| T4 | `Acme\u200BCorp` (ZWSP), `\uFEFF` (BOM), `\u200D` (ZWJ) | invisible chars in names, IDs, uniqueness |
| T5 | `line1\nline2` pasted into a single-line input | newline stripped silently or kept by programmatic set |
| T6 | `It’s “quoted”` and `don’t` | smart quotes from macOS/Word |
| T7 | `👍🏽`, `👨‍👩‍👧‍👦`, `🇦🇺` | `length` vs graphemes vs `maxlength`, truncation splits surrogates |
| T8 | `é` as `é` vs `é` | NFC/NFD: duplicates, search misses, length differences |
| T9 | `\u202Egnp.exe` and `abc\u202Edef` | RTL override flips rendering |
| T10 | `مرحبا 123 Port` | bidi mixing in tables, truncation, ellipsis side |
| T11 | `<img src=x onerror=alert(1)>` | `v-html`, markdown, i18n HTML |
| T12 | `{{ 7*7 }}`, `{0}`, `{name}`, `@:foo`, `%s` | vue-i18n / interpolation of user text |
| T13 | `=1+1`, `+1`, `-1`, `@SUM(A1)`, `=HYPERLINK("http://x","click")` | CSV/formula injection on export |
| T14 | `１２３` (full-width), `١٢٣` (Arabic-Indic) | number parsing |
| T15 | `1,000.50`, `1.000,50`, `$1,000`, `1 000` (NBSP or U+202F thousands sep) | number paste |
| T16 | `Ⱥ` (changes length when lowercased), `ß` → `SS`, Turkish `İ` | case folding |
| T17 | `Zalgo: Z̮̞̠͙͔ͅḀ̗̞͈̻̗Ḷ͙͎̯̹̞͓G̻O̭̗̮` | vertical overflow, row height |
| T18 | `null`, `undefined`, `NaN`, `true`, `0`, `-0`, `1e3` | coercion and "falsy" checks |
| T19 | 10,000 characters with no spaces | overflow, wrapping, toasts, ReDoS |
| T20 | `O'Brien`, `Nguyễn`, `X Æ A-12`, single-character name `Q` | name validators |
| T21 | `user+tag@example.com`, `User@Example.COM`, `a@b`, `δοκιμή@παράδειγμα.δοκιμή` | email |
| T22 | `../../etc/passwd`, `CON`, `a/b?c#d` | names reused in URLs/filenames/route params |

## Value display: awkward display values, timezones, and locales

### Awkward display values

```ts
export const nasty = {
  longUnbroken: 'a'.repeat(120),
  longEmail: 'averyveryverylongemailaddress.with.subdomains@customer-enterprise-networks.example.com',
  uuidLike: ['a3f9c2e1-77b0-4c1d-9e8f-000000000001', 'a3f9c2e1-77b0-4c1d-9e8f-000000000002'],
  german: 'Verbindungsbandbreitenänderungsanforderung',
  emoji: '👨‍👩‍👧‍👦 Family Co 🇦🇺',
  combining: 'Zoë',
  rtl: 'שלום (Sydney) 123',
  html: '<img src=x onerror=alert(1)>',
  entity: 'AT&T &amp; Co',
  whitespace: '  leading\nline two\n\n  indented  ',
  zeroWidth: '\u200B',
  empty: ['', ' ', null, undefined],
  numbers: [0, -0, -0.001, 0.1 + 0.2, 1.005, 999, 1000, 1500, 10000, 1e21, 2 ** 53 + 1, NaN],
  dates: ['2026-10-13', '2026-10-13T00:00:00Z', null, 0, 1760313600, '13/10/2026', '2026-04-05T02:30:00'],
  speedsMbps: [1, 50, 500, 999, 1000, 1500, 10000, 100000],
};
```


### Timezones and locales

Run the date and number checks under `TZ=UTC`, `TZ=America/Los_Angeles`, `TZ=Pacific/Kiritimati` (UTC+14), `TZ=Pacific/Auckland`, and `TZ=Australia/Sydney`, and at least once across a DST change. Locales: `en-AU`, `en-US`, `de-DE` (decimal comma, about 30% longer strings), `fr-FR` (narrow no-break space as thousands separator), `ja-JP` (IME input), and a pseudo-locale.

## URL state: the per-list URL, Back and refresh smoke script

### Per-list smoke script: URL, Back and refresh (about five minutes)

Run on any list, table, search or tabbed page a change touches.

1. Apply a filter, type a search term, change sort, go to page 2, and switch tab. Expect the URL to show each piece of state the page claims to keep (NV-A1). Copy the URL.
2. Refresh. Everything comes back, including the search box text (NV-I13). Paste the copied URL into a new tab: same result.
3. Press Back once. It undoes one meaningful step (a filter or a page), not one keystroke of the search (NV-B1). Press Back until you leave the page: count the presses.
4. Change a filter while on page 3. You land on page 1 (NV-J1). Filter to no results: the empty state says "no matches" and offers to clear, not "you have none" (NV-K1). Clear filters: the URL clears too (NV-K2).
5. Edit the URL by hand: `page=-1`, `page=999`, `page=abc`, `sort=zzz`, `flag=false`, a repeated key (`?status=a&status=b`), a single key where an array is expected. Also use a search term with `# & + % / ?` and an emoji. The page sanitises or ignores each one, with no crash and no blank screen (NV-H1 to NV-H7).
6. Open a row, scroll, press Back. You return to the same scroll position, page, and filters (NV-C1). Cmd/Ctrl-click and middle-click a row or link: it opens a new tab (NV-F1).
7. Open a modal or drawer, press Back. It closes rather than leaving the page (NV-G1). Open a detail page in a fresh tab and use the in-app Back button: it goes somewhere sensible, not nowhere (NV-B9).
8. Navigate from record A to record B on the same route (a related link, the breadcrumb). The data and any form switch to B (NV-D1, NV-D2).
9. Switch company or account while on a filtered list. Nothing from the old context stays on screen or in the URL (NV-O5).

## File upload: the upload file set

Before you start, set `LIMIT` to the documented size limit in bytes (for example `LIMIT=$((10*1024*1024))` for 10 MiB, or `LIMIT=$((10*1000*1000))` for 10 MB. Try both if the help text only says "10 MB").

```sh
mkdir -p "${TMPDIR:-/tmp}/upload-fixtures" && cd "${TMPDIR:-/tmp}/upload-fixtures"
LIMIT=$((10*1024*1024))
```

### Size and content

| # | File | Command | Catches |
| --- | --- | --- | --- |
| U1 | `empty.csv`, `empty.pdf` | `touch empty.csv empty.pdf` | UP-A1 |
| U2 | `at-limit.pdf` (exactly the limit) | `mkfile -n $LIMIT at-limit.pdf` | UP-A2 (accepted) |
| U3 | `over-limit.pdf` (limit + 1 byte) | `dd if=/dev/zero of=over-limit.pdf bs=1 count=0 seek=$((LIMIT+1))` | UP-A2 (rejected before upload, readable size in the message) |
| U4 | `huge.pdf` (200 MB, above most proxy limits) | `mkfile -n 200m huge.pdf` | UP-A2 (413 with a non-JSON body), UP-C1 |
| U5 | `big-20mb.pdf` for slow uploads | `mkfile -n 20m big-20mb.pdf` | UP-C1 |
| U6 | `invoice.pdf` that is really a PNG | `curl -so invoice.pdf https://www.w3.org/Graphics/PNG/nurbcup2si.png` (or copy any PNG and rename it) | UP-A3 |
| U7 | `README` (no extension) | `printf 'plain text\n' > README` | UP-A3 (`file.type` is `""`) |
| U8 | `photo.heic` | AirDrop a photo from an iPhone with Camera > Formats > High Efficiency, or `sips -s format heic in.jpg --out photo.heic` (macOS 10.13 or later [uncertain: depends on the installed `sips`]) | UP-A6 |

### Names

| # | File | Command | Catches |
| --- | --- | --- | --- |
| U9 | `SCAN.PDF`, `UPPER.CSV`, `Mixed.Pdf` | `cp at-limit.pdf SCAN.PDF; printf 'a,b\n1,2\n' > UPPER.CSV; cp SCAN.PDF Mixed.Pdf` (make `SCAN.PDF` small with `printf '%%PDF-1.4\n' > SCAN.PDF` if the limit is low) | UP-A4 |
| U10 | `a.pdf.exe` | `printf 'MZ' > a.pdf.exe` | UP-A4 (must be rejected) |
| U11 | `.pdf`, `a.`, `a..pdf` | `printf '%%PDF-1.4\n' > .pdf; cp .pdf a.; cp .pdf a..pdf` | UP-A4 |
| U12 | `报价单 (最终版).pdf` | `cp .pdf '报价单 (最终版).pdf'` | UP-C4 |
| U13 | RTL name `عرض سعر.pdf` | `cp .pdf 'عرض سعر.pdf'` | UP-C4 |
| U14 | emoji name `📄 Doc ✅.pdf` | `cp .pdf '📄 Doc ✅.pdf'` | UP-C4 |
| U15 | 255-byte name | `cp .pdf "$(printf 'a%.0s' {1..251}).pdf"` | UP-C4 (chip truncation, server limit) |
| U16 | `a:b.pdf` | `cp .pdf 'a:b.pdf'` (Finder shows the colon as a slash) | UP-C4 |
| U17 | `-x.pdf` | `cp .pdf ./-x.pdf` | UP-C4 |

### CSV import

| # | File | Command | Catches |
| --- | --- | --- | --- |
| U18 | `bom.csv` (UTF-8 with BOM, as Excel "CSV UTF-8" saves it) | `printf '\xEF\xBB\xBFname,speed\nPort A,1000\n' > bom.csv` | UP-D1 (first header must match `name`) |
| U19 | `semicolon.csv` (de-DE Excel) | `printf 'name;speed;price\nPort A;1000;1.234,56\n' > semicolon.csv` | UP-D1 |
| U20 | `crlf.csv` | `printf 'name,speed\r\nPort A,1000\r\nPort B,10000\r\n' > crlf.csv` | UP-D1 (`\r` left on the last field) |
| U21 | `trailing-blank.csv` | `printf 'name,speed\nPort A,1000\n\n\n' > trailing-blank.csv` | UP-D1 (no "empty row" error) |
| U22 | `quoted.csv` | `printf 'name,notes\n"Acme, Inc","line one\nline two"\n"Quote ""test""",ok\n' > quoted.csv` | UP-D1 (commas, newlines, and doubled quotes inside fields) |
| U23 | `bad-line-37.csv` (header plus rows; line 37 has a bad speed) | `{ echo 'name,speed'; for i in $(seq 2 36); do echo "Port $i,1000"; done; echo 'Port 37,fast'; for i in $(seq 38 50); do echo "Port $i,1000"; done; } > bad-line-37.csv` | UP-D2 (the message must say line 37, column `speed`, value `fast`) |

### Multiple items

| # | Item | How | Catches |
| --- | --- | --- | --- |
| U24 | a folder | `mkdir folder-drop && cp .pdf folder-drop/` then drag `folder-drop` onto the zone | UP-B5 |
| U25 | three files at once | select `SCAN.PDF`, `a..pdf`, and `bom.csv` together in Finder and drag them | UP-B5 |

### Per-upload-surface smoke script (about five minutes)

1. Keyboard only: Tab to the upload control, open the picker with Enter or Space, choose a file, and remove it. Every step works and focus is visible (UP-B6).
2. Screen reader (VoiceOver): the control has a name, and the chosen file name and any error are announced (UP-B6).
3. Pick a file, reopen the picker, and press Cancel. The selection and the UI state are still sensible (UP-B2).
4. Pick U9, remove it, and pick U9 again. The second pick is handled (UP-B1).
5. Drag U12 onto the page header, outside the zone. The page doesn't navigate away (UP-B3). Drag slowly over the zone's icon and text, then out of the window. The highlight doesn't flicker or stick (UP-B4).
6. Upload U1, U3, U6, U7, U10, and U11. Each is rejected or accepted on purpose, with a specific message (UP-A1 to UP-A5).
7. Throttle to Slow 3G, upload U5, and press Cancel. The request is aborted in the network tab and no file is attached on the server (UP-C1).
8. Attach a file, move to another wizard step and back, then reload. The file is still attached or clearly gone, never an empty `{}` in the payload (UP-C2).
9. After a successful upload, the list shows the new file once, without a reload (UP-C3).
10. For CSV import, run U18 to U23 and check the parsed rows and the error messages (UP-D1, UP-D2).
