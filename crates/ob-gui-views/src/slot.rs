use ob_proto::gui::Compat;
use serde::de::DeserializeOwned;

use crate::fetch::{Fetch, load};
use crate::key::ViewKey;

/// A failed read keeps the model, so a pane keeps drawing it and shows the error beside it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Slot<Model> {
    model: Option<Model>,
    error: Option<String>,
}

impl<Model> Default for Slot<Model> {
    fn default() -> Self {
        Self {
            model: None,
            error: None,
        }
    }
}

impl<Model: DeserializeOwned> Slot<Model> {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns whether the model changed.
    pub fn refresh(&mut self, fetch: &dyn Fetch, key: &ViewKey) -> bool
    where
        Model: PartialEq,
    {
        match load::<Model>(fetch, key) {
            Ok(model) => {
                let changed = self.model.as_ref() != Some(&model) || self.error.is_some();
                self.model = Some(model);
                self.error = None;
                changed
            }
            Err(err) => {
                let text = err.to_string();
                let changed = self.error.as_deref() != Some(text.as_str());
                self.error = Some(text);
                changed
            }
        }
    }
}

impl<Model> Slot<Model> {
    #[must_use]
    pub const fn model(&self) -> Option<&Model> {
        self.model.as_ref()
    }

    #[must_use]
    /// Changes the held model, for a write this pane saw succeed.
    pub(crate) const fn model_mut(&mut self) -> Option<&mut Model> {
        self.model.as_mut()
    }

    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }
}

/// None when the schema version matches.
#[must_use]
pub const fn compat_notice(compat: Compat) -> Option<&'static str> {
    match compat {
        Compat::Match => None,
        Compat::ServerNewer => Some("Server is newer than this GUI: update the GUI"),
        Compat::ServerOlder => Some(
            "Server is older than this GUI: update overbridge, then run overbridge server restart",
        ),
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use ob_proto::gui::Requests;
    use pretty_assertions::assert_eq;

    use crate::fetch::FetchError;

    use super::*;

    struct Script(RefCell<Vec<Result<String, FetchError>>>);

    impl Fetch for Script {
        fn get(&self, _path: &str) -> Result<String, FetchError> {
            self.0.borrow_mut().remove(0)
        }
    }

    #[test]
    fn a_failed_read_keeps_the_model_and_reports_a_change_only_when_something_differs() {
        let down = || Err(FetchError::Unavailable("socket closed".to_owned()));
        let empty = || Ok(r#"{"rows":[]}"#.to_owned());
        let fetch = Script(RefCell::new(vec![
            empty(),
            empty(),
            down(),
            down(),
            empty(),
        ]));
        let mut slot: Slot<Requests> = Slot::new();
        let key = ViewKey::Requests;

        let seen: Vec<bool> = (0..5).map(|_read| slot.refresh(&fetch, &key)).collect();

        assert_eq!(seen, vec![true, false, true, false, true]);
        assert_eq!(slot.error(), None);
        assert_eq!(slot.model().map(|model| model.rows.len()), Some(0));
    }

    #[test]
    fn a_failure_before_any_read_leaves_no_model() {
        let fetch = Script(RefCell::new(vec![Err(FetchError::Unavailable(
            "down".to_owned(),
        ))]));
        let mut slot: Slot<Requests> = Slot::new();

        slot.refresh(&fetch, &ViewKey::Requests);

        assert_eq!(slot.model(), None);
        assert_eq!(
            slot.error(),
            Some("Server unavailable: down. Check that the server is running")
        );
    }

    #[test]
    fn only_a_version_mismatch_has_a_notice() {
        assert_eq!(compat_notice(Compat::Match), None);
        assert!(compat_notice(Compat::ServerNewer).is_some());
        assert!(compat_notice(Compat::ServerOlder).is_some());
    }
}
