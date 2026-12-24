# Phases 2 and 3: research and build the template

## Phase 2: Research (changelog, breaking changes, deprecations, links)

Sources, in order of preference:

1. **Context7 MCP**, if installed (`resolve-library-id` → `query-docs`), for current library docs and migration guidance.
2. The library's **changelog and releases**: GitHub releases, the registry, the repo's `CHANGELOG.md`. Cover **every** release between from and to.
3. **WebSearch / WebFetch** for the official **blog announcement(s)** and **migration guide(s)** for each major crossed.

Extract:

- **Changelog**: notable changes between the two versions (features, fixes, breaking, deprecations). Group by version.
- **Breaking changes**: each one, and whether it **affects us**. Decide this by searching the repo for the affected API or pattern (the Explore agent with `model: "sonnet"`, or `rg`). A breaking change we don't touch is "No"; one we do is "Yes" with the callsites.
- **Deprecations**: anything newly deprecated (still works, scheduled for removal).
- **Links**: blog announcement URL(s) and migration-guide URL(s). Always include them when they exist.

## Phase 3: Build the template

Fill in `TEMPLATE.md` (this skill's folder) with the Phase 1 and 2 findings. Use it verbatim as both:

- the **item body** passed to `loop-item --tech-debt`, and
- the **PR body's** dependency block passed to `ship-pr`.

Required sections (all present, even if a section is "None"):

- **Version**: `from` → `to`.
- **Changelog**: grouped list of changes between the versions.
- **Breaking changes**: a table: `Change | Affects us? | Notes / callsites`.
- **Deprecations**: highlighted list; for each, the recommended action (apply now or defer to a follow-up item).
- **Links**: blog announcements and migration guides.
- **Migration plan**: the mandatory breaking-change code changes, and the deprecation decisions (see Phase 5).
- **Acceptance criteria**: lettered (`**A.**`, `**B.**`), stable ids the PR's checklist keys off.
