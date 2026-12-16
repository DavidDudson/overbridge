//! The tmux backend: `-F` formats for every value, window ids for every target (`tmuxMux` in `src/mux.ts`).

use crate::exec::{Exec, ExecResult};
use crate::layout::{TabFocus, TabSpec, tab_fill, tab_open};
use crate::widths::{PaneBox, ResizeStep, active_is_stale, plan_heights, plan_widths};

/// A pane as the multiplexer lists it. `id` is what `focus_pane` and `close_pane` take back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MuxPane {
    pub id: String,
    pub title: String,
    pub tab: String,
    pub exited: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Right,
    Down,
    Left,
}

impl Direction {
    /// tmux `split-window` flags for each direction a pane can open in.
    const fn flags(self) -> &'static [&'static str] {
        match self {
            Self::Down => &["-v"],
            Self::Left => &["-h", "-b"],
            Self::Right => &["-h"],
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewPane {
    /// The pane the new one opens beside.
    pub anchor: String,
    pub direction: Direction,
    pub title: String,
    pub cwd: String,
    /// Empty: the multiplexer's default shell.
    pub command: Vec<String>,
    /// Open as an overlay on top of the tab (a tmux popup) instead of a split.
    pub floating: bool,
    /// The new pane's share of the split, such as `75%`; unset splits evenly.
    pub size: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MuxResult {
    pub ok: bool,
    pub error: Option<String>,
}

impl MuxResult {
    pub const OK: Self = Self {
        ok: true,
        error: None,
    };

    fn failed(error: impl Into<String>) -> Self {
        Self {
            ok: false,
            error: Some(error.into()),
        }
    }

    fn of(r: &ExecResult) -> Self {
        if r.ok {
            Self::OK
        } else {
            Self::failed(if r.stderr.is_empty() {
                r.stdout.clone()
            } else {
                r.stderr.clone()
            })
        }
    }
}

/// Everything overbridge asks of the terminal multiplexer. Names are exact tab names; the backend does its own quoting
/// and parsing, so no other module knows tmux's command line or its output format.
pub trait Mux {
    /// Whether this process runs inside the multiplexer's session.
    fn in_session(&self) -> bool;
    /// The session's name, so two sessions never share a history.
    fn session_name(&self) -> &str;
    /// This process's own pane id, as `list_panes` reports it.
    fn own_pane_id(&self) -> Option<&str>;
    /// Tab names in the multiplexer's order; empty when it cannot say.
    fn tabs(&self) -> Vec<String>;
    /// The focused tab; none when it cannot say.
    fn current_tab(&self) -> Option<String>;
    /// Tab order and focused tab from one multiplexer call, for the shared view every pane polls.
    fn view(&self) -> (Vec<String>, Option<String>);
    /// Focus the tab `name`, and `pane` in it when given, in one step so the screen repaints once.
    fn go_to_tab(&self, name: &str, pane: Option<&str>) -> MuxResult;
    /// Close the tab named `name`, whichever tab has focus.
    fn close_tab(&self, name: &str) -> bool;
    /// Move the tab named `name` to position `index` (0-based), shifting the tabs between.
    fn move_tab(&self, name: &str, index: usize);
    fn list_panes(&self) -> Vec<MuxPane>;
    fn focus_pane(&self, id: &str) -> bool;
    fn close_pane(&self, id: &str) -> bool;
    /// Replace what pane `id` runs with `command`, keeping the pane, its title and its place.
    fn respawn_pane(&self, id: &str, command: &[String]) -> bool;
    /// Record the content rows pane `id` wants.
    fn set_pane_rows(&self, id: &str, rows: u32) -> bool;
    /// Type `text` into pane `id` as one paste, then press Enter, as if the user had sent it.
    fn send_text(&self, id: &str, text: &str) -> bool;
    fn new_pane(&self, req: &NewPane) -> bool;
    fn session_exists(&self, name: &str) -> bool;
    /// Whether the CLI reaches session `name` and it is running.
    fn session_running(&self, name: &str) -> bool;
    fn kill_session(&self, name: &str);
    /// The command that attaches to `name`.
    fn attach_command(&self, name: &str) -> Vec<String>;
    /// The command that creates the session `name` from the generated `layout` file and attaches to it.
    fn create_command(&self, name: &str, layout: &str) -> Vec<String>;
}

/// Opening a workspace's tab and keeping the layout's widths and heights, apart from `Mux` so each trait stays small.
pub trait TabLayout {
    /// Open `spec` as a new tab of the session and fill its panes, in one spawn for the fill and the focus.
    fn open_tab(&self, spec: &TabSpec, focus: TabFocus) -> MuxResult;
    /// Bring every tab's widths and panel heights back to the layout, pass by pass until tmux has applied them.
    fn fit_widths(&self);
    /// Set the panels' heights to the rows they asked for; false with no attached client.
    fn fit_heights(&self) -> bool;
}

/// Between the fields of one `-F` row; pane titles contain spaces and dots, so a space would not do.
const SEP: &str = "|||";

#[allow(
    clippy::literal_string_with_formatting_args,
    reason = "a tmux -F format, not a Rust one"
)]
const CLIENT_WIDTH_FORMAT: &str = "#{client_width}";

/// Pause between `fit_widths` passes, so tmux has applied a resize before the widths are read again.
pub const FIT_PAUSE_MS: u64 = 150;

/// The most passes `fit_widths` makes.
pub const FIT_MAX_PASSES: usize = 8;

/// Pause between a paste and its Enter, so the agent's TUI has taken the paste in before it is submitted.
pub const SEND_PAUSE_MS: u64 = 150;

#[derive(Debug, Clone, Default)]
pub struct TmuxOptions {
    pub session: String,
    /// Whether `TMUX` is set in this process's environment.
    pub in_session: bool,
    /// `TMUX_PANE`.
    pub own_pane: Option<String>,
    /// The tmux config `create_command` starts the server with.
    pub conf: Option<String>,
}

pub struct TmuxMux<E> {
    exec: E,
    opts: TmuxOptions,
    pause: Box<dyn Fn(u64)>,
}

impl<E> std::fmt::Debug for TmuxMux<E> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TmuxMux")
            .field("opts", &self.opts)
            .finish_non_exhaustive()
    }
}

