# API currency checklists

Read from `persona-structure/SKILL.md` (API currency) for the stack a changed line touches. Each entry names the version that made the modern form first-class. Check the installed version (currency C1) and skip an entry the repo is not on yet. Severity is Nit unless an entry says otherwise. Never raise a finding from a release candidate, an experimental API or a version the repo has not adopted.

## TypeScript

- `import type { X }` or inline `import { type X }` for type-only imports (`verbatimModuleSyntax`/`isolatedModules`).
- **`import type` of a runtime value (Change Requested).** `import type { z } from 'zod'` erases a value the file uses (`z.object(...)`).
- `satisfies T` over a widening `: T` annotation where literal inference should survive (config objects, route records, variant maps).
- No `enum` in new code unless the repo uses them on purpose. Use an `as const` object plus a derived union. The reason: enums emit runtime code, do not tree-shake and type nominally.
- `const` type parameters (5.0) to keep literal inference; `using`/`await using` (5.2) for deterministic disposal; `NoInfer<T>` (5.4) over inference workarounds.

## Vue 3

- `defineModel()` (3.4) over a hand-written `modelValue` prop plus `emit('update:modelValue')`; `defineModel('open')` for named models.
- Reactive props destructure (3.5), `const { size = 'md' } = defineProps<…>()`, over `withDefaults()`/`toRefs(props)` for defaults in new code. Keep any `= undefined` default the repo's lint requires.
- **A destructured prop passed bare to `watch`/`computed`/a composable (Change Requested):** it snapshots the value. Wrap it in a getter, `() => size`.
- **A bare prop name in the template next to `const props = defineProps()` (Change Requested)** when it is not destructured: an undefined identifier.
- `useTemplateRef('name')` (3.5) over a same-name `ref(null)`; `useId()` (3.5) over hand-rolled counters or `Math.random()` for a11y ids. `defineSlots` to type slots. `watch(src, cb, { once: true })` (3.4) over unwatch-after-first-run; `onWatcherCleanup()` (3.5).
- **Removed (Change Requested):** template filters, `.sync` (use `v-model:foo`), and the Options API in a new component where the repo standard is `<script setup>`.

## Pinia

- Setup stores `defineStore('id', () => {...})` over options stores in new code; new client state in Pinia, not Vuex.
- `storeToRefs(store)` to pull state and getters out reactively; destructure actions directly.
- Pinia 4: **ESM only**, so `require('pinia')` no longer resolves (Change Requested). **`@vue/devtools-api` is a peer**, so a `package.json` adding `pinia` without it is incomplete (Change Requested). `piniaSymbol` is public, so a hand-rolled injection key or a cast at the internal symbol is a Nit.

## Vue Router

- Router 5 ships file-based routing in core (`vue-router/vite`, routes from `vue-router/auto-routes`). **Imports from `unplugin-vue-router/...` or `vue-router/auto` are dead specifiers (Change Requested).**
- Where the app uses file-based routing, a new page registered by hand in a route array loses typed navigation (Change Requested). Per-page config goes in `definePage({...})`. A `<route>` SFC block is fine where the app's other pages use it. Count them before flagging.
- Typed navigation (`router.push({ name, params })`) over stringly-typed `push('/path')` where the generated route map covers the route.
- **A hand edit to the generated route map (`route-map.d.ts`) (Change Requested).**
- When the app adopts file-based routing, Volar needs the router's SFC route-block plugin in the app's own `vueCompilerOptions.plugins`.
- Param parsers and data loaders are experimental in 5.x: at most a Future when the diff hand-rolls the same thing.

## TanStack Query v5

Review only the v4 → v5 API shape. `persona-performance` reviews query keys, invalidation and cache tuning.

- One object argument (`useQuery({ queryKey, queryFn })`), not the v4 positional form; `queryOptions()` for shared definitions.
- `isPending` (not v4 `isLoading` as the initial flag), `gcTime` (not `cacheTime`), `throwOnError` (not `useErrorBoundary`).

## Node (tooling and scripts only, never browser code)

Flag a changed tooling file that pulls a dependency, or hand-rolls, what the pinned Node has built in. The built-ins are: global `fetch` (over `node-fetch`), `util.parseArgs` (over `minimist`/`yargs` in small scripts), `structuredClone`, `fs.glob` (22, over the `glob` package for a simple glob), `--env-file` (over `dotenv`), `AbortSignal.timeout`/`AbortSignal.any`, `node --run`, `URLPattern` (24), `RegExp.escape` (24), `require(esm)` (22.12, so no dual CJS shim for that reason alone). `node:test` only for standalone scripts in a repo with no test runner.

## Spring Boot / Kotlin / Java

Read the Spring Boot, Spring Security, Kotlin and Java versions from the build file first. Deprecations are version-gated (do not push `SecurityFilterChain` on Spring Security 5, or `RestClient` before Spring 6.1).

- **Deprecated or removed Spring API (Change Requested):** `WebSecurityConfigurerAdapter` → a `SecurityFilterChain` bean. `antMatchers`/`mvcMatchers` → `requestMatchers`. `authorizeRequests` → `authorizeHttpRequests`. `@Autowired` field injection → constructor injection. `RestTemplate` for new outbound calls → `RestClient`/`WebClient`.
- **Time and concurrency:** `java.util.Date`/`Calendar`/`SimpleDateFormat` → `java.time` (Change Requested in new code). `Thread.sleep` or a blocking call on a reactive path (Change Requested). Unbounded manual thread creation → an executor.
- **Kotlin idioms:** `data class` for value holders. Exhaustive `when` over `if/else` chains. `sealed` types over type-flag strings. Extension functions over util classes. `require`/`check`/`error` over manual throws; `?.`/`?:` over `!= null` chains; string templates over concatenation.
- **Java-isms in Kotlin:** hand-written getters/setters, `StringBuilder` where a template works, `Optional<T>` fields instead of nullable types.
- **Config:** scattered `System.getenv` → `@ConfigurationProperties`.
