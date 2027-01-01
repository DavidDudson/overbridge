//! The Audit screen: the filters over the automation log and the pages read so far. The renderer draws them.

use ob_proto::gui::Labels;
use ob_proto::gui::{Automation, AutomationOutcome, AutomationRow};

use crate::fetch::Fetch;
use crate::key::{PerfWindow, ViewKey, plain, workspace};
use crate::slot::Slot;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AuditFilters {
    pub window: PerfWindow,
    pub outcome: Option<AutomationOutcome>,
    pub ws: Option<String>,
    pub action: Option<String>,
}

impl AuditFilters {
    fn key(&self, cursor: &str) -> ViewKey {
        let outcome = match self.outcome {
            Some(AutomationOutcome::Done) => "done",
            Some(AutomationOutcome::Failed) => "failed",
            Some(AutomationOutcome::Skipped) => "skipped",
            Some(AutomationOutcome::NoOp) => "no-op",
            Some(AutomationOutcome::Unknown) | None => "",
        };

        ViewKey::Automation(format!(
            "{}~{outcome}~{}~{}~{cursor}",
            self.window.name(),
            self.ws.as_deref().unwrap_or_default(),
            self.action.as_deref().unwrap_or_default(),
        ))
    }
}

#[derive(Debug, Default)]
pub struct AuditPane {
    filters: AuditFilters,
    newest: Slot<Automation>,
    older: Slot<Automation>,
    /// The cursor of the older page being read.
    asked: Option<String>,
    rows: Vec<AutomationRow>,
    next: Option<String>,
    labels: Labels,
}

fn clean(row: &AutomationRow) -> AutomationRow {
    AutomationRow {
        trigger: plain(&row.trigger),
        action: plain(&row.action),
        ws: row.ws.as_deref().map(plain),
        target: row.target.as_deref().map(plain),
        reason: plain(&row.reason),
        ..row.clone()
    }
}

/// An action name that can sit in a view path.
fn pathable(name: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.'))
}

impl AuditPane {
    /// Returns whether to redraw. A read of filters no longer picked is dropped.
    pub fn refresh(&mut self, fetch: &dyn Fetch, key: &ViewKey) -> bool {
        if *key == self.filters.key("") {
            return self.refresh_newest(fetch, key);
        }
        let Some(cursor) = self.asked.as_deref() else {
            return false;
        };
        if *key != self.filters.key(cursor) {
            return false;
        }
        let changed = self.older.refresh(fetch, key);
        if self.older.error().is_none()
            && let Some(page) = self.older.model()
        {
            self.rows.extend(page.rows.iter().map(clean));
            self.next.clone_from(&page.next);
            self.asked = None;
            self.older = Slot::new();
        }

        changed
    }

    /// The newest page replaces what it covers. Older rows stay while the page still reaches them; with a gap between,
    /// they are read again on demand.
    fn refresh_newest(&mut self, fetch: &dyn Fetch, key: &ViewKey) -> bool {
        if !self.newest.refresh(fetch, key) {
            return false;
        }
        let Some(page) = self.newest.model() else {
            return true;
        };
        let fresh: Vec<AutomationRow> = page.rows.iter().map(clean).collect();
        let reached = fresh
            .last()
            .and_then(|last| self.rows.iter().position(|row| row.id == last.id));
        let older: Vec<AutomationRow> = reached.map_or_else(Vec::new, |at| {
            self.rows
                .iter()
                .skip(at.saturating_add(1))
                .filter(|row| fresh.iter().all(|new| new.id != row.id))
                .cloned()
                .collect()
        });
        if older.is_empty() {
            self.next.clone_from(&page.next);
            self.asked = None;
            self.older = Slot::new();
        }
        self.rows = fresh.into_iter().chain(older).collect();

        true
    }

    /// The read of the next older page; none while one is in flight or at the end.
    pub fn load_older(&mut self) -> Option<ViewKey> {
        if self.asked.is_some() && self.older.error().is_none() {
            return None;
        }
        self.asked.clone_from(&self.next);
        self.older = Slot::new();

        self.asked.as_deref().map(|cursor| self.filters.key(cursor))
    }

    /// Returns whether the filters changed, which drops every row read.
    fn refilter(&mut self, filters: AuditFilters) -> bool {
        if filters == self.filters {
            return false;
        }
        *self = Self {
            filters,
            labels: std::mem::take(&mut self.labels),
            ..Self::default()
        };

        true
    }

    pub fn set_window(&mut self, window: PerfWindow) -> bool {
        self.refilter(AuditFilters {
            window,
            ..self.filters.clone()
        })
    }

    pub fn set_outcome(&mut self, outcome: Option<AutomationOutcome>) -> bool {
        self.refilter(AuditFilters {
            outcome,
            ..self.filters.clone()
        })
    }

    pub fn set_workspace(&mut self, ws: Option<&str>) -> bool {
        self.refilter(AuditFilters {
            ws: ws.and_then(workspace),
            ..self.filters.clone()
        })
    }

    pub fn set_action(&mut self, action: Option<&str>) -> bool {
        self.refilter(AuditFilters {
            action: action.filter(|name| pathable(name)).map(str::to_owned),
            ..self.filters.clone()
        })
    }

