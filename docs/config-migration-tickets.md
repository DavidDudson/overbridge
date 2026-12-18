# Config migration tickets (proposed)

Proposed breakdown for moving the remaining crates onto per-crate sections. **Nothing here is filed**: these are drafts for the user to approve before any issue is created. Design: [decisions/config-per-crate.md](decisions/config-per-crate.md). How to add a section: [config-sections.md](config-sections.md). Per-crate counts: [config-inventory.md](config-inventory.md).

## What is done

- Foundation: `ob-section` contract, `Duration`/`ByteSize` in `ob-units`, the registry in `ob-config` (layers, provenance, validation, env overrides), `config show --sources`, `config check`, `config schema`, and the generated schema, example and reference with drift tests.
- `checkq:` section exists with every default pinned to its old constant. **No consumer reads it yet.**

## Every ticket has the same acceptance

1. `<Crate>Section` with a literal default per old constant; a test that pins each default to the constant it replaces.
2. Consumers read the section (injected, never a global); the old constant is deleted once nothing else uses it.
3. `SECTION_NAMES` and `ob::sections::all()` list it; `OB_CONFIG_BLESS=1 cargo test -p ob` regenerates the schema, example, reference and `config show` golden.
4. A wave-2 crate with a legacy block of the same name (`watch`, `guard`, `request`, `logs`, `timeouts`) also removes the hand parser in Rust and TS and keeps the corpus green.
5. Reload class stated (`Hot` or `Restart`); arch ceilings raised only with a reason in the PR.

## Tickets

| # | Title | Crates | Notes | Size |
|---|---|---|---|---|
| 1 | Wire the `checkq:` section into the check queue | ob-checkq, ob-check | Thread the section through `pass`, `run`, `gate`, `estimate`, `watch`, `scope`; keep the TS reader on the same key until ported | M |
| 2 | Add the `obd:` section with hot reload | obd | Reload `Hot` sections on SIGHUP or config mtime change; restart-only keys listed in the reference | L |
| 3 | Add the `hook:` section for nudges and windows | ob-hook | Read-nudge window, REPL chain threshold, prompt-log keep size; hook path stays free of new heavy imports (D10) | M |
| 4 | Adopt `watch:` into a section | ob-watch, ob-config, TS | Replace the hand parser; corpus parity | M |
| 5 | Adopt `guard:` into a section | ob-guard, ob-config, TS | Root-only scope; the loosening keys stay root-only | M |
| 6 | Add the `gh:` section | ob-gh | Cache sizes, log tail and kept lines, rate gate; largest crate in the inventory | L |
| 7 | Add the `history:`, `diff:`, `turn:`, `ws:` sections | ob-history, ob-diff, ob-turn, ob-ws | One PR each; independent | S each |
| 8 | Add the `check:` and `request-cmd:` sections | ob-check, ob-request-cmd | After ticket 1 | S each |
| 9 | Wave 3: `work:`, `cli:`, `life:`, `config:`, `shellview:`, `sweep:` and the small rest | see the table in the decision record | Batch by owner of the code, not by size | M total |
| 10 | Workspace config layer | ob-config | Reserved in D4; needs a trust review before it is built | M |

Wave 4 crates (two knobs or fewer) are left until a user asks for one.

## For stack-* workspaces

Do not add a constant that a user could plausibly tune. Add a field to your crate's section instead (or open the crate's section if it has none) and follow [config-sections.md](config-sections.md). Do not reintroduce legacy names or `WS_*` variables: env overrides are `OVERBRIDGE_<SECTION>_<KEY>` only.
