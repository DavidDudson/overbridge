# Verify before claiming a runtime failure

Read from `persona-structure/SKILL.md` (layering lane) when: a finding you are writing claims a rendering or runtime failure (blank, undefined, unresolved CSS variable).

## Verify before claiming a runtime failure

A layering finding is about *where responsibility lives*: it stands on its own without a rendering bug attached. If you reach for one anyway ("and therefore it renders blank/undefined/broken"), you now owe evidence, because a wrong failure scenario discredits the real architectural point beside it.

- **CSS custom properties: check the base `:root` before claiming one resolves empty.** Theme files often override only a *subset* of tokens; the full set is declared at the base `:root` (and the dark-mode selector). A token absent from one theme still resolves from base. Grep both before asserting a var is unset.
- **Utility-framework theme variables may be tree-shaken** and not emitted as usable CSS custom properties (Tailwind `--color-*` vars, for example, only work through a utility class). Verify a var actually resolves in the built output before recommending code depend on it.
- Prefer running the check (a browser-mode test reading `getComputedStyle`, a grep across theme and token files) over reasoning about the cascade. State what you ran.
