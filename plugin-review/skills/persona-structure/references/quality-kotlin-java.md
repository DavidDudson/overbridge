# persona-structure: Kotlin / Java (Spring Boot backend) code-quality rules

Read when the diff changes non-test `.kt`/`.java` source. Part of [../SKILL.md](../SKILL.md) (code quality lane): its Source of truth, Out of lane, Severity and Output sections apply. Rules J8-J22 under "Design, performance and concurrency (backend)" apply to `.kt`/`.java` backend code only, never to `.ts`/`.vue`/`.py`.

- **J1. Immutability (Change Requested / Nit).** Prefer `val` over `var`, immutable collections (`listOf`/`mapOf`/`setOf`) and copy-on-derive (`data class .copy()`, `.toList()`, `.sorted()`, `.plus()`/`+`) over in-place mutation of a `MutableList`/`MutableMap` (`.add`/`.put`/`.remove`/`sort`). Don't mutate function params.
- **J2. Functional style (Nit).** `map`/`filter`/`fold`/`associate`/`associateBy`/`groupBy`/`sumOf`/`any`/`all` over loops building a mutable accumulator, except where early-exit or a side-effect reads clearer.
- **J3. Stdlib reuse (Change Requested / Nit).** Use Kotlin stdlib (`takeIf`/`takeUnless`, `let`/`also`/`apply`, `require`/`check`, `firstOrNull`, `distinct`, `associateBy`, `runCatching`) over hand-rolled equivalents. Flag Java-style loops written in Kotlin and anything that reinvents the stdlib or Spring.
- **J4. Oversized / multi-responsibility functions (Change Requested / Nit).** One function = one thing; extract cohesive private helpers.
- **J5. Boolean flag parameters (Nit).** Replace with an enum/sealed type or separate functions.
- **J6. Resource cleanup (Change Requested).** A `Closeable`, stream, or JDBC handle opened without `use { }` (Kotlin) or try-with-resources (Java) leaks. Flag it.
- **J7. Misplaced local logic (Nit).** A non-trivial pure helper defined inline that belongs in a shared util. (Cross-**layer** placement belongs to the layering lane, [layering-backend.md](layering-backend.md).)

#### Design, performance and concurrency (backend)

Backend `.kt`/`.java` only.

**Structure**

- **J8. New variant added by editing an existing type switch (Nit).** A `when`/`if` chain on a type or kind edited to add a case. It applies where a strategy (or template method) exists or would let the new behaviour be a new class. Working code should stay closed to modification.
- **J9. Inheritance where composition fits (Nit).** A new `open`/`abstract` hierarchy, an `extends` chain deeper than one level, or a subclass overriding to undo its parent. Compose with interfaces and DI instead.
- **J10. Reusing a similar but unrelated method (Nit).** A shared helper edited to also serve a different, unrelated caller. Prefer a separate method. (Mode/boolean parameters are rule J5.)
- **J11. Over-engineering (Nit).** An abstraction, parameter, extension point or config option with no current caller.
- **J12. Wider visibility than needed (Nit).** Flag a new `public` member no outside caller uses (Kotlin: missing `private`/`internal`). Flag an exposed mutable collection, or a getter handing out internal state. Narrowing visibility later is much harder.
- **J13. Method size, nesting and parameter count (Nit).** A method past ~100 lines. Deeply nested `if`s. More than 4-5 parameters where related ones could become an object. A class gaining many `private` methods that suggest a split.
- **J14. Inconsistent method ordering (Nit).** Order members public first, then package/internal, then private. Defer to the repo's convention.
- **J15. Side effects in accessors and `void` mutators (Nit).** A `get`/`find`/`fetch` method that mutates state. A new `void`/`Unit` method mutating a passed-in object where returning a result would do.
- **J16. Copying shares mutable state (Nit).** A manual mapper, `asDto`, `copy` or `clone` handing the same mutable list, map or `Date` to both source and target.

**Performance & concurrency (backend)**

- **J17. Repository or remote call inside a loop (Nit).** `findBy*`/`save`/an HTTP or gRPC client call inside `for`/`forEach`/`map`/a stream lambda. Batch or pre-load instead.
- **J18. Locks: unnecessary, misused, or replaceable (Nit).** New `synchronized`/`@Synchronized`/`Lock`/`Mutex`: is it needed on a single-threaded path? Could it deadlock or bottleneck? Is it used correctly? Would an atomic (`AtomicInteger`, `AtomicReference`) do?
- **J19. Thread-unsafe state in a shared bean (Nit).** A `HashMap`/`ArrayList`/mutable `var` field on a singleton `@Service`/`@Component` that concurrent requests reach. Use a concurrent structure or remove the shared state.
- **J20. Log argument built eagerly (Nit).** String concatenation, `String.format` or an expensive call inside a log argument (`log.debug("…" + x)`). Use `{}` placeholders, a supplier/lambda, or an `isDebugEnabled` guard.
- **J21. Expensive operand evaluated first (Nit).** A condition that runs a remote, DB or other costly check before a cheap one that could short-circuit it.
- **J22. Complex logic on a hot path (Nit).** Deeply nested loops or conditionals on a performance-sensitive path. Raise only alongside rule J13 or J17 evidence.
