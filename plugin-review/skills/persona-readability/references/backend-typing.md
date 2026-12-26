# Kotlin / Java backend typing rules

Read from `persona-readability/SKILL.md` when the diff changes `.kt`/`.java` source. These are the type-readability rules for that code. Every finding still names the readable type you'd write instead.

### Kotlin / Java backend

- **T1. Unsafe cast `as` (Change Requested).** A blind downcast (`x as Foo`) throws at runtime and tells the reader nothing about why the value is really that type. Prefer `as?` with handling, or let a smart-cast prove it (`if (x is Foo) …`). Flag blind downcasts.
- **T2. `!!` non-null assertion (Change Requested).** `x!!` says "trust me, not null" and nothing else. It throws a bare NPE. Prefer `?:` with a default/throw, `requireNotNull(x) { "…" }`, `checkNotNull(x) { "…" }`, or restructuring so absence is impossible; carry the reason in the error message.
- **T3. Platform types from Java interop left unannotated (Change Requested / Nit).** A value crossing a Java boundary with no nullability annotation is a platform type. The compiler won't guard it and it NPEs at the first deref. Annotate the nullability (`String?` vs `String`) at the boundary.
- **T4. Overuse of `Any`/`Object` or star-projection (Nit).** `Any`/`Object`, or `List<*>`/`<*>` where a real type parameter fits, hides what the value is. A container declared without its generic (`List` raw, `Map` raw) does the same. State the real type.
- **T5. `lateinit var` where an initialized `val` works (Nit).** `lateinit var` defers to runtime and can throw `UninitializedPropertyAccessException`. Prefer an initialized `val` or constructor injection when the value is known at construction.
- **T6. Everything-nullable modelling (Nit).** A type with only nullable fields makes callers guard everything. Prefer non-null types with sensible defaults, and model genuine absence with a type (sealed class / `Optional`-of-value done right), not a nullable `Any`.
- **T7. Java specifics (Nit).** Raw types, unchecked casts, and `Optional` used as a field or method parameter (it's a return-type tool). Flag them and name the typed shape instead.
- **T8. Nullability annotations left implicit or mixed (Nit).** Take `.java` code that has adopted a nullability-annotation library (JSpecify, or whichever the repo chose). There, flag a type usage left unannotated where the module's convention annotates explicitly (including array component types and generic type arguments). Flag annotations from a different library mixed into a module that uses one. Follow the repo's chosen library and convention. Do not introduce a new nullability library. Do not apply this rule to modules that have not adopted one.
- **T9. Wrapper type where a non-null primitive is meant (Nit).** In `.java`, an `Integer`/`Long`/`Boolean`/`Double` field, parameter or return that is never null. Use `int`/`long`/`boolean`/`double` so the type says it cannot be null. Rules T8 and T9 apply to `.java` only. Never flag `.ts` or component files with them.

`var`→`val` for a derivation and general immutability design (mutable collections, in-place mutation) are `persona-structure`'s. You own casts, nullability and generics.
