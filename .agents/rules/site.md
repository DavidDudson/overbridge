---
paths:
  - "site/**"
  - "demos/**"
  - ".github/scripts/demo.sh"
  - ".github/workflows/pages.yml"
  - ".github/workflows/release.yml"
---

- The docs site is Zola over Markdown, Tera templates and Sass. Add no `.ts`, `.tsx` or `.js` source and no npm, Bun or Node step; the build output may carry Zola's generated search script.
- Build with `just docs`, check with `just docs-check` through `overbridge check overbridge -- nix develop .#docs -c just docs-check` when Zola is not on the path.
- Pages come from `site/content`; a reference page generated from code says so in its front matter and is never edited by hand.
- A release redeploys the site because `release.yml` dispatches `pages.yml` after publishing, never through a `release` trigger: `GITHUB_TOKEN` events start no workflows.
- Actions in `pages.yml` are pinned to a commit SHA.
- Every foreground and background colour pair keeps WCAG AA contrast; `prefers-reduced-motion` removes all motion; fonts are self-hosted with their licence file beside them.
- Never change the repo's Pages setting; it is the user's.
- List every file a generated page is built from in `pages.yml` `paths` and as `site=true` in `.github/scripts/changes.sh`.
- Video and GIF files never enter git. A demo is `demos/<name>.sh` on stub data, its media on the `demos` release (at most 5 MiB a file) and its manifest in `site/demos/`; embed it only with the `demo` component, which never autoplays.
- Upload demo media with `just demo-publish <name>` without asking: the user approves every demo upload. This covers only that recipe's uploads to the `demos` release; ask before any other publishing.
