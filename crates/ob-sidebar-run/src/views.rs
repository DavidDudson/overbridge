//! How the list is shown: its sort, group view and focus, and the card layout (`cycleSort`, `cycleGroup`, `toggleFocus` and `toggleLayout` of `src/sidebar.ts`).

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::path::PathBuf;

use ob_fs::{read_json, write_json};
use ob_sidebar::{
    Arranged, Entry, Grouping, Layout, SidebarSort, ViewHost, arrange_entries, fold_entries,
    next_grouping, next_sort, offered_grouping, offered_sort,
};

impl std::fmt::Debug for Reach {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("Reach").finish_non_exhaustive()
    }
}

/// The file beside the layout choice that remembers the folded groups.
const FOLDS_FILE: &str = "sidebar-groups.json";

/// Reads the groups a decorator's config lists, in order.
type Groups = dyn Fn(&str) -> Vec<String>;

/// What the host reads and runs for the views: the config's group order and the key bindings' reload.
pub struct Reach {
    /// The groups a decorator's config lists, in order.
    pub listed: Box<Groups>,
    /// Reads the root config's bindings again.
    pub reload: Box<dyn FnMut()>,
}

/// Which decorators gave the cards a sort or a group on the last gather, and which are configured at all.
#[derive(Debug, Clone, Default)]
pub struct Offered {
    pub configured: Vec<String>,
    pub sorts: Vec<String>,
    pub groups: Vec<String>,
}

/// The sort, group view, focus and layout of one sidebar.
pub struct Views {
    sort: SidebarSort,
    grouping: Option<String>,
    focused: bool,
    offered: Offered,
    setting: Layout,
    /// Where the view key keeps its choice, so every tab's sidebar draws the same cards.
    choice: PathBuf,
    width: Cell<usize>,
    hidden: Cell<Option<usize>>,
    /// The folded groups (key to the cards each had when folded), kept beside `choice` so every sidebar folds alike.
    folds: RefCell<BTreeMap<String, usize>>,
    /// How many cards each group had on the last draw.
    counts: RefCell<BTreeMap<String, usize>>,
    reach: Reach,
}

impl std::fmt::Debug for Views {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("Views")
            .field("sort", &self.sort)
            .field("grouping", &self.grouping)
            .field("focused", &self.focused)
            .finish_non_exhaustive()
    }
}

impl Views {
    /// The views of a sidebar whose `[sidebar] layout` is `setting`, with the view key's choice kept in `choice`.
    #[must_use]
    pub fn new(setting: Layout, choice: PathBuf, reach: Reach) -> Self {
        let folds = read_json::<BTreeMap<String, usize>>(&choice.with_file_name(FOLDS_FILE))
            .ok()
            .flatten()
            .unwrap_or_default();

        Self {
            sort: SidebarSort::Alpha,
            grouping: None,
            focused: false,
            offered: Offered {
                configured: Vec::new(),
                sorts: Vec::new(),
                groups: Vec::new(),
            },
            setting,
            choice,
            width: Cell::new(0),
            hidden: Cell::new(None),
            folds: RefCell::new(folds),
            counts: RefCell::new(BTreeMap::new()),
            reach,
        }
    }

    /// After a gather: what the decorators offered. A sort or group view stays while its decorator is configured.
    pub fn offer(&mut self, offered: Offered) {
        self.sort = offered_sort(&self.sort, &offered.configured);
        self.grouping = offered_grouping(self.grouping.as_deref(), &offered.configured);
        self.offered = offered;
    }

    /// The list `full` as this sidebar draws it; `own` is the pane's own tab, which the focused view keeps.
    #[must_use]
    pub fn arrange(&self, full: &[Entry], own: &str) -> Arranged {
        let grouping = self.grouping.as_ref().map(|id| Grouping {
            id: id.clone(),
            listed: (self.reach.listed)(id),
        });
        let arranged =
            arrange_entries(full, &self.sort, self.focused, Some(own), grouping.as_ref());

        self.hidden.set(self.focused.then_some(arranged.hidden));

        let folded = fold_entries(&arranged.list, &self.folds.borrow(), Some(own));

        *self.counts.borrow_mut() = folded.counts;

        // a group that gained a card opens again and stays open
        if !folded.grown.is_empty() {
            self.folds
                .borrow_mut()
                .retain(|key, _| !folded.grown.contains(key));
            self.save_folds();
        }

        Arranged {
            list: folded.list,
            hidden: arranged.hidden,
        }
    }

    /// A fold that cannot be saved still holds for this run.
    fn save_folds(&self) {
        let _saved = write_json(
            &self.choice.with_file_name(FOLDS_FILE),
            &*self.folds.borrow(),
        );
    }

    #[must_use]
    pub const fn sort(&self) -> &SidebarSort {
        &self.sort
    }

    #[must_use]
    pub fn grouping(&self) -> Option<&str> {
        self.grouping.as_deref()
    }

    /// Whether a decorator offered groups, so the group key does something.
    #[must_use]
    pub const fn gives_groups(&self) -> bool {
        !self.offered.groups.is_empty()
    }

    /// Whether the last draw's width gave compact cards.
    #[must_use]
    pub fn compact(&self) -> bool {
        let width = self.width.get();

        self.layout(width).is_compact(width)
    }

    /// How many workspaces the focused view left out of the last arranged list.
    #[must_use]
    pub const fn hidden(&self) -> Option<usize> {
        self.hidden.get()
    }

    /// The layout a draw uses: the view key's choice, else the setting. `width` is what the layout key flips by.
    #[must_use]
    pub fn layout(&self, width: usize) -> Layout {
        self.width.set(width);

        read_json::<String>(&self.choice)
            .ok()
            .flatten()
            .and_then(|text| Layout::parse(&text))
            .unwrap_or(self.setting)
    }
}

impl ViewHost for Views {
    fn toggle_layout(&mut self) {
        let width = self.width.get();
        let next = self.layout(width).toggled(width);

        if next.is_compact(width) == self.setting.is_compact(width) {
            // the flip lands on what the setting already draws, so the setting applies again
            let _removed = std::fs::remove_file(&self.choice);

            return;
        }

        let word = if matches!(next, Layout::Compact) {
            "compact"
        } else {
            "wide"
        };

        // a choice that cannot be saved leaves the layout as it was
        let _saved = write_json(&self.choice, &word);
    }

    fn cycle_sort(&mut self) {
        self.sort = next_sort(&self.sort, &self.offered.sorts);
    }

    fn cycle_group(&mut self) {
        // only a decorator that gives groups has a group view; with none the key does nothing
        if !self.offered.groups.is_empty() {
            self.grouping = next_grouping(self.grouping.as_deref(), &self.offered.groups);
        }
    }

    fn toggle_focus(&mut self) {
        self.focused = !self.focused;
    }

    fn toggle_fold(&mut self, group: &str) {
        let count = self.counts.borrow().get(group).copied().unwrap_or(0);

        {
            let mut folds = self.folds.borrow_mut();

            if folds.remove(group).is_none() {
                folds.insert(group.to_owned(), count);
            }
        }

        self.save_folds();
    }

    fn reload_bindings(&mut self) {
        (self.reach.reload)();
    }
}
