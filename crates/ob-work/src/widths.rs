//! `overbridge widths`: bring every tab's panes back to the layout's widths and heights, which the tmux hooks run when the client resizes.
//!
//! It prints nothing, and takes no arguments (a word after the command is ignored, as before). The work is `ob-mux`'s `fit_widths`,
//! ported from `fitWidths` of `src/mux.ts`. With `OVERBRIDGE_RENDER_STATS=<file>` set, every tmux call appends one JSON line
//! (`at`, `who`, `kind`, `sub`, `ms`, `ok`; never the arguments) to that file, as `metered` of `src/mux.ts` did.

use std::io::Write as _;
use std::path::PathBuf;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use ob_mux::{Exec, TabLayout as _, exec, tmux};

use crate::Exit;

/// The session `$OVERBRIDGE_SESSION` names, else `workspaces`.
fn session(var: &dyn Fn(&str) -> Option<String>) -> String {
    var("OVERBRIDGE_SESSION").unwrap_or_else(|| "workspaces".to_owned())
}

/// The meter file `$OVERBRIDGE_RENDER_STATS` names; an empty value counts as unset.
fn meter_file(var: &dyn Fn(&str) -> Option<String>) -> Option<PathBuf> {
    var("OVERBRIDGE_RENDER_STATS")
        .filter(|file| !file.is_empty())
        .map(PathBuf::from)
}

/// Runs through `inner` and appends a line per call to `file`; a write that fails is ignored, as measuring never breaks a run.
struct Metered<E> {
    inner: E,
    file: PathBuf,
}

impl<E: Exec> Metered<E> {
    /// One JSON line: when, who, the tmux subcommand (never its arguments), the time in ms to a tenth, and whether it worked.
    fn line(at: u128, cmd: &[String], took_ms: f64, ok: bool) -> String {
        let sub = if cmd.get(1).map(String::as_str) == Some("-f") {
            cmd.get(3)
        } else {
            cmd.get(1)
        };
        let tenths = (took_ms * 10.0).round() / 10.0;
        let shown = if tenths.fract() == 0.0 {
            format!("{tenths:.0}")
        } else {
            format!("{tenths}")
        };

        format!(
            "{{\"at\":{at},\"who\":\"widths\",\"kind\":\"tmux\",\"sub\":{},\"ms\":{shown},\"ok\":{ok}}}\n",
            serde_json::Value::from(sub.map_or("?", String::as_str))
        )
    }
}

impl<E: Exec> Exec for Metered<E> {
    fn run(&self, cmd: &[String]) -> exec::Outcome {
        let start = Instant::now();
        let outcome = self.inner.run(cmd);
        let at = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_millis());
        let line = Self::line(at, cmd, start.elapsed().as_secs_f64() * 1000.0, outcome.ok);

        if let Ok(mut out) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.file)
        {
            drop(out.write_all(line.as_bytes()));
        }

        outcome
    }
}

/// Fit the widths of the session `opts` names through `exec`, pausing between passes as `ob-mux` does.
fn fit(exec: impl Exec, opts: tmux::Options) {
    tmux::Client::new(exec, opts).fit_widths();
}

