default: check

check: lint lint-skills typecheck test

[positional-arguments]
test *args:
    bun test/run.ts "$@"

lint:
    bun run lint

lint-skills:
    bun src/cli.ts skills lint plugin plugin-review

typecheck:
    bun run typecheck

# Run the CLI from source
overbridge *args:
    bun src/cli.ts {{args}}
