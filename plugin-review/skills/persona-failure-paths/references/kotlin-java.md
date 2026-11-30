# persona-failure-paths: Kotlin / Java (Spring Boot) rules

Read this only when the diff changes backend `.kt`/`.java` source. Severities are in the SKILL.md Severity section.

- K1. **Swallowed exception**: an empty `catch`, or one that only logs at `debug`, where the caller needed to know. Change Requested.
- K2. **`printStackTrace()` / `e.printStackTrace()`** instead of a structured logger with the failing context. Change Requested.
- K3. **Catching broad `Exception`/`Throwable`** without rethrowing or narrowing. Nit.

#### Logging discipline: Kotlin/Java

- K4. **Error logged without its throwable (Change Requested).** A `log.error(…)`/`logger.error(…)` (SLF4J, log4j2, kotlin-logging, any of them) on a failure path that interpolates `e.message`, `e.toString()` or a stack-trace string but doesn't pass the exception itself as the last argument. Also `Sentry.captureMessage(e.message)` (or the repo's reporter equivalent) where `captureException(e)` belongs. Without the throwable an error-tracker appender gets no exception, so it can't group the event properly and the stack trace is lost.
- K5. **MDC / ThreadContext entry left behind on a pooled thread (Nit).** An `MDC.put(…)`/`ThreadContext.put(…)` in request, listener or scheduled-job code with no matching `remove`/`clear` in a `finally` (or no scoped `MDC.putCloseable`/`use { }`). MDC entries last until removed for the thread's lifetime, so a reused worker thread logs, and reports to the error tracker through context tags, under the previous request's user or trace.
- K6. **`System.out` / `System.err` used for logging (Change Requested).** `println(`, `System.out.println` or `System.err.println` in `src/main/**` instead of the class's logger. On a failure path the error then never reaches the log pipeline or the error tracker. `printStackTrace()` is K2.
- K7. **Hand-rolled error-tracker capture that drops context (Future).** A new helper that builds error-tracker events by hand and omits the throwable, or omits the request and tags the caller already has. Prefer deliberate events enriched with tags, extras and the HTTP request. Secrets or PII in those extras belong to `persona-security`.
- K8. **Logger not registered to its own class (Change Requested).** `LoggerFactory.getLogger("literal")`, or a logger created for a different class (a copy-pasted `getLogger(OtherClass::class.java)`). Always use a logger named for the class it lives in.
- K9. **Wrong log level for the condition (Nit).** ERROR is for significant or fatal states (the message broker or database unreachable, an HTTP call timed out). WARN is for unexpected but non-fatal conditions (a record not found when adding a related one, a row that already exists). INFO is for application events and state changes, DEBUG for troubleshooting, TRACE for non-essential detail. Flag ERROR for an expected not-found, INFO for a failure, and similar mismatches.
- K10. **Log message with no context (Nit).** A bare `"failed"` or `"error"` message. A useful message names the user or account involved, the business process running, and the data being processed that would explain what went wrong.
- K11. **Exception message a reader can't act on (Nit).** A backend `throw …Exception("…")` with an empty or generic message (`"error"`, `"invalid"`), or without the offending id or value. When the fix is known (a missing config key, a value out of range), the message should name it.
- K12. **`@SneakyThrows` (Nit).** Lombok `@SneakyThrows` in new `.java` code throws checked exceptions without declaring them, so a reader has to work out what can escape. Declare or wrap the exception. Flag only new uses, not existing ones.
