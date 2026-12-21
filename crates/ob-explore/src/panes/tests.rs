use std::cell::RefCell;
use std::path::Path;

use ob_mux::{Mux, MuxPane, MuxResult, NewPane};
use pretty_assertions::assert_eq;

use super::{
    Host, apps_to_stop, close_explore_panes, explore_dir, open_panel_repo, show_panel,
    show_terminal, toggle_terminal,
};

/// A multiplexer that holds panes and records what was closed and opened; it is the process boundary of these tests.
struct Fake {
    panes: Vec<MuxPane>,
    own: Option<String>,
    opens: bool,
    closed: RefCell<Vec<String>>,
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
        self.own.as_deref()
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
    fn focus_pane(&self, _id: &str) -> bool {
        true
    }
    fn close_pane(&self, id: &str) -> bool {
        self.closed.borrow_mut().push(id.to_owned());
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

/// What a new pane asked for: title, anchor, folder, command and size.
type Opened = (String, String, String, Vec<String>, Option<String>);

fn pane(id: &str, title: &str) -> MuxPane {
    MuxPane {
        id: id.to_owned(),
        title: title.to_owned(),
        tab: "@explore".to_owned(),
        exited: false,
    }
}

fn fake(panes: Vec<MuxPane>) -> Fake {
    Fake {
        panes,
        own: Some("%0".to_owned()),
        opens: true,
        closed: RefCell::default(),
        opened: RefCell::default(),
    }
}

fn host<'a>(mux: &'a Fake, command: &'a [String]) -> Host<'a> {
    Host {
        mux,
        self_command: command,
        root: Path::new("/ws"),
    }
}

fn command() -> Vec<String> {
    vec!["ob".to_owned()]
}

#[test]
fn the_open_panel_names_its_repo() {
    let mut gone = pane("%3", "@explore · panel · old");
    gone.exited = true;
    let mut elsewhere = pane("%4", "@explore · panel · other");
    "@work".clone_into(&mut elsewhere.tab);

    assert_eq!(open_panel_repo(&[gone, elsewhere]), None);
    assert_eq!(
        open_panel_repo(&[
            pane("%1", "@explore · terminal · app"),
            pane("%2", "@explore · panel · app")
        ]),
        Some("app".to_owned())
    );
}

#[test]
fn a_missing_panel_opens_beside_the_list_and_takes_stray_terminals_with_it() {
    let mux = fake(vec![pane("%1", "@explore · terminal · app")]);
    let cmd = command();

    assert_eq!(show_panel("app", &host(&mux, &cmd)), None);
    assert_eq!(*mux.closed.borrow(), vec!["%1".to_owned()]);

    let opened: Vec<Opened> = mux
        .opened
        .borrow()
        .iter()
        .map(|pane| {
            (
                pane.title.clone(),
                pane.anchor.clone(),
                pane.cwd.clone(),
                pane.command.clone(),
                pane.size.clone(),
            )
        })
        .collect();

    assert_eq!(
        opened,
        vec![(
            "@explore · panel · app".to_owned(),
            "%0".to_owned(),
            "/ws/@explore/app".to_owned(),
            vec![
                "ob".to_owned(),
                "explore".to_owned(),
                "panel".to_owned(),
                "app".to_owned()
            ],
            Some("75%".to_owned()),
        )]
    );
}

#[test]
fn an_open_panel_stays_and_only_another_repos_panes_close() {
    let mux = fake(vec![
        pane("%1", "@explore · panel · app"),
        pane("%2", "@explore · terminal · app"),
        pane("%3", "@explore · terminal · other"),
        pane("%4", "@explore · panel · other"),
    ]);
    let cmd = command();

    assert_eq!(show_panel("app", &host(&mux, &cmd)), None);
    assert_eq!(*mux.closed.borrow(), vec!["%4".to_owned(), "%3".to_owned()]);
    assert!(mux.opened.borrow().is_empty());
}

#[test]
fn a_panel_that_cannot_open_says_why() {
    let mut no_anchor = fake(Vec::new());
    no_anchor.own = None;
    let mut refused = fake(Vec::new());
    refused.opens = false;
    let cmd = command();

    assert_eq!(
        show_panel("app", &host(&no_anchor, &cmd)),
        Some("could not find this pane to open the panel beside".to_owned())
    );
    assert_eq!(
        show_panel("app", &host(&refused, &cmd)),
        Some("could not open the panel".to_owned())
    );
}

#[test]
fn quitting_closes_every_panel_and_terminal_of_the_tab() {
    let mut other_tab = pane("%9", "@explore · panel · app");
    "@work".clone_into(&mut other_tab.tab);
    let mux = fake(vec![
        pane("%1", "@explore · panel · app"),
        pane("%2", "@explore · terminal · app"),
        pane("%3", "@explore · list"),
        other_tab,
    ]);
    let cmd = command();

    close_explore_panes(&host(&mux, &cmd));

    assert_eq!(*mux.closed.borrow(), vec!["%1".to_owned(), "%2".to_owned()]);
}

#[test]
fn apps_stop_only_for_the_repo_left_behind() {
    assert_eq!(
        apps_to_stop(Some("a".to_owned()), "b"),
        Some("a".to_owned())
    );
    assert_eq!(apps_to_stop(Some("a".to_owned()), "a"), None);
    assert_eq!(apps_to_stop(None, "a"), None);
    assert_eq!(
        explore_dir(Path::new("/ws"), "app"),
        Path::new("/ws/@explore/app")
    );
}

#[test]
fn the_terminal_button_opens_a_missing_terminal_and_closes_an_open_one() {
    let own = ["ob".to_owned()];
    let closed = fake(vec![pane("%7", "@explore · terminal · api")]);
    let missing = fake(Vec::new());

    assert_eq!(toggle_terminal("api", &host(&closed, &own)), None);
    assert_eq!(closed.closed.into_inner(), vec!["%7".to_owned()]);
    assert_eq!(closed.opened.into_inner().len(), 0);

    assert_eq!(toggle_terminal("api", &host(&missing, &own)), None);

    let opened = missing.opened.into_inner();

    assert_eq!(
        opened
            .first()
            .map(|new| (new.title.clone(), new.command.clone())),
        Some((
            "@explore · terminal · api".to_owned(),
            vec![
                "ob".to_owned(),
                "explore".to_owned(),
                "shell".to_owned(),
                "api".to_owned()
            ]
        ))
    );
}

#[test]
fn showing_a_terminal_closes_another_repos_and_keeps_its_own() {
    let own = ["ob".to_owned()];
    let mux = fake(vec![
        pane("%7", "@explore · terminal · api"),
        pane("%8", "@explore · terminal · web"),
    ]);

    assert_eq!(show_terminal("api", &host(&mux, &own)), None);
    assert_eq!(mux.closed.into_inner(), vec!["%8".to_owned()]);
    assert_eq!(mux.opened.into_inner().len(), 0);
}
