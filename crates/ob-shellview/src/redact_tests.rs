use pretty_assertions::assert_eq;
use rstest::rstest;

use super::redact_command;

fn long() -> String {
    format!("echo héllo wörld {}", "x".repeat(600))
}

fn cut_long() -> String {
    format!("echo héllo wörld {}", "x".repeat(483))
}

#[rstest]
#[case("nx run web:test --skip-nx-cache", "nx run web:test --skip-nx-cache")]
#[case("  API_TOKEN=abc123  just   check ", "API_TOKEN=*** just check")]
#[case(
    "curl -H 'Authorization: Bearer abcdef' https://me:pw@host/x?token=zzz&a=1",
    "curl -H *** https://***@host/x?token=***&a=1"
)]
#[case(
    "tool --api-key sk123 --name=x -u bob:secret",
    "tool --api-key *** --name=x -u ***"
)]
#[case(
    "bash -c \"FOO=bar cargo clippy -p ob-check\"",
    "bash -c \"FOO=*** cargo clippy -p ob-check\""
)]
#[case(
    "cd /x && just --justfile ci.just build",
    "cd /x && just --justfile ci.just build"
)]
fn redacts(#[case] command: &str, #[case] want: &str) {
    assert_eq!(redact_command(command), want);
}

#[test]
fn redaction_is_cut_at_500_code_units() {
    assert_eq!(redact_command(&long()), cut_long());
}