/// `a b` as `'a b'`: bare when every character is safe, else single-quoted with inner quotes escaped.
pub fn shell_quote(arg: &str) -> String {
    let safe = !arg.is_empty()
        && arg
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "_@%+=:,./-".contains(c));

    if safe {
        arg.to_owned()
    } else {
        format!("'{}'", arg.replace('\'', "'\\''"))
    }
}

pub(crate) fn quote_all(command: &[String]) -> String {
    command
        .iter()
        .map(|a| shell_quote(a))
        .collect::<Vec<_>>()
        .join(" ")
}

/// Joins tmux commands into one argv with `;` between them, so one process runs them all and stops at the first failure.
fn chain(cmds: &[Vec<String>]) -> Vec<String> {
    cmds.iter()
        .enumerate()
        .flat_map(|(i, c)| {
            (i > 0)
                .then(|| ";".to_owned())
                .into_iter()
                .chain(c.iter().cloned())
        })
        .collect()
}

pub(crate) fn strings(parts: &[&str]) -> Vec<String> {
    parts.iter().map(|p| (*p).to_owned()).collect()
}

fn lines(text: &str) -> Vec<&str> {
    text.split('\n')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect()
}

struct Window {
    id: String,
    name: String,
    active: bool,
}

impl<E: Exec> TmuxMux<E> {
    pub fn new(exec: E, opts: TmuxOptions) -> Self {
        Self {
            exec,
            opts,
            pause: Box::new(|ms| {
                #[allow(
                    clippy::disallowed_methods,
                    reason = "the agent's TUI needs real time to take a paste in before Enter; tests inject a no-op"
                )]
                std::thread::sleep(std::time::Duration::from_millis(ms));
            }),
        }
    }

    /// Replace the pause between a paste and its Enter; tests pass one that never sleeps.
    #[must_use]
    pub fn with_pause(mut self, pause: impl Fn(u64) + 'static) -> Self {
        self.pause = Box::new(pause);
        self
    }

    fn tmux(&self, args: &[&str]) -> ExecResult {
        self.exec.run(
            &std::iter::once("tmux")
                .chain(args.iter().copied())
                .map(str::to_owned)
                .collect::<Vec<_>>(),
        )
    }

    fn tmux_owned(&self, args: &[String]) -> ExecResult {
        self.exec.run(
            &std::iter::once("tmux".to_owned())
                .chain(args.iter().cloned())
                .collect::<Vec<_>>(),
        )
    }

    fn target(&self) -> String {
        format!("={}", self.opts.session)
    }

    fn window_rows(&self) -> Option<Vec<Window>> {
        let format = format!("#{{window_id}}{SEP}#{{window_name}}{SEP}#{{window_active}}");
        let r = self.tmux(&["list-windows", "-t", &self.target(), "-F", &format]);

        r.ok.then(|| {
            lines(&r.stdout)
                .into_iter()
                .map(|l| {
                    let mut f = l.split(SEP);
                    Window {
                        id: f.next().unwrap_or("").to_owned(),
                        name: f.next().unwrap_or("").to_owned(),
                        active: f.next() == Some("1"),
                    }
                })
                .collect()
        })
    }

    fn windows(&self) -> Vec<Window> {
        self.window_rows().unwrap_or_default()
    }

    /// Windows are addressed by id: a name starting with `@` (an orchestration tab) reads as a window id even after `=`.
    fn window_id(&self, name: &str) -> Option<String> {
        self.windows()
            .into_iter()
            .find(|w| w.name == name)
            .map(|w| w.id)
    }

    /// The attached client's width and every pane of the session; none with no client yet (its attach runs the fit again).
    fn read_boxes(&self) -> Option<(i64, Vec<PaneBox>)> {
        let c = self.tmux(&[
            "list-clients",
            "-t",
            &self.target(),
            "-F",
            CLIENT_WIDTH_FORMAT,
        ]);
        let client_width = if c.ok {
            lines(&c.stdout)
                .into_iter()
                .filter_map(|l| l.parse::<i64>().ok())
                .max()
                .unwrap_or(0)
        } else {
            0
        };

        if client_width == 0 {
            return None;
        }

        let format = [
            "#{pane_id}",
            "#{window_id}",
            "#{window_width}",
            "#{pane_title}",
            "#{pane_left}",
            "#{pane_width}",
            "#{window_active}",
            "#{window_height}",
            "#{pane_height}",
            "#{@rows}",
        ]
        .join(SEP);
        let r = self.tmux(&["list-panes", "-s", "-t", &self.target(), "-F", &format]);

        if !r.ok {
            return None;
        }

        let boxes = lines(&r.stdout)
            .into_iter()
            .map(|l| {
                let mut f = l.split(SEP);
                let mut text = || f.next().unwrap_or("").to_owned();
                let (id, window, window_width, title) = (text(), text(), text(), text());
                let (left, width, active) = (text(), text(), text());
                let (window_height, height, rows) = (text(), text(), text());
                let num = |s: &str| s.parse::<i64>().unwrap_or(0);

                PaneBox {
                    id,
                    window,
                    window_width: num(&window_width),
                    title,
                    left: num(&left),
                    width: num(&width),
                    active: Some(active == "1"),
                    window_height: Some(num(&window_height)),
                    height: Some(num(&height)),
                    want_rows: rows.parse::<i64>().ok(),
                }
            })
            .collect();

        Some((client_width, boxes))
    }

    /// One call for the steps; one that fails (a pane that just closed) ends the chain, so the rest run one by one.
    fn apply_steps(&self, steps: &[ResizeStep]) {
        let resizes: Vec<Vec<String>> = steps
            .iter()
            .map(|s| match s {
                ResizeStep::Width { id, width } => {
                    strings(&["resize-pane", "-t", id, "-x", &width.to_string()])
                }
                ResizeStep::Height { id, height } => {
                    strings(&["resize-pane", "-t", id, "-y", &height.to_string()])
                }
            })
            .collect();

        if !resizes.is_empty() && !self.tmux_owned(&chain(&resizes)).ok {
            for r in &resizes {
                self.tmux_owned(r);
            }
        }
    }

    fn swap(&self, id: &str, with: &str) -> ExecResult {
        self.tmux(&["swap-window", "-d", "-s", id, "-t", with])
    }
}

