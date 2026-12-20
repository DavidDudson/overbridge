//! A multiplexer that holds panes and records what it was asked; the process boundary of the host's tests.

use std::cell::RefCell;

use ob_mux::tmux::{Mux, MuxPane, MuxResult, NewPane};

pub(crate) struct Fake {
    pub(crate) panes: Vec<MuxPane>,
    pub(crate) own: Option<String>,
    pub(crate) order: Vec<String>,
    /// The tab the multiplexer has focused.
    pub(crate) front: Option<String>,
    pub(crate) opens: bool,
    pub(crate) goes: bool,
    pub(crate) opened: RefCell<Vec<NewPane>>,
    pub(crate) went: RefCell<Vec<(String, Option<String>)>>,
    pub(crate) focused: RefCell<Vec<String>>,
}

impl Fake {
    pub(crate) const fn new() -> Self {
        Self {
            panes: Vec::new(),
            own: None,
            order: Vec::new(),
            front: None,
            opens: true,
            goes: true,
            opened: RefCell::new(Vec::new()),
            went: RefCell::new(Vec::new()),
            focused: RefCell::new(Vec::new()),
        }
    }
}

impl Mux for Fake {
    fn in_session(&self) -> bool {
        true
    }
    fn session_name(&self) -> &'static str {
        "workspaces"
    }
    fn own_pane_id(&self) -> Option<&str> {
        self.own.as_deref()
    }
    fn tabs(&self) -> Vec<String> {
        Vec::new()
    }
    fn current_tab(&self) -> Option<String> {
        None
    }
    fn view(&self) -> (Vec<String>, Option<String>) {
        (self.order.clone(), self.front.clone())
    }
    fn go_to_tab(&self, name: &str, pane: Option<&str>) -> MuxResult {
        self.went
            .borrow_mut()
            .push((name.to_owned(), pane.map(str::to_owned)));

        if self.goes {
            MuxResult::OK
        } else {
            MuxResult {
                ok: false,
                error: None,
            }
        }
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
    fn respawn_pane(&self, _id: &str, _command: &[String]) -> bool {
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
        self.opens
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
