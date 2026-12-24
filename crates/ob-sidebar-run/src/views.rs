//! The list's sort, group view, focus and card layout.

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

/// Folded groups, beside the layout choice.
const FOLDS_FILE: &str = "sidebar-groups.json";

/// The groups a decorator's config lists, in order.
type Groups = dyn Fn(&str) -> Vec<String>;

pub struct Reach {
    pub listed: Box<Groups>,
    /// Re-reads the root config's bindings.
    pub reload: Box<dyn FnMut()>,
}

/// Sorts and groups offered on the last gather, and configured decorators.
#[derive(Debug, Clone, Default)]
pub struct Offered {
    pub configured: Vec<String>,
    pub sorts: Vec<String>,
    pub groups: Vec<String>,
}

pub struct Views {
    sort: SidebarSort,
    grouping: Option<String>,
    focused: bool,
    offered: Offered,
    setting: Layout,
    /// The view key's choice, shared so every tab's sidebar draws alike.
    choice: PathBuf,
    width: Cell<usize>,
    hidden: Cell<Option<usize>>,
    /// Folded group key to its card count when folded; beside `choice`, shared by every sidebar.
    folds: RefCell<BTreeMap<String, usize>>,
    /// Cards per group on the last draw.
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
    /// `setting` is `[sidebar] layout`; `choice` keeps the view key's pick.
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

    /// A sort or group view stays while its decorator is configured.
    pub fn offer(&mut self, offered: Offered) {
        self.sort = offered_sort(&self.sort, &offered.configured);
        self.grouping = offered_grouping(self.grouping.as_deref(), &offered.configured);
        self.offered = offered;
    }

    /// `own` is the pane's tab, which the focused view keeps.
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

    /// Whether the group key does something.
    #[must_use]
    pub const fn gives_groups(&self) -> bool {
        !self.offered.groups.is_empty()
    }

    /// On the last draw.
    #[must_use]
    pub fn compact(&self) -> bool {
        let width = self.width.get();

        self.layout(width).is_compact(width)
    }

    /// Workspaces the focused view hid last.
    #[must_use]
    pub const fn hidden(&self) -> Option<usize> {
        self.hidden.get()
    }

    /// The view key's choice, else the setting; the layout key flips by `width`.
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
        // with no decorator giving groups the key does nothing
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
