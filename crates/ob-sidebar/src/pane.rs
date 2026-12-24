//! What the running pane does with a chunk of input (`onData` and the key handlers of `SidebarPane` in `src/sidebar.ts`), pure over
//! a [`PaneHost`] that takes the side effects: going to a tab, spawning a command, the key bindings. The loop draws once per chunk.

use crate::entry::Entry;
use crate::footer::{BusyVerb, Footer, Prompt};
use crate::help::scroll_help;
use crate::input::{HelpStep, Input, ListLayout, Travel, commit_digit, help_key_step, step_for};
use crate::plan::{KillStep, StartPlan, kill_step, parse_start};
use crate::prompt::{PromptStep, prompt_chunk};

const NEW_KEY: &str = "n";
const KILL_KEY: &str = "d";
const NEXT_KEY: &str = "a";
const PERF_KEY: &str = "p";
const ARTIFACTS_KEY: &str = "A";
const REVIEW_KEY: &str = "R";
const FREEZE_KEY: &str = "z";
const SORT_KEY: &str = "s";
const GROUP_KEY: &str = "b";
const FOCUS_KEY: &str = "f";
const FOLD_KEY: &str = "c";
const LAYOUT_KEY: &str = "v";
const EXPAND_KEY: &str = " ";
const PERF_TAB: &str = "@perf";

/// Going to tabs.
pub trait TabHost {
    fn visit(&mut self, tab: &str);
    /// A click on a card: show the tab and focus its Claude pane.
    fn click(&mut self, tab: &str);
    fn travel(&mut self, way: Travel, list: &[Entry]);
    fn go_next(&mut self);
    fn is_orchestration(&self, tab: &str) -> bool;
}

/// The commands the pane's keys spawn; a method that can refuse returns the words the footer shows.
pub trait ActionHost {
    fn open_artifacts(&mut self) -> Option<String>;
    fn proposals_waiting(&mut self) -> bool;
    fn review(&mut self) -> Option<String>;
    fn freeze(&mut self);
    /// Begins removing this pane's workspace.
    fn kill(&mut self) -> Option<String>;
}

/// How the list is shown.
pub trait ViewHost {
    fn toggle_layout(&mut self);
    fn cycle_sort(&mut self);
    fn cycle_group(&mut self);
    fn toggle_focus(&mut self);
    /// Folds the group with this key to its first card, or opens it again.
    fn toggle_fold(&mut self, group: &str);
    fn reload_bindings(&mut self);
}

/// The new-workspace run and the root config's key bindings.
pub trait BindingHost {
    fn run_start(&mut self, repo: &str, id: &str);
    /// A key a binding takes: the footer it leaves, or none when it is not a binding.
    fn binding_press(&mut self, key: &str) -> Option<Footer>;
    /// The rest of a chunk typed into a binding's prompt: the footer it leaves.
    fn binding_feed(&mut self, inputs: &[Input]) -> Footer;
    /// Whether a binding is running, so its own run answers that it is busy.
    fn binding_busy(&self) -> bool;
}

/// What the pane asks of the world outside it.
pub trait PaneHost: TabHost + ActionHost + ViewHost + BindingHost {}

impl<T: TabHost + ActionHost + ViewHost + BindingHost> PaneHost for T {}

/// What the pane sees of the screen it last drew.
#[derive(Debug, Clone, Copy)]
pub struct Scene<'a> {
    pub list: &'a [Entry],
    /// This pane's own tab.
    pub own: &'a str,
    pub height: usize,
    pub layout: ListLayout<'a>,
    /// The repos this workspace holds, for a new workspace's id alone.
    pub holds: &'a [String],
    pub now_ms: f64,
}

/// Whether the pane carries on after a chunk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Chunk {
    Continue,
    Quit,
}

enum Feed {
    Next,
    Stop,
    Quit,
}

#[derive(Debug, Default)]
struct HelpPanel {
    open: bool,
    offset: usize,
    lines: usize,
    rows: usize,
}

/// The pane's own state: the footer, the held digit, the help panel and an armed kill.
#[derive(Debug, Default)]
pub struct Pane {
    footer: Footer,
    pending: String,
    expanded: bool,
    help: HelpPanel,
    kill_armed_at: Option<f64>,
}

fn error(message: impl Into<String>) -> Footer {
    Footer::Error {
        message: message.into(),
    }
}

fn is_key(input: &Input, wanted: &str) -> bool {
    matches!(input, Input::Key { key } if key == wanted)
}

impl Pane {
    /// The footer row shown under the list.
    #[must_use]
    pub const fn footer(&self) -> &Footer {
        &self.footer
    }

    /// Shows `footer`, as a finished start, freeze or binding does.
    pub fn show(&mut self, footer: Footer) {
        self.footer = footer;
    }

    /// A digit waiting for a second one; the loop commits it after its wait.
    #[must_use]
    pub fn pending(&self) -> &str {
        &self.pending
    }

