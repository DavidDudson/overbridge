//! How a draw looks and what the world reports back (`viewFor`, the sort, group and help of a draw in `src/sidebar.ts`).

use ob_mux::tmux::Mux;
use ob_sidebar::{BoundKeys, CardView, Expanded, Footer, HelpGroup, HelpOptions, ToolCall, help_groups};

use crate::app::{Looks, Settled};
use crate::runner::ChildRunner;
use crate::views::Views;

/// The clock, in epoch milliseconds.
type Clock<'a> = dyn Fn() -> f64 + 'a;
/// The last tool calls of a workspace's agent; none when they could not be read.
type Calls<'a> = dyn Fn(&str) -> Option<Vec<ToolCall>> + 'a;
/// The keys the root config's bindings add, and why a block would not load.
type Bound<'a> = dyn Fn() -> (BoundKeys, Option<String>) + 'a;

/// What a draw reads beyond the views.
pub struct Reads<'a> {
    pub now_ms: Box<Clock<'a>>,
    /// The local zone's offset from UTC in minutes.
    pub offset_min: Box<Clock<'a>>,
    pub tool_calls: Box<Calls<'a>>,
    pub bound: Box<Bound<'a>>,
}

impl std::fmt::Debug for Reads<'_> {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("Reads").finish_non_exhaustive()
    }
}

/// How the draws of one pane look.
pub struct Drawing<'a> {
    reads: Reads<'a>,
    version: String,
    /// The pane this tab shows, whose keys the help lists first; none for a workspace tab.
    pane: Option<String>,
    own: String,
}

impl std::fmt::Debug for Drawing<'_> {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("Drawing").field("own", &self.own).finish_non_exhaustive()
    }
}

impl<'a> Drawing<'a> {
    #[must_use]
    pub fn new(own: &str, pane: Option<String>, version: String, reads: Reads<'a>) -> Self {
        Self { reads, version, pane, own: own.to_owned() }
    }

    /// Epoch milliseconds.
    #[must_use]
    pub fn now_ms(&self) -> f64 {
        (self.reads.now_ms)()
    }

    /// How the cards are drawn, with this pane's own card in full when `expanded`.
    #[must_use]
    pub fn view(&self, views: &Views, expanded: bool) -> CardView {
        let now = self.now_ms();

        CardView { now, compact: views.compact(), expanded: expanded.then(|| Expanded { tab: self.own.clone(), tool_calls: (self.reads.tool_calls)(&self.own), now }) }
    }

    /// The sort, group view and version of a draw `width` columns wide.
    #[must_use]
    pub fn looks(&self, views: &Views, width: usize) -> Looks {
        // the layout key and the card view read the width this draw has
        let _layout = views.layout(width);

        Looks { sort: Some(views.sort().clone()), grouping: views.grouping().map(str::to_owned), hidden: views.hidden(), version: self.version.clone(), offset_min: (self.reads.offset_min)() }
    }

    #[must_use]
    pub fn help(&self, views: &Views) -> Vec<HelpGroup> {
        let (bound, fault) = (self.reads.bound)();

        help_groups(self.pane.as_deref(), &bound, HelpOptions { group_key: views.gives_groups(), fault: fault.as_deref() })
    }
}

/// What the multiplexer and the commands the keys started report back.
pub struct Settling<'a> {
    mux: &'a dyn Mux,
    runner: ChildRunner,
}

impl std::fmt::Debug for Settling<'_> {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("Settling").finish_non_exhaustive()
    }
}

impl<'a> Settling<'a> {
    #[must_use]
    pub const fn new(mux: &'a dyn Mux, runner: ChildRunner) -> Self {
        Self { mux, runner }
    }

    /// The runner, for the commands the keys start.
    pub const fn runner(&mut self) -> &mut ChildRunner {
        &mut self.runner
    }
}

impl Settled for Settling<'_> {
    fn focused(&self) -> Option<String> {
        self.mux.view().1
    }

    fn finished(&mut self) -> Option<Footer> {
        self.runner.finished()
    }
}
