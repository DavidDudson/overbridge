//! How a draw looks and what the world reports back.

use ob_sidebar::{
    BoundKeys, CardView, Expanded, HelpGroup, HelpOptions, Pace, ToolCall, help_groups,
};

use crate::app::Looks;
use crate::views::Views;

/// Epoch milliseconds.
type Clock<'a> = dyn Fn() -> f64 + 'a;
/// None when the calls could not be read.
type Calls<'a> = dyn Fn(&str) -> Option<Vec<ToolCall>> + 'a;
/// The bindings' keys, and why a block did not load.
type Bound<'a> = dyn Fn() -> (BoundKeys, Option<String>) + 'a;

pub struct Reads<'a> {
    pub now_ms: Box<Clock<'a>>,
    /// Local offset from UTC in minutes.
    pub offset_min: Box<Clock<'a>>,
    pub tool_calls: Box<Calls<'a>>,
    pub bound: Box<Bound<'a>>,
}

impl std::fmt::Debug for Reads<'_> {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("Reads").finish_non_exhaustive()
    }
}

pub struct Drawing<'a> {
    reads: Reads<'a>,
    version: String,
    /// This tab's pane, whose keys the help lists first; none for a workspace tab.
    pane: Option<String>,
    own: String,
    pace: Pace,
    setting_fault: Option<String>,
}

impl std::fmt::Debug for Drawing<'_> {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("Drawing")
            .field("own", &self.own)
            .finish_non_exhaustive()
    }
}

impl<'a> Drawing<'a> {
    #[must_use]
    pub fn new(own: &str, pane: Option<String>, version: String, reads: Reads<'a>) -> Self {
        Self {
            reads,
            version,
            pane,
            own: own.to_owned(),
            pace: Pace::default(),
            setting_fault: None,
        }
    }

    #[must_use]
    pub fn with_pace(mut self, pace: Pace, fault: Option<String>) -> Self {
        self.pace = pace;
        self.setting_fault = fault;

        self
    }

    /// Epoch milliseconds.
    #[must_use]
    pub fn now_ms(&self) -> f64 {
        (self.reads.now_ms)()
    }

    /// `expanded` draws this pane's own card in full.
    #[must_use]
    pub fn view(&self, views: &Views, expanded: bool) -> CardView {
        let now = self.now_ms();

        CardView {
            now,
            compact: views.compact(),
            expanded: expanded.then(|| Expanded {
                tab: self.own.clone(),
                tool_calls: (self.reads.tool_calls)(&self.own),
                now,
            }),
        }
    }

    #[must_use]
    pub fn looks(&self, views: &Views, width: usize) -> Looks {
        // the layout key and the card view read the width this draw has
        let _layout = views.layout(width);

        Looks {
            sort: Some(views.sort().clone()),
            grouping: views.grouping().map(str::to_owned),
            hidden: views.hidden(),
            version: self.version.clone(),
            offset_min: (self.reads.offset_min)(),
            pace: self.pace,
            setting_fault: self.setting_fault.clone(),
        }
    }

    #[must_use]
    pub fn help(&self, views: &Views) -> Vec<HelpGroup> {
        let (bound, fault) = (self.reads.bound)();

        help_groups(
            self.pane.as_deref(),
            &bound,
            HelpOptions {
                group_key: views.gives_groups(),
                fault: fault.as_deref(),
            },
        )
    }
}