impl<E: Exec> TabLayout for TmuxMux<E> {
    fn open_tab(&self, spec: &TabSpec, focus: TabFocus) -> MuxResult {
        let opened = self.tmux_owned(&tab_open(&self.opts.session, spec, false, true));

        if !opened.ok {
            return MuxResult::of(&opened);
        }

        let id = opened.stdout.trim().to_owned();
        let mut fill = tab_fill(&id, spec);

        // the whole fill (and the focus) is one tmux call: a process per split, title and border costs a spawn each
        if focus == TabFocus::Foreground {
            fill.push(strings(&["select-window", "-t", &id]));
        }

        MuxResult::of(&self.tmux_owned(&chain(&fill)))
    }

    fn fit_widths(&self) {
        let mut previous: Option<Vec<ResizeStep>> = None;

        for _ in 0..FIT_MAX_PASSES {
            let Some((client_width, boxes)) = self.read_boxes() else {
                return;
            };
            let mut steps = plan_widths(&boxes, Some(client_width));
            steps.extend(plan_heights(&boxes, Some(client_width)));
            self.apply_steps(&steps);

            // done once nothing was set and the shown window is as wide as the client; else look again after tmux applies it
            if steps.is_empty() && !active_is_stale(&boxes, client_width) {
                return;
            }

            // the same steps again: tmux cannot give a pane that size, so another pass changes nothing
            if !steps.is_empty() && previous.as_ref() == Some(&steps) {
                return;
            }

            previous = Some(steps);
            (self.pause)(FIT_PAUSE_MS);
        }
    }

