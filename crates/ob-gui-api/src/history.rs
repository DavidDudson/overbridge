//! The tabs visited, walked back and forward like a browser's, as the tmux sidebar's history does.

/// How many tabs are kept each way.
const LIMIT: usize = 50;

/// Both lists end with the tab nearest to the one in front.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct History {
    back: Vec<String>,
    forward: Vec<String>,
}

fn push(tabs: &mut Vec<String>, tab: String) {
    tabs.push(tab);
    if tabs.len() > LIMIT {
        tabs.remove(0);
    }
}

impl History {
    /// `leaving` was left for a tab picked any way but travelling, which drops the way forward.
    pub(crate) fn visit(&mut self, leaving: String) {
        push(&mut self.back, leaving);
        self.forward.clear();
    }

    /// The nearest tab that way from `here` that is still `open`, recorded as travelled to. Closed tabs passed over are
    /// dropped; with none left nothing changes.
    pub(crate) fn travel(&mut self, forward: bool, here: &str, open: &[String]) -> Option<String> {
        let (from, to) = if forward {
            (&mut self.forward, &mut self.back)
        } else {
            (&mut self.back, &mut self.forward)
        };
        let at = from
            .iter()
            .rposition(|tab| tab != here && open.contains(tab))?;
        let target = from.drain(at..).next()?;
        push(to, here.to_owned());

        Some(target)
    }
}
