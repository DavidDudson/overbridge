default: check

check: lint lint-skills typecheck test

[positional-arguments]
test *args:
    bun test/run.ts "$@"

lint:
    bunx oxlint

lint-skills:
    bun src/cli.ts skills lint plugin plugin-review

typecheck:
    bunx tsc --noEmit

# Run the CLI from source
overbridge *args:
    bun src/cli.ts {{args}}
