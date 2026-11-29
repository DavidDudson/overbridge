# Find the ecosystem

Everything below says "the manifest", "the lockfile" and "the package manager". Work out which from the repo:

| Lockfile / manifest | Manager | Latest-version query | Dedupe / refresh |
| --- | --- | --- | --- |
| `pnpm-lock.yaml`, `package.json` | pnpm | `npm view <lib> version` | `pnpm dedupe`, `pnpm up -r --depth Infinity <pkg>` |
| `package-lock.json` | npm | `npm view <lib> version` | `npm dedupe`, `npm update <pkg>` |
| `yarn.lock` | yarn | `npm view <lib> version` | `yarn dedupe` (berry), `yarn up <pkg>` |
| `bun.lock` | bun | `npm view <lib> version` | `bun update <pkg>` |
| `Cargo.lock` | cargo | `cargo search <crate> --limit 1` | `cargo update -p <crate>` |
| `uv.lock`, `poetry.lock`, `requirements*.txt` | uv / poetry / pip | `pip index versions <pkg>` | `uv lock --upgrade-package <pkg>`, `poetry update <pkg>` |
| `go.mod` | go | `go list -m -versions <mod>` | `go get <mod>@<to>`, `go mod tidy` |
| `build.gradle*`, `libs.versions.toml`, `pom.xml` | gradle / maven | Maven Central search | edit the version, then `gradle dependencies` / `mvn dependency:tree` |

A monorepo can hold several. Say which one the library lives in. Use `overbridge config get commands.<x>` for the repo's own install, typecheck, lint, test and build commands (`commands.build`, `commands.test`, …). A key that is unset means the repo has none: say so rather than guessing.

Run every typecheck, lint, test, and build command through `overbridge check <repo> -- <command>`: the check queue runs them in order across workspaces, several at once while the load allows, in the repo's dev shell. Run install and package-manager commands through `overbridge shell <repo> -- <command>`, which uses the same dev shell without queueing. Both run the command as it is when the repo declares no `shell`.
