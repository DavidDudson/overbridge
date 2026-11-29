# Documentation: rules 32-36

Read from `persona-api-design/SKILL.md` when: the diff adds or changes an OpenAPI spec or an operation's summary, operationId, description or examples.

### Documentation

32. **Spec version and format (Nit).** A new spec on an older OpenAPI version than the rest of the repo's specs (for example 3.0 constructs like `nullable: true` or boolean `exclusiveMinimum` in a 3.1 spec), or in a different format or location from the repo's other specs.
33. **Missing or mechanical summary (Change Requested).** An operation with no `summary:`, or one that restates the verb and path (`GET /v1/users`) instead of short prose such as `List all users`.
34. **operationId (Change Requested).** Missing, duplicated across the spec, or not following one consistent pattern across the spec (for example `[Verb][PascalCase path segments][V<n>]`: `GET /v1/users/{userId}/settings` → `GetUsersUserIdSettingsV1`). Stable operationIds matter because generated clients derive method names from them.
35. **Missing description, or sensitive detail in one (Change Requested).** An operation with no `description:`, or a description naming internal hostnames, services, tables or credentials on an operation the published docs could carry.
36. **Scalar without examples (Change Requested).** A scalar parameter or request/response property with no `examples`/`example` where the rest of the spec supplies them. Whether an existing example still matches the schema is spec-vs-code drift, which is out of lane.
