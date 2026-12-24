# Verify before claiming a runtime failure

Read from `persona-structure/SKILL.md` (layering lane) when: a finding you are writing claims a rendering or runtime failure (blank, undefined, unresolved CSS variable).

## Verify before claiming a runtime failure

A layering finding is about *where responsibility lives* and needs no rendering bug. If you claim one anyway ("and therefore it renders blank/undefined/broken"), give evidence. A wrong failure scenario discredits the real architectural point beside it.

- **CSS custom properties: check the base `:root` before claiming one resolves empty.** Theme files often override only a *subset* of tokens. The base `:root` (and the dark-mode selector) declares the full set. A token absent from one theme still resolves from base. Grep both before asserting a var is unset.
- **Utility-framework theme variables may be tree-shaken** and not emitted as usable CSS custom properties (Tailwind `--color-*` vars, for example, only work through a utility class). Before recommending that code depend on a var, verify it actually resolves in the built output.
- Prefer running the check (a browser-mode test reading `getComputedStyle`, a grep across theme and token files) over reasoning about the cascade. State what you ran.
