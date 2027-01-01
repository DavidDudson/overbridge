use ob_shellview::Vocabulary;
use ob_shellview::{Invocation, command_invocations, runner_in};

const WORDS: Vocabulary = ob_provider_all::PROVIDERS.vocabulary();
use pretty_assertions::assert_eq;
use rstest::rstest;

fn runs(cmd: &str) -> Vec<(String, Vec<String>)> {
    command_invocations(cmd, WORDS)
        .into_iter()
        .map(|index| (index.program, index.args))
        .collect()
}

fn call(program: &str, args: &[&str]) -> (String, Vec<String>) {
    (
        program.to_owned(),
        args.iter().map(|arg| (*arg).to_owned()).collect(),
    )
}

#[rstest]
#[case::spaced_dollar("X=$ rm x")]
#[case::equals_token("ls ==;rm x")]
#[case::match_token("echo =~ a;rm x")]
#[case::equals_then_and("ls == a&&rm x")]
#[case::named_descriptor("X=1 {v}>/dev/null rm x")]
#[case::named_descriptor_dup("{v}>&2 rm x")]
#[case::herestring_leads("<<<a rm x")]
#[case::negated_herestring("!<<<a rm x")]
#[case::comma_input_leads("<, rm x")]
#[case::negated_input_leads("!<$ rm x")]
#[case::fd_dup_leads(">&2 rm x")]
#[case::output_leads(">out rm x")]
#[case::redirect_to_form_feed(">\u{c}\nrm x")]
fn finds_the_hidden_program(#[case] cmd: &str) {
    assert!(runs(cmd).iter().any(|run| run.0 == "rm"));
}

#[rstest]
#[case::fd_dup(">&2 echo \"failed; npx vitest to debug\"")]
#[case::output_file(">/dev/null echo \"a && npx vitest\"")]
fn leaves_quoted_text_after_an_output_redirect(#[case] cmd: &str) {
    assert!(!runs(cmd).iter().any(|run| run.0 == "vitest"));
}

#[rstest]
#[case::plain("git status", &[("git", &["status"][..])])]
#[case::env_prefix("CI=1 FOO=a env -u X nx test", &[("nx", &["test"][..])])]
#[case::chain("a 1 && b 2 | c", &[("a", &["1"][..]), ("b", &["2"][..]), ("c", &[][..])])]
#[case::timeout("timeout 5 nx build", &[("nx", &["build"][..])])]
#[case::shell_c("bash -lc 'nx build && echo hi'", &[("nx", &["build"][..]), ("echo", &["hi"][..])])]
#[case::runner("npx -p x nx build", &[("nx", &["build"][..])])]
#[case::direnv("direnv exec . nx test", &[("nx", &["test"][..])])]
#[case::nix_run("nix develop -c nx test", &[("nx", &["test"][..])])]
#[case::nix_shell("nix-shell --run 'nx test'", &[("nx", &["test"][..])])]
#[case::dash_dash("overbridge shell app -- nx test", &[("nx", &["test"][..])])]
#[case::agent_exec("overbridge agent-exec w -- nx test", &[("nx", &["test"][..])])]
#[case::inner_flag("ob agent-exec w -- git -c a=b switch main", &[("git", &["-c", "a=b", "switch", "main"][..])])]
#[case::fails_on_base("/x/bin/ob fails-on-base --base abc -- nx test", &[("nx", &["test"][..])])]
#[case::check_is_sanctioned("overbridge check app -- nx test", &[("overbridge", &["check", "app", "--", "nx", "test"][..])])]
#[case::node_script("node node_modules/.bin/ng.js build", &[("ng", &["build"][..])])]
#[case::pnpm_exec("pnpm exec vitest run", &[("vitest", &["run"][..])])]
#[case::bun_test("bun test a.ts", &[("bun test", &["a.ts"][..])])]
#[case::substitution("echo $(nx test)", &[("echo", &["$(nx test)"][..]), ("nx", &["test"][..])])]
#[case::words_after_write("git 2>/dev/null push --force", &[("git", &["push", "--force"][..])])]
#[case::words_after_last_in_pipe("a | npx >/dev/null foo", &[("a", &[][..]), ("foo", &[][..])])]
#[case::words_after_heredoc("git push <<E --force\nx\nE", &[("git", &["push", "--force"][..]), ("x", &[][..])])]
#[case::substitution_as_flag_value("nice -n $(nproc) git push main", &[("git", &["push", "main"][..]), ("nproc", &[][..])])]
#[case::quoted_assignment("MSG=\"run npx foo\"", &[])]
#[case::continued_assignment(
    "FOO=bar\\\nbaz npx a",
    &[("baz", &["npx", "a"][..]), ("a", &[][..]), ("baz", &["npx", "a"][..])]
)]
#[case::comment_quotes("ls # '\nrm -rf x # '", &[("ls", &[][..]), ("rm", &["-rf", "x"][..])])]
#[case::shell_heredoc("bash <<E\nrm x\nE", &[("rm", &["x"][..])])]
#[case::nested_substitution(
    "echo \"$(rm x; echo $(a))\"",
    &[("echo", &["$(rm x; echo $(a))"][..]), ("rm", &["x"][..]), ("echo", &["$(a)"][..]), ("a", &[][..])]
)]
fn unwraps(#[case] cmd: &str, #[case] want: &[(&str, &[&str])]) {
    let want: Vec<_> = want.iter().map(|(prog, arg)| call(prog, arg)).collect();

    assert_eq!(runs(cmd), want);
}

#[test]
fn a_package_script_keeps_its_manager_and_flags() {
    let got = command_invocations("pnpm --filter web build --x", WORDS);

    assert_eq!(
        got,
        vec![Invocation {
            env: vec![],
            program: "build".into(),
            args: vec!["--x".into()],
            is_package_script: true,
            manager: Some("pnpm".into()),
            manager_flags: vec!["--filter".into(), "web".into()],
        }]
    );
    assert_eq!(
        command_invocations("pnpm nx build", WORDS)[0].is_package_script,
        false
    );
}

#[rstest]
#[case("npx foo", Some("npx"))]
#[case("pnpm dlx foo", Some("pnpm dlx"))]
#[case("bun x foo", Some("bun x"))]
#[case("npm exec foo", Some("npm exec"))]
#[case("sudo bunx foo", Some("bunx"))]
#[case("sh -c 'npx foo'", Some("npx"))]
#[case("bun dlx foo", None)]
#[case("echo 'npx foo'", None)]
#[case("pnpm build", None)]
fn runners(#[case] cmd: &str, #[case] want: Option<&str>) {
    assert_eq!(runner_in(cmd, WORDS).as_deref(), want);
}
