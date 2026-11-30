# Bundle-size reference

Read before reporting a section D finding. Grounded in the upstream docs for Vue 3.5, Vue Router and Vite 8 (fetched 2026-09-25); the same ideas apply to React.lazy, webpack and other bundlers. Re-verify after a framework or bundler major.

## What the docs say

**Vue: Performance guide** (<https://vuejs.org/guide/best-practices/performance.html>)
- "Be cautious of size when introducing new dependencies! In real-world applications, bloated bundles are most often a result of introducing heavy dependencies without realizing it."
- Prefer ES-module, tree-shaking-friendly deps (`lodash-es` over `lodash`). Size-check with <https://bundlejs.com/>, but "measure with your actual build setup for most accuracy".
- "Lazy loading is best used on features that are not immediately needed after initial page load."
- Pre-compiled templates keep the ~14 kB runtime compiler out of the bundle, so a runtime-template build (`vue/dist/vue.esm-bundler.js` alias, a string `template:` option) brings it back.

**Vue: Async components** (<https://vuejs.org/guide/components/async.html>)
- `defineAsyncComponent(() => import('./X.vue'))` "only calls the loader function when it is actually rendered on the page" and passes props and slots through, so it drops in for the static import.
- Options: `loadingComponent`, `delay` (default **200 ms**, so fast networks don't flicker), `errorComponent`, `timeout` (default **Infinity**). With no `errorComponent`, a failed chunk load renders nothing.
- The `hydrate:` strategies are SSR-only.

**Vue: Suspense** (<https://vuejs.org/guide/built-ins/suspense.html>)
- `<Suspense>` is **experimental**. Inside it, an async component's own `loading`/`error`/`delay`/`timeout` options are **ignored** unless `suspensible: false`.

**Vue: Compile-time flags** (<https://vuejs.org/api/compile-time-flags.html>)
- `__VUE_OPTIONS_API__` (default `true`): disabling it shrinks the bundle but may break Options-API libraries.
- `__VUE_PROD_DEVTOOLS__` and `__VUE_PROD_HYDRATION_MISMATCH_DETAILS__` (default `false`): turning either on adds code. "Only enable this for debugging purposes."

**Vue Router: Lazy loading** (<https://router.vuejs.org/guide/advanced/lazy-loading.html>)
- Route `component: () => import('./views/X.vue')`: fetched the first time the route is entered, then cached.
- "**Do not use async components as route components.**"

**Vite 8** (<https://vite.dev/guide/features.html>, <https://vite.dev/guide/build.html>)
- `import.meta.glob` is lazy by default (one chunk per match). `{ eager: true }` inlines every match.
- Named imports from JSON (`import { field } from './x.json'`) tree-shake; a default import pulls in the whole file.
- CSS used by an async chunk is extracted into its own file, so a lazy component also defers its CSS.
- Stale-deploy chunk failures fire `vite:preloadError` (`event.preventDefault()` suppresses the throw).
- Vite 8 bundles with **Rolldown**. Chunk control is `build.rolldownOptions.output.codeSplitting` (`groups: [{ name, test, priority, minSize, maxSize }]`), which supersedes Rollup's `manualChunks`. Rolldown warns that manual splitting "can change the behavior of the application if side effects are triggered before the corresponding modules are actually used."

## Quick checks (no build)

```bash
# Is the "lazy" module still statically imported somewhere eager? If yes, splitting gains nothing.
rg -n "from ['\"].*<ModuleName>(\.vue)?['\"]" -g '!*.spec.*' -g '!*.test.*' -g '!*.stories.*'
# Does the app handle stale-chunk failures?
rg -n "vite:preloadError|ChunkLoadError"
# Which chunk rules exist?
rg -n "codeSplitting|manualChunks|splitChunks" -g '*.config.*'
# Size of a new dependency (published, min + gzip): https://bundlejs.com/?q=<pkg> or https://pkg-size.dev/<pkg>
# ESM and tree-shaking signals of a new dependency
npm view <pkg> module exports sideEffects type --json
```