    fn fit_heights(&self) -> bool {
        let Some((client_width, boxes)) = self.read_boxes() else {
            return false;
        };

        self.apply_steps(&plan_heights(&boxes, Some(client_width)));
        true
    }
}

impl<E: Exec> Mux for TmuxMux<E> {
    fn in_session(&self) -> bool {
        self.opts.in_session
    }

    fn session_name(&self) -> &str {
        &self.opts.session
    }

    fn own_pane_id(&self) -> Option<&str> {
        self.opts.own_pane.as_deref()
    }

    fn tabs(&self) -> Vec<String> {
        self.windows().into_iter().map(|w| w.name).collect()
    }

    fn view(&self) -> (Vec<String>, Option<String>) {
        let Some(all) = self.window_rows() else {
            return (Vec::new(), None);
        };
        let focused = all.iter().find(|w| w.active).map(|w| w.name.clone());

        (all.into_iter().map(|w| w.name).collect(), focused)
    }

    fn current_tab(&self) -> Option<String> {
        let r = self.tmux(&[
            "display-message",
            "-p",
            "-t",
            &format!("={}:", self.opts.session),
            "#{window_name}",
        ]);
        let name = r.stdout.trim();

        (r.ok && !name.is_empty()).then(|| name.to_owned())
    }

    fn go_to_tab(&self, name: &str, pane: Option<&str>) -> MuxResult {
        let Some(id) = self.window_id(name) else {
            return MuxResult::failed(format!("no tab {name}"));
        };

        // one tmux call with `;` between the commands: separate processes repaint the screen once each, which flickers
        let Some(pane) = pane else {
            return MuxResult::of(&self.tmux(&["select-window", "-t", &id]));
        };

        if self
            .tmux(&["select-window", "-t", &id, ";", "select-pane", "-t", pane])
            .ok
        {
            return MuxResult::OK;
        }

        // a stale pane id must not undo the switch: go to the tab alone
        MuxResult::of(&self.tmux(&["select-window", "-t", &id]))
    }

    fn close_tab(&self, name: &str) -> bool {
        self.window_id(name)
            .is_some_and(|id| self.tmux(&["kill-window", "-t", &id]).ok)
    }

    fn move_tab(&self, name: &str, index: usize) {
        let order: Vec<String> = self.windows().into_iter().map(|w| w.id).collect();
        let Some(id) = self.window_id(name) else {
            return;
        };
        let Some(start) = order.iter().position(|o| *o == id) else {
            return;
        };

        let swaps: Vec<Vec<String>> = (index + 1..=start)
            .rev()
            .filter_map(|at| order.get(at - 1))
            .map(|before| strings(&["swap-window", "-d", "-s", &id, "-t", before]))
            .collect();

        if swaps.is_empty() || self.tmux_owned(&chain(&swaps)).ok {
            return;
        }

        // a window closed mid-batch and tmux skipped the rest: read the order as it is now and finish from there, one swap at a time
        let mut live: Vec<String> = self.windows().into_iter().map(|w| w.id).collect();
        let Some(mut at) = live.iter().position(|o| *o == id) else {
            return;
        };

        while at > index {
            let Some(before) = live.get(at - 1).cloned() else {
                return;
            };
            self.swap(&id, &before);
            live.swap(at - 1, at);
            at -= 1;
        }
    }