    pub fn clear_filters(&mut self) -> bool {
        self.refilter(AuditFilters::default())
    }

    /// Returns whether to redraw.
    pub fn set_labels(&mut self, labels: Labels) -> bool {
        let changed = self.labels != labels;
        self.labels = labels;

        changed
    }

    /// The title of `ws`, else its name.
    #[must_use]
    pub fn label<'name>(&'name self, ws: &'name str) -> &'name str {
        self.labels.of(ws)
    }

    #[must_use]
    pub const fn filters(&self) -> &AuditFilters {
        &self.filters
    }

    /// Whether anything but the default time window narrows the list.
    #[must_use]
    pub fn filtered(&self) -> bool {
        self.filters != AuditFilters::default()
    }

    /// None until the first page has been read.
    #[must_use]
    pub fn rows(&self) -> Option<&[AutomationRow]> {
        self.newest.model().map(|_| self.rows.as_slice())
    }

    #[must_use]
    pub const fn has_older(&self) -> bool {
        self.next.is_some()
    }

    /// The filter choices, the picked one included when no recent entry names it.
    #[must_use]
    pub fn workspaces(&self) -> Vec<String> {
        choices(
            self.newest.model().map(|page| page.workspaces.as_slice()),
            self.filters.ws.as_deref(),
        )
    }

    #[must_use]
    pub fn actions(&self) -> Vec<String> {
        choices(
            self.newest.model().map(|page| page.actions.as_slice()),
            self.filters.action.as_deref(),
        )
    }

    /// The read this screen shows.
    #[must_use]
    pub fn view_keys(&self) -> Vec<ViewKey> {
        vec![self.filters.key("")]
    }

    pub fn errors(&self) -> impl Iterator<Item = &str> {
        self.newest.error().into_iter().chain(self.older.error())
    }
}

fn choices(named: Option<&[String]>, picked: Option<&str>) -> Vec<String> {
    let named = named.unwrap_or_default();
    let missing = picked.filter(|one| !named.iter().any(|name| name == one));

    named
        .iter()
        .map(|name| plain(name))
        .chain(missing.map(str::to_owned))
        .collect()
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use pretty_assertions::assert_eq;

    use super::*;
    use crate::fetch::FetchError;

    /// Answers each path asked with the next page.
    struct Pages(RefCell<Vec<(&'static [&'static str], Option<&'static str>)>>);

    impl Fetch for Pages {
        fn get(&self, _path: &str) -> Result<String, FetchError> {
            let (ids, next) = self.0.borrow_mut().remove(0);
            let rows: Vec<_> = ids
                .iter()
                .map(|id| {
                    serde_json::json!({ "id": id, "at": 1, "trigger": "watch", "action": "merge",
                        "outcome": "done", "reason": "r" })
                })
                .collect();

            Ok(
                serde_json::json!({ "rows": rows, "next": next, "workspaces": [], "actions": [] })
                    .to_string(),
            )
        }
    }

    fn ids(pane: &AuditPane) -> Vec<&str> {
        pane.rows()
            .unwrap_or_default()
            .iter()
            .map(|row| row.id.as_str())
            .collect()
    }

    #[test]
    fn a_changed_log_keeps_older_pages_until_the_newest_no_longer_reaches_them() {
        let pages = Pages(RefCell::new(vec![
            (&["c", "b"], Some("2:b")),
            (&["a"], None),
            (&["d", "c"], Some("3:c")),
            (&["g", "f"], Some("6:f")),
        ]));
        let mut pane = AuditPane::default();
        let newest = pane.view_keys().remove(0);

        pane.refresh(&pages, &newest);
        let older = pane.load_older().expect("an older page");
        pane.refresh(&pages, &older);
        assert_eq!((ids(&pane), pane.has_older()), (vec!["c", "b", "a"], false));

        pane.refresh(&pages, &newest);
        assert_eq!(
            (ids(&pane), pane.has_older()),
            (vec!["d", "c", "b", "a"], false)
        );

        pane.refresh(&pages, &newest);
        assert_eq!((ids(&pane), pane.has_older()), (vec!["g", "f"], true));
    }

    #[test]
    fn a_filter_keeps_the_titles() {
        let mut pane = AuditPane::default();
        pane.set_labels(Labels {
            labels: [("w1".to_owned(), "Add dark mode".to_owned())].into(),
        });

        pane.set_workspace(Some("w1"));

        assert_eq!(
            (pane.label("w1"), pane.label("w2")),
            ("Add dark mode", "w2")
        );
    }

    #[test]
    fn a_filter_names_itself_in_the_path_and_drops_the_rows() {
        let pages = Pages(RefCell::new(vec![(&["a"], None)]));
        let mut pane = AuditPane::default();
        let newest = pane.view_keys().remove(0);
        pane.refresh(&pages, &newest);

        pane.set_outcome(Some(AutomationOutcome::Failed));
        pane.set_workspace(Some("w1"));
        pane.set_action(Some("a~b"));

        assert_eq!(
            (pane.rows().is_none(), pane.view_keys().remove(0).path()),
            (true, "/view/automation/24h~failed~w1~~".to_owned())
        );
    }
}
