# Kotlin / Java and other typed backends: comment rules

Read from `persona-comments/SKILL.md` when: the diff adds or changes comments in `.kt`/`.java`/other typed backend source.

### Kotlin / Java and other typed backends

All rules above apply to `.kt`/`.java`/`.properties` comments too; comment syntaxes are `//`, `/* */`, and KDoc/Javadoc `/** */`. Two specifics:

18. **Redundant KDoc/Javadoc (Nit).** KDoc/Javadoc is warranted only on **public/exported API**. Flag KDoc on `private`/`internal` helpers, and KDoc that just restates the signature (`@param id the id`).
19. **Test section-dividers: calibration exception (do NOT flag).** A section-divider comment in a **test** file that matches a style already used by sibling/existing tests in the same repo (e.g. `// --- requestPasswordReset tests ---`) is convention-consistent. Do **not** flag it. Only flag divider banners in production source, or ones with no precedent in the codebase.