    fn list_panes(&self) -> Vec<MuxPane> {
        let format = [
            "#{pane_id}",
            "#{window_name}",
            "#{pane_title}",
            "#{pane_dead}",
        ]
        .join(SEP);
        let r = self.tmux(&["list-panes", "-s", "-t", &self.target(), "-F", &format]);

        if !r.ok {
            return Vec::new();
        }

        lines(&r.stdout)
            .into_iter()
            .map(|l| {
                let mut f = l.split(SEP);
                MuxPane {
                    id: f.next().unwrap_or("").to_owned(),
                    tab: f.next().unwrap_or("").to_owned(),
                    title: f.next().unwrap_or("").to_owned(),
                    exited: f.next() == Some("1"),
                }
            })
            .collect()
    }

    fn focus_pane(&self, id: &str) -> bool {
        self.tmux(&["select-window", "-t", id]).ok && self.tmux(&["select-pane", "-t", id]).ok
    }

    fn close_pane(&self, id: &str) -> bool {
        self.tmux(&["kill-pane", "-t", id]).ok
    }

    fn respawn_pane(&self, id: &str, command: &[String]) -> bool {
        self.tmux(&["respawn-pane", "-k", "-t", id, &quote_all(command)])
            .ok
    }

    fn set_pane_rows(&self, id: &str, rows: u32) -> bool {
        self.tmux(&["set-option", "-p", "-t", id, "@rows", &rows.to_string()])
            .ok
    }

    fn send_text(&self, id: &str, text: &str) -> bool {
        if !self.tmux(&["send-keys", "-t", id, "-l", "--", text]).ok {
            return false;
        }

        (self.pause)(SEND_PAUSE_MS);
        self.tmux(&["send-keys", "-t", id, "Enter"]).ok
    }

    fn new_pane(&self, req: &NewPane) -> bool {
        if req.floating {
            return self
                .tmux(&[
                    "display-popup",
                    "-E",
                    "-w",
                    "90%",
                    "-h",
                    "90%",
                    "-T",
                    &req.title,
                    "-d",
                    &req.cwd,
                    &quote_all(&req.command),
                ])
                .ok;
        }

        let mut args = strings(&["split-window", "-P", "-F", "#{pane_id}", "-t", &req.anchor]);
        args.extend(req.direction.flags().iter().map(|f| (*f).to_owned()));

        if let Some(size) = &req.size {
            args.extend(strings(&["-l", size]));
        }

        args.extend(strings(&["-c", &req.cwd]));

        if !req.command.is_empty() {
            args.push(quote_all(&req.command));
        }

        let r = self.tmux_owned(&args);

        if !r.ok {
            return false;
        }

        self.tmux(&["select-pane", "-t", r.stdout.trim(), "-T", &req.title]);
        true
    }

    fn session_exists(&self, name: &str) -> bool {
        self.tmux(&["has-session", "-t", &format!("={name}")]).ok
    }

    /// `has-session` also fails with no server running, which means the session is not running either.
    fn session_running(&self, name: &str) -> bool {
        self.session_exists(name)
    }

    fn kill_session(&self, name: &str) {
        self.tmux(&["kill-session", "-t", &format!("={name}")]);
    }

    fn attach_command(&self, name: &str) -> Vec<String> {
        strings(&["tmux", "attach-session", "-t", &format!("={name}")])
    }

