//! Stop signals against a real check process: the test binary runs itself as the check (`--child`) and is sent TERM or INT.
//! It has its own main, because the signals must hit a process that runs `flow::run` and nothing else.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::missing_assert_message,
    clippy::indexing_slicing,
    reason = "a test binary without the libtest harness: a failed assertion is its report"
)]

mod support;

use std::io::Write as _;
use std::process::ExitCode;

use ob_check::{Exit, run};
use ob_cli::Env;

/// Run the flow as a process, as the real binary does: the args after `--child` are the words after `check`.
fn child() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(2).collect();
    let Some(env) = Env::from_process() else {
        return ExitCode::from(70);
    };
    let mut err = std::io::stderr();
    let mut out = std::io::stdout();
    let lookup = |k: &str| std::env::var(k).ok();
    let exit = run(
        &env,
        &args,
        &lookup,
        &mut |l| drop(writeln!(err, "{l}")),
        &mut out,
    );

    match exit {
        Exit::Fallback => ExitCode::from(99),
        Exit::Code(c) => ExitCode::from(u8::try_from(c & 0xff).unwrap_or(1)),
    }
}

mod scenarios {
    use std::path::Path;
    use std::process::{Child, Command, Stdio};

    use crate::support::{Fixture, wait_for};

    fn spawn(f: &Fixture, grace_ms: &str, args: &[&str]) -> Child {
        let mut cmd = Command::new(std::env::current_exe().unwrap());
        cmd.arg("--child")
            .args(args)
            .current_dir(f.root().join("cq").join("app"))
            .env_remove("CLAUDECODE")
            .env_remove("OVERBRIDGE_CHECK_HOLD")
            .env_remove("OVERBRIDGE_CHECK_HELD")
            .env("OVERBRIDGE_CHECK_KILL_GRACE_MS", grace_ms)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        for (k, v) in &f.vars {
            cmd.env(k, v);
        }

        cmd.spawn().unwrap()
    }

    fn signal(child: &Child, name: &str) {
        let status = Command::new("kill")
            .arg(format!("-{name}"))
            .arg(child.id().to_string())
            .status()
            .unwrap();
        assert!(status.success(), "kill -{name}");
    }

    fn running(f: &Fixture) -> bool {
        std::fs::read_dir(f.meta().join("check-queue")).is_ok_and(|rd| {
            rd.filter_map(Result::ok)
                .any(|e| std::fs::read_to_string(e.path()).is_ok_and(|t| t.contains("\"runPid\"")))
        })
    }

    /// The exit code of `child`, which must end within the wait: a run that is not killed would sleep for 30 seconds.
    fn exit_code(child: &mut Child) -> Option<i32> {
        let mut code = None;
        wait_for(|| match child.try_wait().unwrap() {
            Some(status) => {
                code = status.code();
                true
            }
            None => false,
        });

        code
    }

    fn exists(path: &Path) -> bool {
        path.exists()
    }

    fn killed_record(f: &Fixture, exit: i64) {
        let last = f.history().pop().unwrap();
        assert_eq!(last["kind"], "check");
        assert_eq!(last["exit"], exit);
        assert_eq!(last["killed"], true);
    }

    pub(super) fn run_all() {
        term_kills_the_group_and_records_the_run();
        a_run_that_ignores_term_keeps_its_ticket_until_kill();
        a_signal_while_queued_leaves_the_queue();
    }

    fn term_kills_the_group_and_records_the_run() {
        let f = Fixture::new("");
        let marker = f.root().join("scripts").join("term.started");
        let script = f.script(
            "term.sh",
            &format!("touch {}\nsleep 30\n", marker.display()),
        );
        let mut child = spawn(&f, "1000", &["--", "sh", script.to_str().unwrap()]);

        assert!(wait_for(|| exists(&marker) && running(&f)));
        signal(&child, "TERM");

        assert_eq!(exit_code(&mut child), Some(143));
        assert_eq!(f.tickets(), Vec::<String>::new());
        killed_record(&f, 143);
    }

    fn a_run_that_ignores_term_keeps_its_ticket_until_kill() {
        let f = Fixture::new("");
        let marker = f.root().join("scripts").join("stubborn.started");
        let got = f.root().join("scripts").join("stubborn.term");
        let script = f.script(
            "stubborn.sh",
            &format!(
                "trap \"touch {}\" TERM\ntouch {}\nwhile :; do sleep 30 & wait $!; done\n",
                got.display(),
                marker.display()
            ),
        );
        let mut child = spawn(&f, "1500", &["--", "sh", script.to_str().unwrap()]);

        assert!(wait_for(|| exists(&marker) && running(&f)));
        signal(&child, "TERM");
        assert!(wait_for(|| exists(&got)));
        assert_eq!(f.history().len(), 0, "no record before the group is gone");
        assert_eq!(
            f.tickets().len(),
            1,
            "the ticket stays while the group lives"
        );

        assert_eq!(exit_code(&mut child), Some(143));
        assert_eq!(f.tickets(), Vec::<String>::new());
        killed_record(&f, 143);
    }

    fn a_signal_while_queued_leaves_the_queue() {
        let f = Fixture::new("  wait-seconds: 30\n  max-parallel: 1\n");
        let queue = f.meta().join("check-queue");
        std::fs::create_dir_all(&queue).unwrap();
        let pid = std::process::id();
        let holder = format!(
            r#"{{"pid":{pid},"ws":"other","repo":"app","command":"busy","queuedAtMs":1,"runPid":{pid},"runningSinceMs":1}}"#
        );
        let held = queue.join(format!("{:015}-{pid}.json", 1));
        std::fs::write(&held, holder).unwrap();
        let mut child = spawn(&f, "1000", &["--", "true"]);

        assert!(wait_for(|| f.tickets().len() == 2));
        signal(&child, "INT");

        assert_eq!(exit_code(&mut child), Some(130));
        assert_eq!(f.tickets().len(), 1, "only the holder's ticket is left");
        killed_record(&f, 130);
    }
}

fn main() -> ExitCode {
    if std::env::args().nth(1).as_deref() == Some("--child") {
        return child();
    }
    scenarios::run_all();

    ExitCode::SUCCESS
}
