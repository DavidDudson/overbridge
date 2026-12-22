//! The world one sidebar pane lives in: its tab moves, action keys, views, bindings, poll, draw and reports in one value
//! (`SidebarPane` of `src/sidebar.ts`).

use ob_mux::tmux::Mux;
use ob_sidebar::{
    ActionHost, BindingHost, CardView, Entry, Extras, Footer, HelpGroup, Input, Judge, Model,
    Source, TabHost, Travel, ViewHost,
};
use serde_json::{Value, json};

use crate::actions::MuxActions;
use crate::app::{Look, Looks, Poll, Settled};
use crate::bindings::MuxBindings;
use crate::diff_seed::DiffSeeder;
use crate::digits::Digits;
use crate::drawing::Drawing;
use crate::polling::Polling;
use crate::tabs::MuxTabs;
use crate::throttle::Throttle;
use crate::views::Views;

/// The parts of a sidebar's world, each built from its own readers.
pub struct Parts<'a, So, Ju, Ex> {
    pub mux: &'a dyn Mux,
    pub own: String,
    pub tabs: MuxTabs<'a>,
    pub actions: MuxActions<'a>,
    pub bindings: MuxBindings<'a>,
    pub views: Views,
    pub polling: Polling<'a, So, Ju, Ex>,
    pub throttle: Throttle<'a>,
    pub drawing: Drawing<'a>,
    pub diff: DiffSeeder<'a>,
    pub digits: Digits,
}

impl<So, Ju, Ex> std::fmt::Debug for Parts<'_, So, Ju, Ex> {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("Parts")
            .field("own", &self.own)
            .finish_non_exhaustive()
    }
}

/// One sidebar's world: every host the pane asks of, answered by its part.
pub struct Sidebar<'a, So, Ju, Ex> {
    parts: Parts<'a, So, Ju, Ex>,
}

impl<So, Ju, Ex> std::fmt::Debug for Sidebar<'_, So, Ju, Ex> {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("Sidebar")
            .field("own", &self.parts.own)
            .finish_non_exhaustive()
    }
}

impl<'a, So, Ju, Ex> Sidebar<'a, So, Ju, Ex> {
    #[must_use]
    pub const fn new(parts: Parts<'a, So, Ju, Ex>) -> Self {
        Self { parts }
    }
}

impl<So, Ju, Ex> Sidebar<'_, So, Ju, Ex> {
    /// The focused sidebar's numbering is the one the user's keys follow; an unknown focus keeps the last file.
    fn publish_digits(&self, model: &Model<Value>) {
        if self.parts.mux.view().1.as_deref() == Some(self.parts.own.as_str()) {
            self.parts.digits.publish(&model.list);
        }
    }
}

impl<So, Ju, Ex> TabHost for Sidebar<'_, So, Ju, Ex> {
    fn visit(&mut self, tab: &str) {
        self.parts.tabs.visit(tab);
    }

    fn click(&mut self, tab: &str) {
        self.parts.tabs.click(tab);
    }

    fn travel(&mut self, way: Travel, list: &[Entry]) {
        self.parts.tabs.travel(way, list);
    }

    fn go_next(&mut self) {
        self.parts.tabs.go_next();
    }

    fn is_orchestration(&self, tab: &str) -> bool {
        self.parts.tabs.is_orchestration(tab)
    }
}

impl<So, Ju, Ex> ActionHost for Sidebar<'_, So, Ju, Ex> {
    fn open_artifacts(&mut self) -> Option<String> {
        self.parts.actions.open_artifacts()
    }

    fn proposals_waiting(&mut self) -> bool {
        self.parts.actions.proposals_waiting()
    }

    fn review(&mut self) -> Option<String> {
        self.parts.actions.review()
    }

    fn freeze(&mut self) {
        self.parts.actions.freeze();
    }

    fn kill(&mut self) -> Option<String> {
        self.parts.actions.kill()
    }
}

impl<So, Ju, Ex> ViewHost for Sidebar<'_, So, Ju, Ex> {
    fn toggle_layout(&mut self) {
        self.parts.views.toggle_layout();
    }

    fn cycle_sort(&mut self) {
        self.parts.views.cycle_sort();
    }

    fn cycle_group(&mut self) {
        self.parts.views.cycle_group();
    }

    fn toggle_focus(&mut self) {
        self.parts.views.toggle_focus();
    }

    fn toggle_fold(&mut self, group: &str) {
        self.parts.views.toggle_fold(group);
    }

    fn reload_bindings(&mut self) {
        self.parts.views.reload_bindings();
    }
}

impl<So, Ju, Ex> BindingHost for Sidebar<'_, So, Ju, Ex> {
    fn run_start(&mut self, repo: &str, id: &str) {
        self.parts.bindings.run_start(repo, id);
    }

    fn binding_press(&mut self, key: &str) -> Option<Footer> {
        self.parts.bindings.binding_press(key)
    }

    fn binding_feed(&mut self, inputs: &[Input]) -> Footer {
        self.parts.bindings.binding_feed(inputs)
    }

    fn binding_busy(&self) -> bool {
        self.parts.bindings.binding_busy()
    }
}

impl<So, Ju, Ex> Poll for Sidebar<'_, So, Ju, Ex>
where
    So: Source<State = Value>,
    Ju: Judge,
    Ex: Extras<Value>,
{
    type State = Value;

    fn initial(&self) -> Model<Value> {
        Model {
            list: Vec::new(),
            limits: None,
            working_hours: None,
            state: json!({}),
            finished: Vec::new(),
            fault: None,
            faults: Vec::new(),
            error_hint: None,
            decor_error: None,
        }
    }

    fn poll(&mut self, last: &Model<Value>) -> Model<Value> {
        let parts = &mut self.parts;

        if !parts.throttle.due() {
            return last.clone();
        }

        let model = parts.polling.poll(&mut parts.views, &parts.own, last);

        // a poll that could not read the state does not know the tab, so it seeds nothing
        if model.faults.is_empty() {
            parts.diff.seed(parts.mux.view().1.as_deref());
        }

        self.publish_digits(&model);

        model
    }

    fn holds(&self, state: &Value) -> Vec<String> {
        let repos = state
            .get("workspaces")
            .and_then(|all| all.get(self.parts.own.as_str()))
            .and_then(|ws| ws.get("repos"))
            .and_then(Value::as_object);

        repos.map_or_else(Vec::new, |found| found.keys().cloned().collect())
    }

    fn rearrange(&mut self, model: &mut Model<Value>) {
        self.parts
            .polling
            .rearrange(&self.parts.views, &self.parts.own, model);
        self.publish_digits(model);
    }
}

impl<So, Ju, Ex> Look for Sidebar<'_, So, Ju, Ex> {
    fn now_ms(&self) -> f64 {
        self.parts.drawing.now_ms()
    }

    fn view(&self, expanded: bool) -> CardView {
        self.parts.drawing.view(&self.parts.views, expanded)
    }

    fn looks(&self, width: usize) -> Looks {
        self.parts.drawing.looks(&self.parts.views, width)
    }

    fn help(&self) -> Vec<HelpGroup> {
        self.parts.drawing.help(&self.parts.views)
    }
}

impl<So, Ju, Ex> Settled for Sidebar<'_, So, Ju, Ex> {
    fn focused(&self) -> Option<String> {
        self.parts.mux.view().1
    }

    fn finished(&mut self) -> Option<Footer> {
        self.parts
            .actions
            .finished()
            .or_else(|| self.parts.bindings.finished())
    }
}
