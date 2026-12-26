# Kotlin / Java backend: naming rules

Read from `persona-readability/SKILL.md` when the diff adds or renames `.kt`/`.java` files or adds or changes identifiers in them. These rules apply to `.kt`/`.java` only. Never flag `.ts` or component files with them. Also apply the general naming rules (units, one word per concept, predicate booleans, inaccurate names, magic numbers).

- **N1. File naming (Change Requested).** A Kotlin file is PascalCase, named for its primary public type (`UserController.kt`). Packages are all-lowercase with no underscores. Prefer one public top-level type per file; flag a second public top-level type under a mismatched filename.
- **N2. Identifier casing (Change Requested / Nit).** Classes, interfaces, objects and enums: PascalCase. Functions, vals, vars and params: camelCase. `const val`, companion-object constants and enum entries: UPPER_SNAKE_CASE.
- **N3. Placement and test naming (Change Requested / Nit).** Package-by-feature: controller, service, repository, dto, model and persistence classes live in the feature package. Tests mirror the main package. `*Test.kt` is unit and `*IT.kt` is integration. Test classes are `<ClassUnderTest>Test` / `<Feature>IT`.
   - **Exception: framework role suffixes are not redundant.** `*Controller`, `*Service`, `*Repository`, `*Config`, `*Properties`, `*Dto`, `*Exception`, `*IT` are the convention.
- **N4. Over-general class names (Nit).** A new class named `Util` (or similar) gives no purpose and invites unrelated code. A scoped name like `DateUtil` is fine.
- **N5. Name length against visibility (Nit).** The more public the scope, the shorter the name. Private functions can be more descriptive.
- **N6. Unnamed literals (Nit).** A numeric or string literal in logic (`1000` in a calculation): name it as a `const val` or `static final` constant.
- **N7. Package root and shape (Nit).** A new file declaring a package root other than the project's established one (such as a legacy root the codebase is migrating away from; existing files there are not findings). Flag a new package holding one class with no siblings expected. Flag a package overgrown with unrelated classes. Prefer packaging by feature.

A `get*` that also mutates state is `persona-structure`, not a naming finding.