    fn create_command(&self, name: &str, layout: &str) -> Vec<String> {
        let mut cmd = strings(&["tmux"]);

        if let Some(conf) = &self.opts.conf {
            cmd.extend(strings(&["-f", conf]));
        }

        cmd.extend(strings(&[
            "start-server",
            ";",
            "source-file",
            layout,
            ";",
            "attach-session",
            "-t",
            &format!("={name}"),
        ]));
        cmd
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use std::cell::RefCell;
    use std::collections::VecDeque;
    use std::rc::Rc;

    /// Records every call and answers from a queue (the default answer is success with no output).
    #[derive(Clone, Default)]
    struct Fake {
        calls: Rc<RefCell<Vec<Vec<String>>>>,
        answers: Rc<RefCell<VecDeque<ExecResult>>>,
    }

    impl Fake {
        fn answering(answers: Vec<ExecResult>) -> Self {
            Self {
                answers: Rc::new(RefCell::new(answers.into())),
                ..Self::default()
            }
        }

        fn calls(&self) -> Vec<String> {
            self.calls.borrow().iter().map(|c| c.join(" ")).collect()
        }
    }

    impl Exec for Fake {
        fn run(&self, cmd: &[String]) -> ExecResult {
            self.calls.borrow_mut().push(cmd.to_vec());
            self.answers
                .borrow_mut()
                .pop_front()
                .unwrap_or_else(|| ExecResult::success(""))
        }
    }

    fn mux(fake: &Fake) -> TmuxMux<Fake> {
        TmuxMux::new(
            fake.clone(),
            TmuxOptions {
                session: "ob".to_owned(),
                in_session: true,
                own_pane: Some("%1".to_owned()),
                conf: Some("/m/tmux.conf".to_owned()),
            },
        )
        .with_pause(|_| {})
    }

    const WINDOWS: &str = "@1|||@root|||0\n@2|||a|||1\n@3|||b|||0\n";

    #[test]
    fn view_is_one_spawn_with_tabs_and_focus() {
        let fake = Fake::answering(vec![ExecResult::success(WINDOWS)]);
        let (tabs, focused) = mux(&fake).view();

        assert_eq!(
            (tabs, focused),
            (
                vec!["@root".to_owned(), "a".to_owned(), "b".to_owned()],
                Some("a".to_owned())
            )
        );
        assert_eq!(
            fake.calls(),
            vec!["tmux list-windows -t =ob -F #{window_id}|||#{window_name}|||#{window_active}"]
        );
    }

    #[test]
    fn view_without_a_session_is_empty() {
        let fake = Fake::answering(vec![ExecResult::failure("no server")]);
        assert_eq!(mux(&fake).view(), (Vec::new(), None));
    }

    #[test]
    fn go_to_tab_uses_the_window_id_in_one_call() {
        let fake = Fake::answering(vec![ExecResult::success(WINDOWS), ExecResult::success("")]);
        assert_eq!(mux(&fake).go_to_tab("a", Some("%7")), MuxResult::OK);
        assert_eq!(
            fake.calls().get(1).map(String::as_str),
            Some("tmux select-window -t @2 ; select-pane -t %7")
        );
    }

    #[test]
    fn a_stale_pane_still_switches_the_tab() {
        let fake = Fake::answering(vec![
            ExecResult::success(WINDOWS),
            ExecResult::failure("no pane"),
            ExecResult::success(""),
        ]);
        assert_eq!(mux(&fake).go_to_tab("a", Some("%99")), MuxResult::OK);
        assert_eq!(
            fake.calls().get(2).map(String::as_str),
            Some("tmux select-window -t @2")
        );
    }

    #[test]
    fn an_unknown_tab_is_an_error() {
        let fake = Fake::answering(vec![ExecResult::success(WINDOWS)]);
        assert_eq!(
            mux(&fake).go_to_tab("zzz", None),
            MuxResult::failed("no tab zzz")
        );
    }

    #[test]
    fn move_tab_swaps_down_to_the_index_in_one_call() {
        let fake = Fake::answering(vec![
            ExecResult::success(WINDOWS),
            ExecResult::success(WINDOWS),
        ]);
        mux(&fake).move_tab("b", 0);
        assert_eq!(
            fake.calls().get(2).map(String::as_str),
            Some("tmux swap-window -d -s @3 -t @2 ; swap-window -d -s @3 -t @1")
        );
    }

    #[test]
    fn move_tab_finishes_one_swap_at_a_time_when_the_batch_fails() {
        let fake = Fake::answering(vec![
            ExecResult::success(WINDOWS),
            ExecResult::success(WINDOWS),
            ExecResult::failure("gone"),
            ExecResult::success("@1|||@root|||0\n@3|||b|||0\n"),
        ]);
        mux(&fake).move_tab("b", 0);
        assert_eq!(
            fake.calls().get(4).map(String::as_str),
            Some("tmux swap-window -d -s @3 -t @1")
        );
        assert_eq!(fake.calls().len(), 5);
    }

    #[test]
    fn list_panes_parses_titles_with_spaces() {
        let fake = Fake::answering(vec![ExecResult::success(
            "%1|||a|||w · diff 1.2|||0\n%2|||b|||t|||1\n",
        )]);
        assert_eq!(
            mux(&fake).list_panes(),
            vec![
                MuxPane {
                    id: "%1".to_owned(),
                    tab: "a".to_owned(),
                    title: "w · diff 1.2".to_owned(),
                    exited: false
                },
                MuxPane {
                    id: "%2".to_owned(),
                    tab: "b".to_owned(),
                    title: "t".to_owned(),
                    exited: true
                },
            ]
        );
        assert_eq!(
            fake.calls(),
            vec![
                "tmux list-panes -s -t =ob -F #{pane_id}|||#{window_name}|||#{pane_title}|||#{pane_dead}"
            ]
        );
    }

    fn tab() -> TabSpec {
        let pane = |name: &str, cwd: &str, cmd: &str| crate::layout::PaneSpec {
            name: name.to_owned(),
            cwd: cwd.to_owned(),
            command: strings(&[cmd]),
            size: None,
            frame: false,
            percent: None,
        };

        TabSpec {
            name: "w".to_owned(),
            focus: true,
            sidebar: pane("sidebar", "/s", "sb"),
            top: None,
            main: pane("w · claude", "/w", "claude"),
            side: None,
            turns: None,
        }
    }

    const FILL: &str = "tmux select-pane -t @5 -T w · claude ; split-window -f -b -h -l 25% -t @5 -c /s sb ; select-pane -t @5 -T sidebar";

    #[rstest]
    #[case::background(TabFocus::Background, FILL.to_owned())]
    #[case::foreground(TabFocus::Foreground, format!("{FILL} ; select-window -t @5"))]
    fn open_tab_is_two_spawns(#[case] focus: TabFocus, #[case] fill: String) {
        let fake = Fake::answering(vec![ExecResult::success("@5\n")]);

        assert_eq!(mux(&fake).open_tab(&tab(), focus), MuxResult::OK);
        assert_eq!(
            fake.calls(),
            vec![
                "tmux new-window -d -P -F #{window_id} -t ob: -n w -c /w claude".to_owned(),
                fill
            ]
        );
    }

    #[test]
    fn a_tab_that_fails_to_open_is_not_filled() {
        let fake = Fake::answering(vec![ExecResult::failure("no server")]);

        assert_eq!(
            mux(&fake).open_tab(&tab(), TabFocus::Background),
            MuxResult::failed("no server")
        );
        assert_eq!(fake.calls().len(), 1);
    }

    const CLIENT: &str = "100\n";
    const SIDEBAR_20: &str = "%1|||@1|||100|||sidebar|||0|||20|||1|||40|||40|||\n";
    const SIDEBAR_25: &str = "%1|||@1|||100|||sidebar|||0|||25|||1|||40|||40|||\n";
    const LIST_CLIENTS: &str = "tmux list-clients -t =ob -F #{client_width}";
    const LIST_PANES: &str = "tmux list-panes -s -t =ob -F #{pane_id}|||#{window_id}|||#{window_width}|||#{pane_title}|||#{pane_left}|||#{pane_width}|||#{window_active}|||#{window_height}|||#{pane_height}|||#{@rows}";

    fn fitting(answers: &[&str]) -> (Fake, Rc<RefCell<Vec<u64>>>, TmuxMux<Fake>) {
        let fake = Fake::answering(answers.iter().map(|a| ExecResult::success(a)).collect());
        let pauses = Rc::new(RefCell::new(Vec::new()));
        let seen = Rc::clone(&pauses);
        let m = mux(&fake).with_pause(move |ms| seen.borrow_mut().push(ms));

        (fake, pauses, m)
    }

    #[test]
    fn fit_widths_looks_again_after_a_resize() {
        let (fake, pauses, m) = fitting(&[CLIENT, SIDEBAR_20, "", CLIENT, SIDEBAR_25]);
        m.fit_widths();

        assert_eq!(
            fake.calls(),
            vec![
                LIST_CLIENTS,
                LIST_PANES,
                "tmux resize-pane -t %1 -x 25",
                LIST_CLIENTS,
                LIST_PANES,
            ]
        );
        assert_eq!(*pauses.borrow(), vec![150]);
    }

    #[test]
    fn fit_widths_stops_when_a_pass_repeats_the_last() {
        let (fake, _, m) = fitting(&[CLIENT, SIDEBAR_20, "", CLIENT, SIDEBAR_20, ""]);
        m.fit_widths();

        assert_eq!(fake.calls().len(), 6);
    }

    #[test]
    fn fit_widths_with_no_client_reads_once_and_never_pauses() {
        let (fake, pauses, m) = fitting(&[""]);
        m.fit_widths();

        assert_eq!(fake.calls().len(), 1);
        assert!(pauses.borrow().is_empty());
        assert!(!mux(&Fake::answering(vec![ExecResult::success("")])).fit_heights());
    }

    #[test]
    fn send_text_pastes_pauses_then_presses_enter() {
        let fake = Fake::default();
        let pauses = Rc::new(RefCell::new(Vec::new()));
        let seen = Rc::clone(&pauses);
        let m = mux(&fake).with_pause(move |ms| seen.borrow_mut().push(ms));

        assert!(m.send_text("%3", "hello world"));
        assert_eq!(
            fake.calls(),
            vec![
                "tmux send-keys -t %3 -l -- hello world",
                "tmux send-keys -t %3 Enter"
            ]
        );
        assert_eq!(*pauses.borrow(), vec![150]);
    }

    #[test]
    fn a_failed_paste_sends_no_enter() {
        let fake = Fake::answering(vec![ExecResult::failure("no pane")]);
        assert!(!mux(&fake).send_text("%3", "x"));
        assert_eq!(fake.calls().len(), 1);
    }

    #[test]
    fn respawn_quotes_each_argument() {
        let fake = Fake::default();
        assert!(mux(&fake).respawn_pane("%3", &strings(&["ob", "diff", "a b", "it's"])));
        assert_eq!(
            fake.calls(),
            vec!["tmux respawn-pane -k -t %3 ob diff 'a b' 'it'\\''s'"]
        );
    }

    fn pane(direction: Direction, floating: bool, size: Option<&str>, command: &[&str]) -> NewPane {
        NewPane {
            anchor: "%3".to_owned(),
            direction,
            title: "w · diff".to_owned(),
            cwd: "/d".to_owned(),
            command: strings(command),
            floating,
            size: size.map(str::to_owned),
        }
    }

    #[rstest]
    #[case::popup(pane(Direction::Right, true, None, &["ob", "diff", "a b"]), "tmux display-popup -E -w 90% -h 90% -T w · diff -d /d ob diff 'a b'")]
    #[case::split_right(pane(Direction::Right, false, None, &["ob", "shell"]), "tmux split-window -P -F #{pane_id} -t %3 -h -c /d ob shell")]
    #[case::split_left_sized(pane(Direction::Left, false, Some("75%"), &["ob", "panel"]), "tmux split-window -P -F #{pane_id} -t %3 -h -b -l 75% -c /d ob panel")]
    #[case::default_shell(pane(Direction::Down, false, None, &[]), "tmux split-window -P -F #{pane_id} -t %3 -v -c /d")]
    fn new_pane_command_line(#[case] req: NewPane, #[case] first_call: &str) {
        let fake = Fake::answering(vec![ExecResult::success("%9\n")]);
        assert!(mux(&fake).new_pane(&req));
        assert_eq!(fake.calls().first().map(String::as_str), Some(first_call));
    }

    #[test]
    fn a_split_gets_its_title_after_it_opens() {
        let fake = Fake::answering(vec![ExecResult::success("%9\n")]);
        assert!(mux(&fake).new_pane(&pane(Direction::Right, false, None, &["x"])));
        assert_eq!(
            fake.calls().get(1).map(String::as_str),
            Some("tmux select-pane -t %9 -T w · diff")
        );
    }

    #[test]
    fn session_commands() {
        let fake = Fake::default();
        let m = mux(&fake);

        assert_eq!(
            m.attach_command("ob"),
            strings(&["tmux", "attach-session", "-t", "=ob"])
        );
        assert_eq!(
            m.create_command("ob", "/m/layout.tmux"),
            strings(&[
                "tmux",
                "-f",
                "/m/tmux.conf",
                "start-server",
                ";",
                "source-file",
                "/m/layout.tmux",
                ";",
                "attach-session",
                "-t",
                "=ob"
            ])
        );
        assert!(m.session_running("ob"));
        m.kill_session("ob");
        assert_eq!(
            fake.calls(),
            vec!["tmux has-session -t =ob", "tmux kill-session -t =ob"]
        );
    }

    #[rstest]
    #[case("plain", "plain")]
    #[case("a/b-c_d.e:f,g=h+i%j@k", "a/b-c_d.e:f,g=h+i%j@k")]
    #[case("a b", "'a b'")]
    #[case("it's", "'it'\\''s'")]
    #[case("", "''")]
    #[case("$HOME", "'$HOME'")]
    fn quoting(#[case] arg: &str, #[case] expected: &str) {
        assert_eq!(shell_quote(arg), expected);
    }
}