/// Run `widths`, reading the process environment through `var`.
pub(crate) fn run(var: &dyn Fn(&str) -> Option<String>) -> Exit {
    let opts = tmux::Options {
        session: session(var),
        in_session: var("TMUX").is_some(),
        own_pane: var("TMUX_PANE"),
        conf: None,
    };

    match meter_file(var) {
        Some(file) => fit(
            Metered {
                inner: exec::System::default(),
                file,
            },
            opts,
        ),
        None => fit(exec::System::default(), opts),
    }

    Exit::Code(0)
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    /// Answers the two reads of a session with one client of 200 columns and one tab whose sidebar is too wide.
    struct Tmux(RefCell<Vec<String>>);

    impl Exec for &Tmux {
        fn run(&self, cmd: &[String]) -> exec::Outcome {
            self.0.borrow_mut().push(cmd.join(" "));

            match cmd.get(1).map(String::as_str) {
                Some("list-clients") => exec::Outcome::success("200\n"),
                Some("list-panes") => exec::Outcome::success(concat!(
                    "%1|||@1|||200|||sidebar|||0|||100|||1|||50|||50|||\n",
                    "%2|||@1|||200|||w1 · claude|||101|||49|||1|||50|||50|||\n",
                    "%3|||@1|||200|||w1 · diff|||151|||49|||1|||50|||50|||\n",
                )),
                _ => exec::Outcome::success(""),
            }
        }
    }

    fn vars<'a>(set: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
        move |name| {
            set.iter()
                .find(|(key, _)| *key == name)
                .map(|(_, val)| (*val).to_owned())
        }
    }

    #[rstest]
    #[case::default(&[], "workspaces")]
    #[case::named(&[("OVERBRIDGE_SESSION", "dev")], "dev")]
    #[case::render_stats_do_not_rename_it(&[("OVERBRIDGE_RENDER_STATS", "1")], "workspaces")]
    fn the_session_is_the_one_typescript_names(#[case] set: &[(&str, &str)], #[case] want: &str) {
        assert_eq!(session(&vars(set)), want);
    }

    #[rstest]
    #[case::subcommand(&["tmux", "list-panes", "-t", "x"], 12.34, true, r#"{"at":5,"who":"widths","kind":"tmux","sub":"list-panes","ms":12.3,"ok":true}"#)]
    #[case::whole_ms(&["tmux", "resize-pane"], 2.0, false, r#"{"at":5,"who":"widths","kind":"tmux","sub":"resize-pane","ms":2,"ok":false}"#)]
    #[case::config_flag(&["tmux", "-f", "c", "start-server"], 0.04, true, r#"{"at":5,"who":"widths","kind":"tmux","sub":"start-server","ms":0,"ok":true}"#)]
    #[case::bare(&["tmux"], 1.0, true, r#"{"at":5,"who":"widths","kind":"tmux","sub":"?","ms":1,"ok":true}"#)]
    fn a_meter_line_names_the_subcommand_and_never_the_arguments(
        #[case] cmd: &[&str],
        #[case] took_ms: f64,
        #[case] ok: bool,
        #[case] want: &str,
    ) {
        let cmd: Vec<String> = cmd.iter().map(|word| (*word).to_owned()).collect();

        assert_eq!(
            Metered::<&Tmux>::line(5, &cmd, took_ms, ok),
            format!("{want}\n")
        );
    }

    #[test]
    fn the_meter_file_is_the_variable_unless_empty() {
        assert_eq!(
            [
                meter_file(&vars(&[])),
                meter_file(&vars(&[("OVERBRIDGE_RENDER_STATS", "")])),
                meter_file(&vars(&[("OVERBRIDGE_RENDER_STATS", "/m")])),
            ],
            [None, None, Some(PathBuf::from("/m"))]
        );
    }

    #[test]
    fn a_metered_run_appends_one_line_per_tmux_call() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("stats");
        let tmux = Tmux(RefCell::new(Vec::new()));
        let metered = Metered {
            inner: &tmux,
            file: file.clone(),
        };
        let cmd = vec!["tmux".to_owned(), "list-clients".to_owned()];

        metered.run(&cmd);
        metered.run(&cmd);

        let text = std::fs::read_to_string(file).unwrap();

        assert_eq!(text.lines().count(), 2);
        assert!(
            text.lines()
                .all(|line| line.contains(r#""sub":"list-clients""#)),
            "{text}"
        );
    }

    #[test]
    fn a_wide_sidebar_is_resized_in_the_named_session() {
        let tmux = Tmux(RefCell::new(Vec::new()));

        tmux::Client::new(
            &tmux,
            tmux::Options {
                session: "dev".to_owned(),
                in_session: true,
                ..tmux::Options::default()
            },
        )
        .with_pause(|_| ())
        .fit_widths();
        let calls = tmux.0.borrow();

        assert_eq!(
            calls.first().map(String::as_str),
            Some("tmux list-clients -t =dev -F #{client_width}")
        );
        assert!(
            calls
                .iter()
                .any(|ch| ch.starts_with("tmux resize-pane -t %1 -x")),
            "{calls:?}"
        );
    }
}
