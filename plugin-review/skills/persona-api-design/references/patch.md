# PATCH semantics: rules 29-31

Read from `persona-api-design/SKILL.md` when: the diff adds or changes a PATCH operation, a PATCH request DTO or a tri-state wrapper.

### PATCH semantics

29. **PATCH cannot distinguish "keep" from "clear" (Change Requested).** A PATCH request DTO whose fields are plain nullable types applied with `if (x != null)`, so a client cannot clear a field with an explicit `null`. Un-supplied should mean keep, `null` should mean clear, a value should mean set. Use whatever tri-state mechanism the repo already has (a wrapper type, a JSON Merge Patch library, a `JsonNullable`); if it has none, flag it once and suggest one.
30. **Tri-state default wrong (Change Requested).** A tri-state wrapper field with no "unsupplied" default, or initialized to an explicit null, which turns "absent" into "clear"; or reading its value without checking that it was supplied.
31. **PATCH spec field not documented as clearable (Nit).** A PATCH request property where clearing is meaningful declared `type: X` only, rather than `type: [X, "null"]` (OpenAPI 3.1) with a description stating all three behaviours (omit to keep, null to clear, value to set).
