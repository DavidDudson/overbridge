use ob_shellview::{CheckKind, check_kind};
use pretty_assertions::assert_eq;
use rstest::rstest;

use ob_shellview::Vocabulary;

const WORDS: Vocabulary = ob_provider_all::PROVIDERS.vocabulary();

#[rstest]
#[case("cargo nextest run -p ob-check build_it", CheckKind::Test)]
#[case("cargo test -p ob-budget lint", CheckKind::Test)]
#[case(
    "RUST_LOG=1 nix develop -c cargo clippy --all-targets",
    CheckKind::Lint
)]
#[case("env A=1 timeout 60 cargo +nightly check", CheckKind::Typecheck)]
#[case("cargo xtask budget", CheckKind::Budget)]
#[case("just rust-budget", CheckKind::Budget)]
#[case("cargo machete", CheckKind::Deps)]
#[case("pnpm knip", CheckKind::Deps)]
#[case("pnpm run test:visual", CheckKind::Visual)]
#[case("bash .github/scripts/docs-allowlist.sh", CheckKind::Docs)]
#[case("npm run codegen", CheckKind::Codegen)]
#[case("nx affected -t lint --base=origin/main", CheckKind::Lint)]
#[case("nx run web:test", CheckKind::Test)]
#[case("nx run-many -t test,lint -p web", CheckKind::Test)]
#[case("nx format:check --base=origin/main", CheckKind::Format)]
#[case("bash -c 'cargo doc'", CheckKind::Docs)]
#[case("pnpm exec vitest run a.spec.ts", CheckKind::Test)]
#[case("prettier --check docs", CheckKind::Format)]
#[case("rg build src", CheckKind::Other)]
#[case("echo test", CheckKind::Other)]
#[case("tsgo --noEmit", CheckKind::Typecheck)]
#[case("npm run type_check", CheckKind::Typecheck)]
#[case("stylelint src/a.css", CheckKind::Lint)]
#[case("just vet", CheckKind::Lint)]
#[case("just check", CheckKind::Other)]
#[case("git status", CheckKind::Git)]
#[case("pnpm ng test", CheckKind::Test)]
#[case("pnpm turbo run test", CheckKind::Test)]
#[case("pnpm playwright test", CheckKind::Test)]
#[case("uv run pytest", CheckKind::Test)]
#[case("poetry run mypy .", CheckKind::Typecheck)]
#[case("bundle exec rspec", CheckKind::Test)]
#[case("./gradlew test", CheckKind::Test)]
#[case("mvn -q test", CheckKind::Test)]
#[case("dotnet test", CheckKind::Test)]
#[case("deno test", CheckKind::Test)]
#[case("node --test", CheckKind::Test)]
#[case("python manage.py test", CheckKind::Test)]
#[case("python -m unittest", CheckKind::Test)]
#[case("just build && just test", CheckKind::Test)]
#[case("git fetch && cargo clippy", CheckKind::Lint)]
#[case("cd web && bash scripts/test.sh", CheckKind::Test)]
#[case("nix develop -c bash scripts/lint.sh", CheckKind::Lint)]
#[case("timeout 60 bash test.sh", CheckKind::Test)]
#[case("echo bash test.sh", CheckKind::Other)]
#[case("bash --norc test.sh", CheckKind::Test)]
#[case("uv run --with rich pytest", CheckKind::Test)]
#[case("just check crates/ob-docs", CheckKind::Other)]
fn the_program_and_subcommand_decide(#[case] command: &str, #[case] kind: CheckKind) {
    assert_eq!(check_kind(command, &[], WORDS), kind);
}

#[rstest]
#[case("just check", CheckKind::Lint)]
#[case("devenv shell -- just check", CheckKind::Lint)]
#[case("just check-gui", CheckKind::Visual)]
#[case("pnpm check", CheckKind::Format)]
#[case("cargo test -p ob-gui", CheckKind::Visual)]
#[case("cargo test -p ob-state", CheckKind::Test)]
#[case("pnpm run verify", CheckKind::Docs)]
#[case("bash scripts/ci.sh", CheckKind::Budget)]
#[case("./scripts/ci.sh", CheckKind::Budget)]
#[case("bundle exec rspec", CheckKind::Lint)]
fn a_repo_maps_its_own_recipes(#[case] command: &str, #[case] kind: CheckKind) {
    let recipes = [
        ("just check".to_owned(), CheckKind::Lint),
        ("check-gui".to_owned(), CheckKind::Visual),
        ("pnpm check".to_owned(), CheckKind::Format),
        ("check".to_owned(), CheckKind::Test),
        ("cargo test -p ob-gui".to_owned(), CheckKind::Visual),
        ("pnpm run verify".to_owned(), CheckKind::Docs),
        ("bash scripts/ci.sh".to_owned(), CheckKind::Budget),
        ("bundle exec rspec".to_owned(), CheckKind::Lint),
    ];

    assert_eq!(check_kind(command, &recipes, WORDS), kind);
}
