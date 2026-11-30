# Pagination and sorting: rules 37-46

Read from `persona-api-design/SKILL.md` when: the diff adds or changes a list, paged, searchable or sortable endpoint, or its paging/sort parameters or response.

### Pagination and sorting

The headline rule: never hand-roll page or sort parsing when the framework or the repo already provides a resolver or helper.

37. **Non-standard or inconsistent paging parameter names (Change Requested).** New paging/search/sort query parameters (`page`, `size`, `limit`, `offset`, `pageNumber`, `pageSize`, `orderBy`, `sortBy`, `order`, `cursor`) that differ from the names the API's existing paginated endpoints use. Pick one set and use it everywhere.
38. **Pagination strategy (Change Requested).** Page-based paging whose first page is not consistently 0 or 1 across the API (state which, and 1-indexed is the friendlier default), or cursor paging that isn't driven by an opaque cursor token.
39. **Pagination metadata outside the body or inconsistent (Change Requested).** `X-Total-Count`, `Link` or `X-Page*` headers where the API otherwise carries paging metadata in the body; page-based responses missing the items array, total count, page number or page size; cursor responses missing the next cursor or a has-more flag; metadata names that differ from other paginated responses.
40. **Multi-sort form (Change Requested).** A `sort` parameter whose form differs from the API's existing one. A good default is the repeated `field[,asc|desc]` form (`?sort=createdAt,desc&sort=name,asc`, `type: array` of `string`). Flag `-field` prefixes, `sort_by`/`order` pairs, `explode: false`, or several fields joined in one value when the API uses the repeated form.
41. **Paging param schema off-contract (Change Requested).** A pagination query parameter that isn't an integer with a `minimum`, a `default`, and a `maximum` on the page size. An unbounded page size is a denial-of-service vector.
42. **Response inlines paging fields instead of reusing the shared schema (Change Requested).** A list response that copies the paging fields inline when the spec already has a shared paging schema (`allOf` over it).
43. **Page math scattered (Change Requested).** `pageNumber - 1`, `pageNumber + 1`, `PageRequest.of(pageNumber - 1, ...)` or similar index conversion outside the single place the repo converts between the wire's page base and the framework's. Off-by-one conversions belong in one place.
44. **Raw pageable or sort used unvalidated (Change Requested).** A controller that passes client-supplied sort fields straight to a query, or reads `pageable.getSort()` into a query, without mapping through an allowlist of sortable fields (client names → entity fields). The allowlist is the public sort contract: its keys must be fields the response carries and that the endpoint can genuinely sort by, and unknown fields should be rejected with 400.
45. **Hand-rolled sort parsing (Change Requested).** A new `@RequestParam List<String> sort`, `request.getParameterValues("sort")`, `sort.split(",")`, or bespoke field-mapping code that duplicates an existing sort helper or the framework's pageable support.
46. **Sort contract not stated, or advertised but unused (Nit).** A paginated, sortable operation whose `description:` doesn't list the sortable fields and the default sort; a paginated operation that doesn't sort and doesn't say what happens to a sent `sort`; a `sort` parameter declared on an operation that doesn't sort; or a sent `sort` silently ignored when the contract never promised that (reject it with 400 instead).
