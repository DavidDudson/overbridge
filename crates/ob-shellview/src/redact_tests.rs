use pretty_assertions::assert_eq;
use rstest::rstest;

use super::{redact_command, redact_message};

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

#[rstest]
#[case(
    "sweep failed error=Permission denied signal=15",
    "sweep failed error=Permission denied signal=15"
)]
#[case("push failed API_TOKEN=abc123 at x", "push failed API_TOKEN=*** at x")]
#[case(
    "GET https://me:pw@host/x?token=zzz&a=1 ghp_abcdefghijklmnop",
    "GET https://***@host/x?token=*** ***"
)]
fn a_log_message_keeps_its_cause(#[case] message: &str, #[case] want: &str) {
    assert_eq!(redact_message(message), want);
}

#[test]
fn redaction_is_cut_at_500_code_units() {
    assert_eq!(redact_command(&long()), cut_long());
}

#[rstest]
#[case::json(r#"curl -d '{"token": "hunter2"}'"#)]
#[case::quoted_user(r#"curl -u "bob:hunter2" x"#)]
#[case::long_user("curl --user=bob:hunter2 x")]
#[case::no_user("curl -u :hunter2 x")]
#[case::quoted_password("curl -u admin:'hunter2' x")]
#[case::escaped_quote(r#"x --token "ab\"hunter2""#)]
#[case::stripe("x sk_live_hunter2hunter2hunter2")]
#[case::npm("x npm_hunter2hunter2hunter2")]
#[case::google("x AIzahunter2hunter2hunter2")]
fn no_redactor_leaks_a_command_secret(#[case] command: &str) {
    assert!(!redact_command(command).contains("hunter2"));
}

#[rstest]
#[case::json(r#"sent {"token": "hunter2"}"#)]
#[case::user("curl -u bob:hunter2 failed")]
#[case::flag("run --token hunter2 failed")]
#[case::stripe("key sk_live_hunter2hunter2hunter2")]
#[case::npm("key npm_hunter2hunter2hunter2")]
fn no_redactor_leaks_a_message_secret(#[case] message: &str) {
    assert!(!redact_message(message).contains("hunter2"));
}
