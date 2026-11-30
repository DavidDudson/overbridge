# Kotlin and Java unit tests (JUnit 5, Kotest, MockK, Mockito)

Detail for persona-tests' unit-test lane on `*Test.kt`/`*Test.java`. Integration tests (`*IT.kt`, `@SpringBootTest`, `MockMvc`, `WebTestClient`, Testcontainers) are `persona-integration-test`'s. Rule numbers refer to [../SKILL.md](../SKILL.md).

- **Nondeterminism (rule 10):** `Instant.now()`, `LocalDateTime.now()`, `Random()`, or `HashMap`/`HashSet` iteration order used directly in an assertion. Inject a fixed `Clock` or seed.
- **Shared test data (rule 12, Change Requested):** an entity, DTO or other test-data object held as a class-level `val`/`var`, a `private static` field, a `companion object` member, or built in `@BeforeAll`, then shared across test methods. A mutation leaks into the next test. Build it inside the test, or get a fresh instance from a builder.
- **Isolation (rule 12, Nit):** unstubbed statics (`mockkStatic`/`mockkObject` with no `unmockk`), or a `@BeforeEach` that doesn't reset mocks (`clearAllMocks()`, `MockKAnnotations.init`) when mocks are fields.
- **"It didn't throw" (rule 15):** `assertDoesNotThrow { … }` on its own, or a test body with no `assert*`, `verify` or `shouldBe`. Check the response or the operations that should have happened.
- **Message strings (rule 17):** asserting a localised message such as `"Invalid or expired reset code. Please try again."`. Assert the HTTP status and a stable error code or enum.
- **Over-verification (rule 19):** `verify`/`verify(exactly = …)` on incidental calls. Verify the outcome, and the side effect that is the behaviour.
- **Expected value from production code (rule 20):** the expected side calls the class under test or one of its mappers, formatters or calculators.
- **Mocking (rule 23):** `mock<…>()`, `mockk<…>()` or `@Mock` on an entity, record, data class or DTO; mocking `List`, `Map`, `Stream`, `Optional` or other JDK types; a `when(…)`/`every { … }`/`given(…)` whose arguments are all `any()`; a plain helper with no I/O mocked (Future); a repository save, message publisher or outbound client never verified, or a published message checked with `any()` rather than an argument captor (`slot<…>()`, `ArgumentCaptor`) (Future).
- **Disabled (rule 24):** a new `@Disabled`/`@Ignore`, or a commented-out test method, with no tracking-issue key in the reason or an adjacent comment.
- **Naming (rule 26):** the backtick or `@DisplayName` name states the behaviour under test, not the method called.
