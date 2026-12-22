//! `show_review` against a recording multiplexer: the pane that shows the review must be focused.

use std::cell::RefCell;
use std::path::Path;

use ob_mux::{Mux, MuxPane, MuxResult, NewPane};
use ob_propose::show_review;
use pretty_assertions::assert_eq;

/// A multiplexer that records focus and respawn calls; it is the process boundary of these tests.
struct Fake {
    panes: Vec<MuxPane>,
    focused: RefCell<Vec<String>>,
    respawned: RefCell<Vec<String>>,
    opened: RefCell<Vec<NewPane>>,
}

impl Mux for Fake {
    fn in_session(&self) -> bool {
        true
    }
    fn session_name(&self) -> &'static str {
        "workspaces"
    }
    fn own_pane_id(&self) -> Option<&str> {
        None
    }
    fn tabs(&self) -> Vec<String> {
        Vec::new()
    }
    fn current_tab(&self) -> Option<String> {
        None
    }
    fn view(&self) -> (Vec<String>, Option<String>) {
        (Vec::new(), None)
    }
    fn go_to_tab(&self, _name: &str, _pane: Option<&str>) -> MuxResult {
        MuxResult::OK
    }
    fn close_tab(&self, _name: &str) -> bool {
        true
    }
    fn move_tab(&self, _name: &str, _index: usize) {}
    fn list_panes(&self) -> Vec<MuxPane> {
        self.panes.clone()
    }
    fn focus_pane(&self, id: &str) -> bool {
        self.focused.borrow_mut().push(id.to_owned());
        true
    }
    fn close_pane(&self, _id: &str) -> bool {
        true
    }
    fn respawn_pane(&self, id: &str, _command: &[String]) -> bool {
        self.respawned.borrow_mut().push(id.to_owned());
        true
    }
    fn set_pane_rows(&self, _id: &str, _rows: u32) -> bool {
        true
    }
    fn send_text(&self, _id: &str, _text: &str) -> bool {
        true
    }
    fn new_pane(&self, req: &NewPane) -> bool {
        self.opened.borrow_mut().push(req.clone());
        true
    }
    fn session_exists(&self, _name: &str) -> bool {
        true
    }
    fn session_running(&self, _name: &str) -> bool {
        true
    }
    fn kill_session(&self, _name: &str) {}
    fn attach_command(&self, _name: &str) -> Vec<String> {
        Vec::new()
    }
    fn create_command(&self, _name: &str, _layout: &str) -> Vec<String> {
        Vec::new()
    }
}

fn fake(panes: Vec<MuxPane>) -> Fake {
    Fake {
        panes,
        focused: RefCell::default(),
        respawned: RefCell::default(),
        opened: RefCell::default(),
    }
}

fn column() -> MuxPane {
    MuxPane {
        id: "%4".to_owned(),
        tab: "w".to_owned(),
        title: "w · diff".to_owned(),
        exited: false,
    }
}

fn show(mux: &Fake, open: bool) -> Option<String> {
    show_review("w", mux, &["ob".to_owned()], Path::new("/ws"), open)
}

#[test]
fn a_respawned_diff_column_is_focused() {
    let mux = fake(vec![column()]);

    assert_eq!(show(&mux, false), None);
    assert_eq!(*mux.respawned.borrow(), vec!["%4".to_owned()]);
    assert_eq!(*mux.focused.borrow(), vec!["%4".to_owned()]);
}

#[test]
fn an_already_open_review_is_focused_again() {
    let mux = fake(vec![column()]);

    assert_eq!(show(&mux, true), None);
    assert_eq!(*mux.respawned.borrow(), Vec::<String>::new());
    assert_eq!(*mux.focused.borrow(), vec!["%4".to_owned()]);
}

#[test]
fn with_no_diff_column_a_floating_pane_opens() {
    let mux = fake(Vec::new());

    assert_eq!(show(&mux, false), None);
    assert_eq!(
        mux.opened
            .borrow()
            .iter()
            .map(|pane| pane.floating)
            .collect::<Vec<_>>(),
        vec![true]
    );
}
