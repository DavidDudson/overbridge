---
paths:
  - "site/**"
  - ".github/workflows/pages.yml"
---

- The docs site is Zola over Markdown, Tera templates and Sass. Add no `.ts`, `.tsx` or `.js` source and no npm, Bun or Node step; the build output may carry Zola's generated search script.
- Build with `just docs`, check with `just docs-check` through `overbridge check overbridge -- nix develop .#docs -c just docs-check` when Zola is not on the path.
- Pages come from `site/content`; a reference page generated from code says so in its front matter and is never edited by hand.
- Actions in `pages.yml` are pinned to a commit SHA.
- Every foreground and background colour pair keeps WCAG AA contrast; `prefers-reduced-motion` removes all motion; fonts are self-hosted with their licence file beside them.
- Never change the repo's Pages setting; it is the user's.
- List every file a generated page is built from in `pages.yml` `paths` and as `site=true` in `.github/scripts/changes.sh`.