    /// Whether Space has this pane's own card shown in full.
    #[must_use]
    pub const fn expanded(&self) -> bool {
        self.expanded
    }

    /// Whether the help panel is open, and how far it is scrolled.
    #[must_use]
    pub const fn help(&self) -> (bool, usize) {
        (self.help.open, self.help.offset)
    }

    /// After a draw: the help text's line count and the rows it was given, which its scroll follows.
    pub fn set_help_extent(&mut self, lines: usize, rows: usize) {
        self.help.lines = lines;
        self.help.rows = rows;
        self.help.offset = scroll_help(self.help.offset, 0, lines, rows);
    }

    const fn busy(&self) -> bool {
        matches!(self.footer, Footer::Busy { .. })
    }

    fn drop_pending(&mut self) {
        self.pending.clear();
    }

    fn hold(&mut self, digit: &str) {
        digit.clone_into(&mut self.pending);
    }

    /// One chunk of input (one terminal read).
    pub fn on_chunk(
        &mut self,
        inputs: &[Input],
        scene: &Scene<'_>,
        host: &mut dyn PaneHost,
    ) -> Chunk {
        for at in 0..inputs.len() {
            match self.feed(inputs, at, scene, host) {
                Feed::Next => {}
                Feed::Stop => break,
                Feed::Quit => return Chunk::Quit,
            }
        }

        Chunk::Continue
    }

    /// The digit held long enough: go to its tab. `focused` is the tab the multiplexer has focused.
    pub fn commit(&mut self, scene: &Scene<'_>, focused: Option<&str>, host: &mut dyn PaneHost) {
        let target = commit_digit(&self.pending, scene.list, scene.own, focused);

        self.drop_pending();

        if let Some(entry) = target.and_then(|index| scene.list.get(index)) {
            host.visit(&entry.tab);
        }
    }

    fn feed(
        &mut self,
        inputs: &[Input],
        at: usize,
        scene: &Scene<'_>,
        host: &mut dyn PaneHost,
    ) -> Feed {
        let Some(input) = inputs.get(at) else {
            return Feed::Stop;
        };

        if let Footer::Prompt { prompt } = self.footer.clone() {
            self.prompt_takes(&prompt, inputs.get(at..).unwrap_or_default(), scene, host);
            self.drop_pending();

            return Feed::Stop;
        }

        if self.footer_takes(input) {
            self.drop_pending();

            return Feed::Next;
        }

        if is_key(input, "q") || is_key(input, "ctrl-c") {
            return Feed::Quit;
        }

        if !is_key(input, KILL_KEY) {
            self.kill_armed_at = None;
        }

        self.press(input, scene, host);

        Feed::Next
    }

    /// An error or note ends at the next input; the new-workspace key opens its prompt. True when the footer took the input.
    fn footer_takes(&mut self, input: &Input) -> bool {
        if matches!(self.footer, Footer::Error { .. } | Footer::Note { .. }) {
            self.footer = Footer::Idle;
        }

        if !is_key(input, NEW_KEY) {
            return false;
        }

        if !self.busy() {
            self.footer = Footer::Prompt {
                prompt: Prompt::default(),
            };
        }

        true
    }

    fn prompt_takes(
        &mut self,
        prompt: &Prompt,
        rest: &[Input],
        scene: &Scene<'_>,
        host: &mut dyn PaneHost,
    ) {
        if prompt.binding.is_some() {
            self.footer = host.binding_feed(rest);

            return;
        }

        match prompt_chunk(prompt, rest) {
            PromptStep::Cancel => self.footer = Footer::Idle,
            PromptStep::Submit(done) => self.submit(&done, scene, host),
            PromptStep::Edit(edited) => self.footer = Footer::Prompt { prompt: edited },
        }
    }

    fn submit(&mut self, prompt: &Prompt, scene: &Scene<'_>, host: &mut dyn PaneHost) {
        match parse_start(prompt, scene.holds) {
            StartPlan::AskRepo { id } => {
                self.footer = Footer::Prompt {
                    prompt: Prompt {
                        id: Some(id),
                        ..Prompt::default()
                    },
                }
            }
            StartPlan::Invalid { message } => self.footer = error(message),
            StartPlan::Run { repo, id } => {
                self.footer = Footer::Busy {
                    id: id.clone(),
                    verb: None,
                };
                host.run_start(&repo, &id);
            }
        }
    }

    fn press(&mut self, input: &Input, scene: &Scene<'_>, host: &mut dyn PaneHost) {
        if self.help_step(input, scene, host) {
            return;
        }

        if let Input::Key { key } = input
            && (self.key_action(key, scene, host) || self.binding(key, host))
        {
            return;
        }

        self.follow(input, scene, host);
    }

    fn help_step(&mut self, input: &Input, scene: &Scene<'_>, host: &mut dyn PaneHost) -> bool {
        let step = help_key_step(self.help.open, input, scene.height);

        if step == HelpStep::Pass {
            return false;
        }

        self.drop_pending();

        if let HelpStep::Scroll(delta) = step {
            self.help.offset =
                scroll_help(self.help.offset, delta, self.help.lines, self.help.rows);

            return true;
        }

        self.help.open = step == HelpStep::Toggle && !self.help.open;
        self.help.offset = 0;

        if self.help.open {
            host.reload_bindings();
        }

        true
    }

    fn binding(&mut self, key: &str, host: &mut dyn PaneHost) -> bool {
        if self.busy() && !host.binding_busy() {
            return false;
        }

        let Some(footer) = host.binding_press(key) else {
            return false;
        };

        self.drop_pending();
        self.footer = footer;

        true
    }

    /// The sidebar's own keys, each run after the digit held is dropped. True when `key` is one.
    fn key_action(&mut self, key: &str, scene: &Scene<'_>, host: &mut dyn PaneHost) -> bool {
        let known = [
            NEXT_KEY,
            PERF_KEY,
            ARTIFACTS_KEY,
            REVIEW_KEY,
            FREEZE_KEY,
            KILL_KEY,
            SORT_KEY,
            GROUP_KEY,
            FOCUS_KEY,
            FOLD_KEY,
            LAYOUT_KEY,
            EXPAND_KEY,
        ];

        if !known.contains(&key) {
            return false;
        }

        self.drop_pending();

        match key {
            NEXT_KEY => host.go_next(),
            PERF_KEY => Self::go_perf(scene, host),
            ARTIFACTS_KEY => self.refused(host.open_artifacts()),
            REVIEW_KEY => self.review(scene, host),
            FREEZE_KEY => self.freeze(scene, host),
            KILL_KEY => self.kill(scene, host),
            SORT_KEY => host.cycle_sort(),
            GROUP_KEY => host.cycle_group(),
            FOCUS_KEY => host.toggle_focus(),
            FOLD_KEY => {
                if let Some(group) = scene
                    .list
                    .iter()
                    .find(|entry| entry.tab == scene.own)
                    .and_then(crate::lane::group_key)
                {
                    host.toggle_fold(group);
                }
            }
            LAYOUT_KEY => host.toggle_layout(),
            EXPAND_KEY => self.toggle_expanded(),
            _ => {}
        }

        true
    }

    fn refused(&mut self, refusal: Option<String>) {
        if let Some(message) = refusal {
            self.footer = error(message);
        }
    }

    fn go_perf(scene: &Scene<'_>, host: &mut dyn PaneHost) {
        if scene.own != PERF_TAB && scene.list.iter().any(|entry| entry.tab == PERF_TAB) {
            host.visit(PERF_TAB);
        }
    }

    fn review(&mut self, scene: &Scene<'_>, host: &mut dyn PaneHost) {
        if host.proposals_waiting() {
            let refusal = host.review();

            self.refused(refusal);
        } else {
            self.footer = error(format!("{} has no proposals waiting", scene.own));
        }
    }

    fn freeze(&mut self, scene: &Scene<'_>, host: &mut dyn PaneHost) {
        if self.busy() {
            return;
        }

        if host.is_orchestration(scene.own) {
            self.footer = error(format!(
                "{} is an orchestration tab. Only a workspace can be frozen",
                scene.own
            ));

            return;
        }

        self.footer = Footer::Busy {
            id: scene.own.to_owned(),
            verb: Some(BusyVerb::Freezing),
        };
        host.freeze();
    }

    fn kill(&mut self, scene: &Scene<'_>, host: &mut dyn PaneHost) {
        if self.busy() {
            return;
        }

        let step = kill_step(
            scene.own,
            host.is_orchestration(scene.own),
            self.kill_armed_at,
            scene.now_ms,
        );

        self.kill_armed_at = match &step {
            KillStep::Arm { armed_at_ms, .. } => Some(*armed_at_ms),
            KillStep::Refuse { .. } | KillStep::Kill => None,
        };

        match step {
            KillStep::Refuse { message } | KillStep::Arm { message, .. } => {
                self.footer = error(message);
            }
            KillStep::Kill => {
                let refusal = host.kill();

                self.refused(refusal);
            }
        }
    }

    fn toggle_expanded(&mut self) {
        if self.footer == Footer::Idle {
            self.expanded = !self.expanded;
        }
    }

    /// Moves by a click, an arrow, a digit or a history key.
    fn follow(&mut self, input: &Input, scene: &Scene<'_>, host: &mut dyn PaneHost) {
        let current = scene
            .list
            .iter()
            .position(|entry| entry.tab == scene.own)
            .and_then(|index| i64::try_from(index).ok())
            .unwrap_or(-1);
        let step = step_for(input, current, &scene.layout, &self.pending);

        self.hold(&step.pending);

        if let Some(entry) = step.clicked.and_then(|index| scene.list.get(index)) {
            host.click(&entry.tab);
        } else if let Some(way) = step.travel {
            host.travel(way, scene.list);
        } else if let Some(entry) = step.target.and_then(|index| scene.list.get(index)) {
            host.visit(&entry.tab);
        }
    }
}
