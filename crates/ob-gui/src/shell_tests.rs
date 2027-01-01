use gpui::{MouseButton, MouseUpEvent, TestAppContext, VisualTestContext};
use ob_gui_api::Workspaces;
use ob_gui_diff_gpui::Command;
use ob_gui_views::{ProposalSubject, TicketRead};
use pretty_assertions::assert_eq;

use super::popout_host::{self, Panel};
use super::*;
use crate::agent_picker;
use crate::agent_picker_view::PickerPress;
use crate::feedback_panel::Decide;
use crate::matches_panel::LevelsPress;
use crate::pr_header_view::Press;
use crate::review_diff::ReadDiffs;

#[test]
fn a_removal_is_leaving_until_its_card_goes_or_shows_a_new_error() {
    let mut card = work_card();
    let ws = card.ws.clone();
    let mut before = Some("old".to_owned());
    let mut leaving = |error: Option<&str>| {
        card.face.remove_error = error.map(str::to_owned);
        still_leaving(std::slice::from_ref(&card), &ws, &mut before)
    };

    assert_eq!(
        [Some("old"), None, Some("old")].map(&mut leaving),
        [true, true, false]
    );
    assert!(!still_leaving(&[], &ws, &mut None));
}

#[test]
fn a_start_answer_goes_back_to_the_ticket_it_was_for() {
    let reply = Reply::of(Tab::Work, &start_call("app", "7"));

    assert_eq!(
        reply,
        Reply::Started {
            repo: "app".to_owned(),
            id: "7".to_owned()
        }
    );
}

#[test]
fn a_refresh_posts_a_forced_worklist_read_and_is_refused_with_no_server() {
    use std::io::{BufRead as _, BufReader, Write as _};

    let dir = PathBuf::from("/tmp").join(format!("obg-refresh-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("dir");
    let sock = dir.join("obd.sock");
    let listener = std::os::unix::net::UnixListener::bind(&sock).expect("binds");
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("accepts");
        let head: Vec<String> = BufReader::new(&stream)
            .lines()
            .map(|line| line.expect("reads"))
            .take_while(|line| !line.is_empty())
            .collect();
        stream
            .write_all(b"HTTP/1.0 202 Accepted\r\n\r\n")
            .expect("writes");
        head
    });
    let daemon = Daemon::new(sock, Duration::from_secs(2));

    assert_eq!(work_host::post_refresh(Some(&daemon), None, true), Ok(()));
    assert_eq!(
        server.join().expect("server").first().map(String::as_str),
        Some("POST /refresh/worklist?force=1 HTTP/1.1")
    );
    assert_eq!(
        work_host::post_refresh(None, None, true),
        Err(DOWN.to_owned())
    );
    std::fs::remove_dir_all(&dir).expect("removes");
}

fn newest_error(shell: &Shell) -> Option<String> {
    shell
        .reports
        .errors
        .newest()
        .next()
        .map(|fault| fault.message.clone())
}

#[gpui::test]
fn ctrl_k_opens_the_palette_and_enter_runs_the_entry(cx: &mut TestAppContext) {
    let theme = Theme::darcula();
    cx.update(|cx| kit::init(&theme, cx));
    let mut made = None;
    let (_, cx) = cx.add_window_view(|window, cx| {
        let launch = Launch {
            started: Instant::now(),
            options: Options {
                exit_after_first_frame: false,
                report_first_frame: false,
                idle_seconds: None,
                visit_rounds: 0,
                watch_theme: false,
                report_frames: false,
            },
            theme,
            settings: Settings { sock: None },
            stub: None,
            theme_changes: None,
        };
        let controller = Controller::new(Workspaces::new(Vec::new()), Vec::new());
        let shell = cx.new(|cx| Shell::new(launch, controller, cx.focus_handle(), window, cx));
        made = Some(shell.clone());
        gpui_component::Root::new(shell, window, cx)
    });
    let shell = made.expect("a shell");
    cx.run_until_parked();

    cx.simulate_keystrokes("ctrl-k");
    cx.run_until_parked();
    assert!(shell.read_with(cx, |shell, _| shell.layers.palette.is_some()));

    cx.simulate_input("keyboard shortcuts");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();

    assert_eq!(
        shell.read_with(cx, |shell, _| shell.layers.cover),
        Cover::Shortcuts
    );

    // Over the shortcuts sheet.
    cx.simulate_keystrokes("ctrl-k");
    cx.run_until_parked();
    cx.simulate_input("start work item");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert!(cx.update(Window::has_active_dialog));

    // An id with no repo to take asks for one.
    cx.simulate_input("123");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();

    assert!(cx.update(Window::has_active_dialog));
}

const DIFF_REPLY: &str = r#"{"repos":[{"repo":"repo","diff":"diff --git a/a.txt b/a.txt\n--- a/a.txt\n+++ b/a.txt\n@@ -1 +1 @@\n-two\n+three\n"}]}"#;

/// The same diff with its one line marked.
const MARKED_REPLY: &str = r#"{"repos":[{"repo":"repo","diff":"diff --git a/a.txt b/a.txt\n--- a/a.txt\n+++ b/a.txt\n@@ -1 +1 @@\n-two\n+three\n"}],"risks":[{"repo":"repo","file":"a.txt","lines":[1,1],"why":"the core"}]}"#;

/// One file the analysis hides whole.
const CHURN_REPLY: &str = r#"{"repos":[{"repo":"repo","diff":"diff --git a/a.txt b/a.txt\n--- a/a.txt\n+++ b/a.txt\n@@ -1 +1 @@\n-two\n+three\n","notes":{"files":[{"path":"a.txt","hidden":true,"reason":"generated","hunks":[]}],"counts":{"files":1,"filesToRead":0,"lines":2,"linesToRead":0,"hidden":[]}}}]}"#;

fn work_shell(
    cx: &mut TestAppContext,
    sock: Option<PathBuf>,
) -> (Entity<Shell>, &mut VisualTestContext) {
    let theme = Theme::darcula();
    cx.update(|cx| kit::init(&theme, cx));
    let mut made = None;
    let (_, cx) = cx.add_window_view(|window, cx| {
        let launch = Launch {
            started: Instant::now(),
            options: Options {
                exit_after_first_frame: false,
                report_first_frame: false,
                idle_seconds: None,
                visit_rounds: 0,
                watch_theme: false,
                report_frames: false,
            },
            theme,
            settings: Settings { sock },
            stub: None,
            theme_changes: None,
        };
        let mut controller = Controller::new(Workspaces::new(vec![work_card()]), Vec::new());
        controller.open_workspace("work");
        let shell = cx.new(|cx| Shell::new(launch, controller, cx.focus_handle(), window, cx));
        made = Some(shell.clone());
        gpui_component::Root::new(shell, window, cx)
    });
    cx.run_until_parked();
    (made.expect("a shell"), cx)
}

fn work_card() -> Card {
    Card {
        ws: "work".to_owned(),
        activity: Activity::from_name("idle"),
        claims: Vec::new(),
        iceboxed: false,
        blocked: false,
        review: false,
        group: None,
        waiting_since: None,
        face: ob_gui_api::Face::default(),
        block: None,
        tasks: None,
        since: None,
        background: false,
    }
}

#[gpui::test]
fn alt_t_hands_the_keys_to_the_row_under_the_header_and_back(cx: &mut TestAppContext) {
    let theme = Theme::darcula();
    cx.update(|cx| kit::init(&theme, cx));
    let mut made = None;
    let (_, cx) = cx.add_window_view(|window, cx| {
        let launch = Launch {
            started: Instant::now(),
            options: Options {
                exit_after_first_frame: false,
                report_first_frame: false,
                idle_seconds: None,
                visit_rounds: 0,
                watch_theme: false,
                report_frames: false,
            },
            theme,
            settings: Settings { sock: None },
            stub: None,
            theme_changes: None,
        };
        let mut controller = Controller::new(Workspaces::new(vec![work_card()]), Vec::new());
        controller.open_workspace("work");
        let shell = cx.new(|cx| Shell::new(launch, controller, cx.focus_handle(), window, cx));
        made = Some(shell.clone());
        gpui_component::Root::new(shell, window, cx)
    });
    let shell = made.expect("a shell");
    cx.run_until_parked();
    let mut focused = |keys: &str| {
        cx.simulate_keystrokes(keys);
        cx.run_until_parked();
        shell.read_with(cx, |shell, _| shell.tops.focused)
    };

    assert!(focused("alt-t"));
    assert!(!focused("alt-t"));
}

#[gpui::test]
fn a_row_with_nothing_to_show_neither_takes_nor_keeps_the_keys(cx: &mut TestAppContext) {
    let theme = Theme::darcula();
    cx.update(|cx| kit::init(&theme, cx));
    let mut made = None;
    let (_, cx) = cx.add_window_view(|window, cx| {
        let launch = Launch {
            started: Instant::now(),
            options: Options {
                exit_after_first_frame: false,
                report_first_frame: false,
                idle_seconds: None,
                visit_rounds: 0,
                watch_theme: false,
                report_frames: false,
            },
            theme,
            settings: Settings { sock: None },
            stub: None,
            theme_changes: None,
        };
        let mut controller = Controller::new(Workspaces::new(vec![work_card()]), Vec::new());
        controller.open_workspace("work");
        let shell = cx.new(|cx| Shell::new(launch, controller, cx.focus_handle(), window, cx));
        made = Some(shell.clone());
        gpui_component::Root::new(shell, window, cx)
    });
    let shell = made.expect("a shell");
    cx.run_until_parked();
    let empty = |cx: &mut VisualTestContext| {
        shell.update(cx, |shell, cx| {
            let (commands, _) = std::sync::mpsc::channel();
            shell.tops.shown.as_mut().expect("a header").host =
                TopHost::new("work", Some(commands));
            cx.notify();
        });
        cx.run_until_parked();
    };
    cx.simulate_keystrokes("alt-t");
    cx.run_until_parked();

    empty(cx);
    let kept = shell.read_with(cx, |shell, _| shell.tops.focused);
    cx.simulate_keystrokes("alt-t");
    cx.run_until_parked();
    let taken = shell.read_with(cx, |shell, _| shell.tops.focused);

    assert_eq!((kept, taken), (false, false));
}

#[gpui::test]
fn escape_closes_only_the_diff_panel_and_a_followed_diff_holds_under_it(cx: &mut TestAppContext) {
    let dir = std::env::temp_dir().join(format!("obg-panel-{}", std::process::id()));
    let (_, posted) =
        crate::test_obd::fake_obd(&dir, r#"{"id":"act-1","status":"ok"}"#, DIFF_REPLY);
    let theme = Theme::darcula();
    cx.update(|cx| kit::init(&theme, cx));
    let mut made = None;
    let (_, cx) = cx.add_window_view(|window, cx| {
        let launch = Launch {
            started: Instant::now(),
            options: Options {
                exit_after_first_frame: false,
                report_first_frame: false,
                idle_seconds: None,
                visit_rounds: 0,
                watch_theme: false,
                report_frames: false,
            },
            theme,
            settings: Settings {
                sock: Some(dir.join("obd.sock")),
            },
            stub: None,
            theme_changes: None,
        };
        let mut controller = Controller::new(Workspaces::new(vec![work_card()]), Vec::new());
        controller.open_workspace("work");
        let shell = cx.new(|cx| Shell::new(launch, controller, cx.focus_handle(), window, cx));
        made = Some(shell.clone());
        gpui_component::Root::new(shell, window, cx)
    });
    let shell = made.expect("a shell");
    cx.run_until_parked();
    cx.simulate_keystrokes("alt-d shift-d f");
    cx.run_until_parked();

    let held = shell.update(cx, |shell, cx| {
        panel_glue::read(shell, "work", r#"{"seq":1,"open":true,"title":"t"}"#, cx);
        panel_glue::read(shell, "work", r#"{"seq":2,"open":true,"title":"u"}"#, cx);
        cx.notify();
        shell.follow_loaded("work", Err("gone".to_owned()), cx);
        (
            shell.diff.over.peek.state.open("work").is_some(),
            shell.diff.error.is_some(),
            shell.diff.over.peek.ticking.is_some(),
        )
    });
    cx.run_until_parked();
    let body = cx.debug_bounds("diff-panel").expect("the panel is drawn");
    cx.simulate_event(gpui::ScrollEvent {
        position: body.center(),
        delta: gpui::ScrollDelta::Lines(gpui::point(0.0, -3.0)),
        ..gpui::ScrollEvent::default()
    });
    let scrolled = shell.update(cx, |shell, _| {
        shell.diff.over.peek.state.due_touch(Instant::now())
    });
    assert_eq!(scrolled, Some(("work".to_owned(), 2)));
    shell.update(cx, |shell, _| {
        if let Some(daemon) = &shell.reach.daemon {
            daemon.set_down(false);
        }
    });
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    let after = shell.update(cx, |shell, cx| {
        let open = shell.diff.over.peek.state.open("work").is_some();
        let full = shell.full_diff().is_some();
        shell.follow_loaded("work", Err("gone".to_owned()), cx);
        (open, full, shell.diff.error.is_some())
    });
    let closes = posted
        .lock()
        .expect("lock")
        .iter()
        .filter(|body| body["action"] == "diff-panel-close")
        .count();

    let _removed = std::fs::remove_dir_all(&dir);
    assert_eq!(
        (held, after, closes),
        ((true, false, true), (false, true, true), 1)
    );
}

#[gpui::test]
fn a_picked_diff_layout_is_saved_and_beats_the_width(cx: &mut TestAppContext) {
    let dir = std::env::temp_dir().join(format!("obg-layout-{}", std::process::id()));
    let (_, _posted) = crate::test_obd::fake_obd(&dir, "{}", DIFF_REPLY);
    let root = tempfile::tempdir().expect("a root");
    std::fs::create_dir_all(root.path().join(".overbridge")).expect("meta");
    let (shell, cx) = work_shell(cx, Some(dir.join("obd.sock")));
    cx.simulate_resize(gpui::size(px(1600.0), px(900.0)));
    cx.run_until_parked();
    let shown = |shell: &mut Shell| shell.diff.diffs.get("work").map(|pane| pane.state().mode());
    let automatic = shell.update(cx, |shell, _| {
        shell.launched.root = root.path().to_path_buf();
        shown(shell)
    });

    cx.update(|window, cx| {
        shell.update(cx, |shell, cx| {
            let pick = Pick::Command(Command::Layout(Mode::Split));
            shell.pick_in_diff("work", pick, window, cx);
        });
    });
    cx.run_until_parked();
    let picked = shell.update(cx, |shell, _| shown(shell));
    let saved = layout_file::load(root.path()).diff;

    let _removed = std::fs::remove_dir_all(&dir);
    assert_eq!(
        (automatic, picked, saved),
        (
            Some(Mode::Inline),
            Some(Mode::Split),
            Some(DiffLayout::Split)
        )
    );
}

#[gpui::test]
fn a_screen_header_has_a_menu_only_once_its_controls_stop_fitting(cx: &mut TestAppContext) {
    let (shell, cx) = work_shell(cx, None);
    cx.update(|window, cx| {
        shell.update(cx, |shell, cx| shell.toggle_tab(Tab::Audit, window, cx));
    });

    let row = [1600.0, 700.0].map(|width| {
        cx.simulate_resize(gpui::size(px(width), px(900.0)));
        cx.run_until_parked();
        let header = cx.debug_bounds("view-header").expect("a header");
        (
            f32::from(header.size.height),
            cx.debug_bounds("view-more").is_some(),
        )
    });

    assert_eq!(row, [(40.0, false), (40.0, true)]);
}

#[gpui::test]
fn the_diff_menu_holds_the_scope_and_item_names_and_the_bar_names_another_scope(
    cx: &mut TestAppContext,
) {
    let dir = std::env::temp_dir().join(format!("obg-header-{}", std::process::id()));
    let (_, _posted) = crate::test_obd::fake_obd(&dir, "{}", CHURN_REPLY);
    let (shell, cx) = work_shell(cx, Some(dir.join("obd.sock")));
    // The divider dragged all the way leaves the column its minimum.
    cx.update(|_, cx| {
        shell.update(cx, |shell, cx| {
            shell.diff.column.split = Split::dragged(0.0, 10_000.0);
            cx.notify();
        });
    });
    cx.run_until_parked();
    let state = |shell: &mut Shell| {
        let pane = shell.diff.diffs.get("work").expect("a pane");
        (pane.scope(), pane.state().item_names())
    };
    let pick = |cx: &mut VisualTestContext, keys: &str| {
        let more = cx.debug_bounds("view-more").expect("a menu button");
        cx.simulate_click(more.center(), gpui::Modifiers::none());
        cx.run_until_parked();
        cx.simulate_keystrokes(keys);
        cx.run_until_parked();
    };

    let width = shell.update(cx, |shell, _| shell.diff.column.px);
    let (_, names) = shell.update(cx, |shell, _| state(shell));
    let unnamed = cx.debug_bounds("diff-scope").is_none();
    // Item names first: the scope's word narrows the bar, which moves the layouts into the menu.
    // Three scopes, the context width, three signature and two highlight choices sit above them.
    pick(
        cx,
        "down down down down down down down down down down enter",
    );
    pick(cx, "down down enter");
    let labelled = cx.debug_bounds("diff-scope").is_some();
    let shown = shell.update(cx, |shell, _| state(shell));

    let _removed = std::fs::remove_dir_all(&dir);
    assert_eq!(
        (width, unnamed, labelled, shown),
        (320.0, true, true, (Scope::Uncommitted, !names))
    );
}

#[gpui::test]
fn a_restored_follow_choice_starts_the_reload_loop(cx: &mut TestAppContext) {
    let dir = std::env::temp_dir().join(format!("obg-follow-{}", std::process::id()));
    let (_, _posted) = crate::test_obd::fake_obd(&dir, "{}", DIFF_REPLY);
    let (shell, cx) = work_shell(cx, Some(dir.join("obd.sock")));

    cx.update(|_, cx| {
        shell.update(cx, |shell, cx| {
            shell.diff.header.prefs.follow = true;
            cx.notify();
        });
    });
    cx.run_until_parked();

    let looping = shell.update(cx, |shell, _| shell.diff.diffs.has_follow_loop("work"));
    let _removed = std::fs::remove_dir_all(&dir);
    assert!(looping);
}

#[gpui::test]
fn an_opening_diff_is_read_off_the_ui_thread_and_a_failed_read_is_undone(cx: &mut TestAppContext) {
    let dir = std::env::temp_dir().join(format!("obg-open-{}", std::process::id()));
    let (_, _posted) = crate::test_obd::fake_obd(&dir, "{}", DIFF_REPLY);
    let (shell, cx) = work_shell(cx, Some(dir.join("obd.sock")));
    let files = |shell: &mut Shell| {
        shell
            .diff
            .diffs
            .get("work")
            .map(|pane| pane.state().files().len())
    };
    let open = |cx: &mut VisualTestContext| {
        cx.update(|window, cx| {
            shell.update(cx, |shell, cx| {
                shell.diff.column.split.shows = Shows::Left;
                shell.open_full_diff(window, cx);
                // A new pane stays empty until the read lands.
                (shell.full_diff().is_some(), files(shell))
            })
        })
    };

    shell.update(cx, |shell, _| shell.diff.diffs.retain(|_| false));
    let asked = open(cx);
    cx.run_until_parked();
    let read = shell.update(cx, |shell, _| files(shell));
    assert_eq!((asked, read), ((true, Some(0)), Some(1)));

    shell.update(cx, |shell, _| {
        shell.diff.over.full = None;
        shell.diff.diffs = Diffs::new(PathBuf::from("/nonexistent"), Theme::darcula(), None);
    });
    let before = cx.update(|window, cx| window.focused(cx));
    open(cx);
    cx.run_until_parked();
    let after = cx.update(|window, cx| window.focused(cx));
    let covered = shell.update(cx, |shell, _| shell.full_diff().is_some());
    let said = shell.update(cx, |shell, _| {
        shell
            .reports
            .errors
            .newest()
            .any(|fault| fault.message == "work: No server: cannot load the diff")
    });
    let _removed = std::fs::remove_dir_all(&dir);
    assert_eq!((covered, after == before), (false, true));
    assert!(said);
}

#[gpui::test]
fn a_failed_read_after_a_toggle_or_an_editor_leaves_the_error_on_the_diff(cx: &mut TestAppContext) {
    let (shell, cx) = work_shell(cx, None);
    let failed = |cx: &mut VisualTestContext, from: Opening| {
        cx.update(|window, cx| {
            shell.update(cx, |shell, cx| {
                shell.diff.diffs =
                    Diffs::new(PathBuf::from("/nonexistent"), Theme::darcula(), None);
                shell.diff.error = None;
                match from {
                    Opening::Editor => shell.reopen_diff("work", window, cx),
                    Opening::Toggle | Opening::Cover => {
                        shell.start_open("work".to_owned(), from, cx);
                    }
                }
            });
        });
        cx.run_until_parked();
        shell.update(cx, |shell, _| {
            shell.diff.error.take().map(|(_, message)| message)
        })
    };

    let said = [Opening::Toggle, Opening::Editor].map(|from| failed(cx, from));

    let expected = Some("No server: cannot load the diff".to_owned());
    assert_eq!(said, [expected.clone(), expected]);
}

#[gpui::test]
fn a_turn_follow_or_a_reopen_leaves_the_read_in_flight_its_job(cx: &mut TestAppContext) {
    let dir = std::env::temp_dir().join(format!("obg-pending-{}", std::process::id()));
    let (_, _posted) = crate::test_obd::fake_obd(&dir, "{}", DIFF_REPLY);
    let (shell, cx) = work_shell(cx, Some(dir.join("obd.sock")));

    cx.update(|_, cx| {
        shell.update(cx, |shell, cx| {
            shell.diff.diffs.retain(|_| false);
            shell.start_open("work".to_owned(), Opening::Toggle, cx);
            shell.follow_turn_diff("work", 1, None, cx);
        });
    });
    cx.run_until_parked();
    let followed = shell.update(cx, |shell, _| {
        shell
            .diff
            .diffs
            .get("work")
            .map(|pane| pane.state().files().len())
    });
    cx.update(|_, cx| {
        shell.update(cx, |shell, cx| {
            shell.switch_scope("work", Scope::Uncommitted, cx);
            shell.start_open("work".to_owned(), Opening::Toggle, cx);
        });
    });
    cx.run_until_parked();
    let reopened = shell.update(cx, |shell, _| shell.diff.diffs.scope("work"));

    let _removed = std::fs::remove_dir_all(&dir);
    assert_eq!((followed, reopened), (Some(1), Scope::Uncommitted));
}

#[gpui::test]
fn a_picked_key_change_brings_back_a_hidden_diff_and_selects_its_lines(cx: &mut TestAppContext) {
    let dir = std::env::temp_dir().join(format!("obg-key-{}", std::process::id()));
    let (_, _posted) = crate::test_obd::fake_obd(&dir, "{}", MARKED_REPLY);
    let (shell, cx) = work_shell(cx, Some(dir.join("obd.sock")));
    // before the first read lands, so the list alone has to ask for the diff
    shell.update(cx, |shell, cx| {
        shell.diff.column.sides = shell
            .diff
            .column
            .sides
            .picked(Side::Left, Content::KeyChanges);
        shell.diff.column.split.shows = Shows::only(Side::Left);
        cx.notify();
    });
    cx.run_until_parked();

    let row = cx.debug_bounds("key-change-0").expect("the row");
    cx.simulate_click(row.center(), gpui::Modifiers::default());
    cx.run_until_parked();

    let (selected, beside) = shell.update(cx, |shell, _| {
        (
            shell
                .diff
                .diffs
                .get("work")
                .map(|pane| pane.state().selected_text()),
            shell.diff.column.sides.shows(Content::Diff),
        )
    });
    let _gone = std::fs::remove_dir_all(&dir);
    assert_eq!((selected.as_deref(), beside), (Some("+three\n"), true));
}

#[gpui::test]
fn the_ticket_reader_opens_follows_a_link_and_walks_back_out(cx: &mut TestAppContext) {
    const TICKET: &str = r#"{"id":"ID","kind":"Issue","title":"Ticket ID","url":"","status":"OPEN","assignees":[],"fields":[],"description":"<img src=x>","comments":[],"commentCount":0,"parent":{"id":"3","repo":"acme/app","title":"Epic","status":"OPEN"},"children":[]}"#;
    const ROWS: &str = include_str!("../../../proto/fixtures/gui/gui-worklist.full.json");
    let dir = std::env::temp_dir().join(format!("obg-ticket-{}", std::process::id()));
    let (_, _posted) = crate::test_obd::fake_obd_routed(&dir, "{}", |request| {
        let id = request.split_once("?id=").map_or("", |(_, rest)| rest);
        TICKET.replace("ID", id.split(['&', ' ']).next().unwrap_or_default())
    });
    let (shell, cx) = work_shell(cx, Some(dir.join("obd.sock")));
    cx.update(|window, cx| {
        shell.update(cx, |shell, cx| {
            shell.toggle_tab(Tab::Work, window, cx);
        });
    });
    cx.run_until_parked();
    shell.update(cx, |shell, cx| {
        shell.tabs.apply(&ViewKey::Worklist, Ok(ROWS.to_owned()));
        cx.notify();
    });
    cx.run_until_parked();
    let shown = |shell: &Shell| {
        let reader = shell.work.ticket.open.as_ref()?;
        let loaded = match reader.read() {
            TicketRead::Shown(doc) => doc.title.clone(),
            TicketRead::Loading | TicketRead::Failed(_) => String::new(),
        };
        Some((reader.target()?.id.clone(), loaded))
    };
    let mut after = |keys: &str| {
        cx.simulate_keystrokes(keys);
        cx.run_until_parked();
        shell.update(cx, |shell, _| shown(shell))
    };

    let opened = after("enter");
    shell.update(cx, |shell, cx| {
        let link = shell.work.ticket.open.as_ref().and_then(|reader| {
            let mut lines = reader.facts().into_iter();
            lines.find_map(|line| line.open.filter(|target| target.id == "3"))
        });
        ticket_host::follow(shell, link.expect("a parent link"), cx);
    });
    cx.run_until_parked();
    let followed = shell.update(cx, |shell, _| shown(shell));
    let mut after = |keys: &str| {
        cx.simulate_keystrokes(keys);
        cx.run_until_parked();
        shell.update(cx, |shell, _| shown(shell))
    };
    let walked = after("backspace");
    // the first link is picked and opened by key alone
    let picked = after("n enter");
    let returned = after("backspace");
    // the full diff covers the reader, so the first Escape is the diff's
    let seen = [
        opened,
        followed,
        walked,
        picked,
        returned,
        after("alt-shift-d escape"),
        after("escape"),
    ];

    let _removed = std::fs::remove_dir_all(&dir);
    let read = |id: &str| Some((id.to_owned(), format!("Ticket {id}")));
    assert_eq!(
        seen,
        [
            read("2"),
            read("3"),
            read("2"),
            read("3"),
            read("2"),
            read("2"),
            None
        ]
    );
}

#[gpui::test]
fn the_full_diff_closes_back_to_where_it_was_opened(cx: &mut TestAppContext) {
    let dir = std::env::temp_dir().join(format!("obg-full-{}", std::process::id()));
    let (_, _posted) = crate::test_obd::fake_obd(&dir, "{}", DIFF_REPLY);
    let theme = Theme::darcula();
    cx.update(|cx| kit::init(&theme, cx));
    let mut made = None;
    let (_, cx) = cx.add_window_view(|window, cx| {
        let launch = Launch {
            started: Instant::now(),
            options: Options {
                exit_after_first_frame: false,
                report_first_frame: false,
                idle_seconds: None,
                visit_rounds: 0,
                watch_theme: false,
                report_frames: false,
            },
            theme,
            settings: Settings {
                sock: Some(dir.join("obd.sock")),
            },
            stub: None,
            theme_changes: None,
        };
        let mut controller = Controller::new(Workspaces::new(vec![work_card()]), Vec::new());
        controller.open_workspace("work");
        let shell = cx.new(|cx| Shell::new(launch, controller, cx.focus_handle(), window, cx));
        made = Some(shell.clone());
        gpui_component::Root::new(shell, window, cx)
    });
    let shell = made.expect("a shell");
    cx.run_until_parked();
    let headed = shell.update(cx, |shell, _| {
        let agent = shell.shows_agent("work");
        shell.toggle_shell();
        let terminal = shell.shows_agent("work");
        shell.toggle_shell();
        (agent, terminal)
    });
    assert_eq!(headed, (true, false));
    let mut after = |keys: &str| {
        cx.simulate_keystrokes(keys);
        cx.run_until_parked();
        shell.update(cx, |shell, _| {
            (
                shell.full_diff().is_some(),
                shell.placement("work") != Placement::Hidden,
                shell.diff.diffs.get("work").map(|pane| pane.scope()),
            )
        })
    };

    let seen = [
        after("alt-d"),
        after("shift-d"),
        after("t"),
        after("q"),
        after("alt-shift-d"),
        after("escape"),
        after("alt-d"),
        after("alt-shift-d"),
        after("shift-d"),
    ];

    let followed = shell.update(cx, |shell, cx| {
        shell.diff.over.full = Some("work".to_owned());
        shell.follow_loaded("work", Err("gone".to_owned()), cx);
        shell.diff.error.take().map(|(_, message)| message)
    });
    let left = cx.update(|window, cx| {
        shell.update(cx, |shell, cx| {
            shell.diff.over.full = Some("work".to_owned());
            shell.go_to("work", window, cx);
            let by_notice = shell.full_diff().is_none();
            shell.diff.over.full = Some("work".to_owned());
            shell.replay("alt-d", window, cx);
            (by_notice, shell.full_diff().is_none())
        })
    });

    let _removed = std::fs::remove_dir_all(&dir);
    assert_eq!((followed, left), (Some("gone".to_owned()), (true, true)));
    let branch = Some(Scope::Branch);
    let uncommitted = Some(Scope::Uncommitted);
    assert_eq!(
        seen,
        [
            (false, true, branch),
            (true, true, branch),
            (true, true, uncommitted),
            (false, true, uncommitted),
            (true, true, uncommitted),
            (false, true, uncommitted),
            (false, false, uncommitted),
            (true, false, uncommitted),
            (false, false, uncommitted),
        ]
    );
}

#[gpui::test]
fn the_orchestrator_screen_asks_obd_for_the_session_and_a_workspace_leaves_it(
    cx: &mut TestAppContext,
) {
    let dir = std::env::temp_dir().join(format!("obg-orch-{}", std::process::id()));
    let (_, _posted) = crate::test_obd::fake_obd(&dir, r#"{"error":"none"}"#, "{}");
    let theme = Theme::darcula();
    cx.update(|cx| kit::init(&theme, cx));
    let mut made = None;
    let (_, cx) = cx.add_window_view(|window, cx| {
        let launch = Launch {
            started: Instant::now(),
            options: Options {
                exit_after_first_frame: false,
                report_first_frame: false,
                idle_seconds: None,
                visit_rounds: 0,
                watch_theme: false,
                report_frames: false,
            },
            theme,
            settings: Settings {
                sock: Some(dir.join("obd.sock")),
            },
            stub: None,
            theme_changes: None,
        };
        let mut controller = Controller::new(Workspaces::new(vec![work_card()]), Vec::new());
        controller.open_workspace("work");
        let shell = cx.new(|cx| Shell::new(launch, controller, cx.focus_handle(), window, cx));
        made = Some(shell.clone());
        gpui_component::Root::new(shell, window, cx)
    });
    let shell = made.expect("a shell");
    cx.run_until_parked();
    let mut after = |keys: &str| {
        cx.simulate_keystrokes(keys);
        cx.run_until_parked();
        shell.update(cx, |shell, _| {
            let asked = shell
                .panes
                .terminals
                .take_failure(&Terminals::orchestrator_id())
                .is_some_and(|message| message.contains("agent reply"));
            (shell.open_tab(), asked)
        })
    };

    let seen = [after("f1"), after("f2"), after("f1"), after("alt-1")];

    let _removed = std::fs::remove_dir_all(&dir);
    let asked_obd = (Some(Tab::Orchestrator), true);
    assert_eq!(seen, [asked_obd, (None, false), asked_obd, (None, false)]);
}

#[gpui::test]
fn the_orchestrator_pane_reaches_the_right_edge_of_the_window(cx: &mut TestAppContext) {
    let theme = Theme::darcula();
    cx.update(|cx| kit::init(&theme, cx));
    let (_, cx) = cx.add_window_view(|window, cx| {
        let launch = Launch {
            started: Instant::now(),
            options: Options {
                exit_after_first_frame: false,
                report_first_frame: false,
                idle_seconds: None,
                visit_rounds: 0,
                watch_theme: false,
                report_frames: false,
            },
            theme,
            settings: Settings { sock: None },
            stub: None,
            theme_changes: None,
        };
        let controller = Controller::new(Workspaces::new(vec![work_card()]), Vec::new());
        let shell = cx.new(|cx| Shell::new(launch, controller, cx.focus_handle(), window, cx));
        gpui_component::Root::new(shell, window, cx)
    });
    cx.simulate_keystrokes("f1");
    cx.run_until_parked();

    let pane = cx.debug_bounds("orchestrator-pane").expect("the pane");
    let window_width = cx.update(|window, _| window.viewport_size().width);
    assert_eq!(pane.right(), window_width);
}

#[gpui::test]
fn a_thread_resolved_by_mouse_asks_first(cx: &mut TestAppContext) {
    let (shell, cx) = bare_shell(cx);
    let target = ob_gui_views::ReviewTarget {
        repo: "acme/api".to_owned(),
        number: 1,
        order: Some(1),
        ci: None,
        updated: String::new(),
        since: None,
        head: None,
    };
    let diff = "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1 +1 @@\n-a\n+b\n";
    let view = serde_json::json!({ "repos": [{ "repo": "acme/api", "diff": diff }] });
    let said = include_str!("../../../proto/fixtures/gui/gui-pr-threads.full.json")
        .replace("src/app.ts", "a.rs")
        .replace("\"line\": 12", "\"line\": 1")
        .replace("\"resolved\": true", "\"resolved\": false");

    shell.update_in(cx, |shell, window, cx| {
        let job = shell
            .reviews
            .diff
            .want(vec![target.clone()])
            .expect("a read");
        let read = (
            target,
            serde_json::from_value(view).map_err(|error| error.to_string()),
            Ok(serde_json::from_str(&said).expect("fixture")),
        );
        let loaded = ReadDiffs {
            ticket: job.ticket,
            reads: vec![read],
        };
        assert!(shell.reviews.diff.install(loaded, Theme::darcula()));
        let press = |name: &str, modifiers| Key {
            name: name.to_owned(),
            modifiers,
        };
        shell.reviews.diff.key(&press("d", Modifiers::SHIFT));
        for _ in 0..20 {
            if shell
                .reviews
                .diff
                .pane()
                .is_some_and(|pane| pane.state().on_thread())
            {
                break;
            }
            shell.reviews.diff.key(&press("j", Modifiers::NONE));
        }
        assert!(
            shell
                .reviews
                .diff
                .pane()
                .is_some_and(|pane| pane.state().on_thread())
        );
        reviews_host::pick_in_review_diff(shell, Pick::Command(Command::ResolveThread), window, cx);
    });
    cx.run_until_parked();

    assert!(cx.update(Window::has_active_dialog));
}

pub(super) fn bare_shell(cx: &mut TestAppContext) -> (Entity<Shell>, &mut VisualTestContext) {
    let theme = Theme::darcula();
    cx.update(|cx| kit::init(&theme, cx));
    let mut made = None;
    let (_, cx) = cx.add_window_view(|window, cx| {
        let launch = Launch {
            started: Instant::now(),
            options: Options {
                exit_after_first_frame: false,
                report_first_frame: false,
                idle_seconds: None,
                visit_rounds: 0,
                watch_theme: false,
                report_frames: false,
            },
            theme,
            settings: Settings { sock: None },
            stub: None,
            theme_changes: None,
        };
        let controller = Controller::new(Workspaces::new(Vec::new()), Vec::new());
        let shell = cx.new(|cx| Shell::new(launch, controller, cx.focus_handle(), window, cx));
        made = Some(shell.clone());
        gpui_component::Root::new(shell, window, cx)
    });
    let shell = made.expect("a shell");
    // A shown workspace attaches its terminal, which must never reach this machine's sessions.
    shell.update(cx, |shell, _| {
        shell.panes.terminals = Terminals::new(PathBuf::from("/dev/null/obg"), Theme::darcula());
        shell.diff.column.split = Split::default();
        shell.launched.root = PathBuf::from("/dev/null/obg");
    });
    (shell, cx)
}

#[gpui::test]
fn cinema_and_full_give_either_panel_the_window_and_esc_brings_the_agent_back(
    cx: &mut TestAppContext,
) {
    let (shell, cx) = bare_shell(cx);
    shell.update(cx, |shell, cx| {
        let two = listed(&[("work", "idle"), ("other", "idle")]);
        shell.controller.apply_sidebar(&two).expect("reads");
        shell.controller.open_workspace("work");
        cx.notify();
    });
    cx.simulate_resize(gpui::size(px(1600.0), px(1000.0)));
    cx.run_until_parked();
    cx.update(|window, cx| shell.update(cx, |shell, cx| window.focus(&shell.window.focus, cx)));
    let press = |cx: &mut VisualTestContext, keys: &str| {
        cx.simulate_keystrokes(keys);
        cx.run_until_parked();
        shell.read_with(cx, |shell, _| {
            (
                split_view::drawn_sides(shell, "work").len(),
                split_view::sessions_shown(shell, "work").is_empty(),
                view_mode_host::full(shell).is_some(),
            )
        })
    };
    let beside = (2, false, false);
    let cinema = (1, true, false);
    let full = (1, true, true);

    for content in [Content::Browser, Content::Artifacts] {
        shell.update(cx, |shell, cx| {
            shell.diff.column.sides = Sides::default().picked(Side::Right, content);
            cx.notify();
        });

        let seen = [
            "shift-c", "shift-c", "shift-f", "shift-c", "escape", "shift-f", "escape",
        ]
        .map(|keys| press(cx, keys));

        assert_eq!(
            seen,
            [cinema, beside, full, cinema, beside, full, beside],
            "{content:?}"
        );
    }

    // every chord that asks for a hidden pane ends the mode and shows it
    shell.update(cx, |shell, cx| {
        shell.diff.column.sides = Sides::default().picked(Side::Left, Content::Browser);
        cx.notify();
    });
    for chord in ["alt-a", "alt-z", "alt-d"] {
        shell.update(cx, |shell, cx| {
            shell.diff.column.split.shows = Shows::only(Side::Left);
            cx.notify();
        });
        press(cx, "shift-c");
        assert_eq!(press(cx, chord).0, 2, "{chord}");
    }
    shell.update(cx, |shell, _| shell.diff.column.blur());
    assert_eq!(press(cx, "shift-c"), cinema);
    cx.update(|window, cx| shell.update(cx, |shell, cx| shell.go_to("other", window, cx)));
    cx.run_until_parked();
    assert_eq!(
        shell.read_with(cx, |shell, _| split_view::drawn_sides(shell, "other").len()),
        2
    );
}

#[gpui::test]
fn a_panel_in_its_own_window_leaves_its_side_until_that_window_closes(cx: &mut TestAppContext) {
    let (shell, cx) = bare_shell(cx);
    shell.update(cx, |shell, cx| {
        let two = listed(&[("work", "idle"), ("other", "idle")]);
        shell.controller.apply_sidebar(&two).expect("reads");
        shell.controller.open_workspace("work");
        cx.notify();
    });
    cx.simulate_resize(gpui::size(px(1600.0), px(1000.0)));
    cx.run_until_parked();
    let sides = |cx: &VisualTestContext| shell.read_with(cx, |shell, _| shell.diff.column.sides);

    for panel in [Panel::Browser, Panel::Artifacts] {
        let before = Sides::default().picked(Side::Right, panel.content());
        let move_out = |cx: &mut VisualTestContext| {
            cx.update(|window, cx| {
                shell.update(cx, |shell, cx| {
                    shell.diff.column.sides = before;
                    popout_host::move_out(shell, panel, window, cx);
                });
            });
            cx.run_until_parked();
            cx.windows()
        };

        let windows = move_out(cx);
        assert_eq!(
            (windows.len(), sides(cx).shows(panel.content())),
            (2, false),
            "{panel:?}"
        );
        // the next start opens with it in the column
        assert_eq!(
            shell.read_with(cx, |shell, _| popout_host::saved_sides(shell)),
            before,
            "{panel:?}"
        );
        // its button and key bring the window forward, not the side back
        cx.update(|window, cx| {
            shell.update(cx, |shell, cx| match panel {
                Panel::Browser => browser_host::toggle(shell, window, cx),
                Panel::Artifacts => artifacts_host::toggle(shell, Content::Artifacts, window, cx),
            });
        });
        cx.run_until_parked();
        assert!(!sides(cx).shows(panel.content()), "{panel:?}");

        let main = cx.update(|window, _| window.window_handle());
        for popped in windows.into_iter().filter(|window| *window != main) {
            for ws in ["other", "work"] {
                shell.update(cx, |shell, cx| {
                    shell.controller.open_workspace(ws);
                    cx.notify();
                });
                cx.run_until_parked();
                assert_eq!(
                    VisualTestContext::from_window(popped, cx).window_title(),
                    Some(format!("{} · {ws}", panel.content().label()))
                );
            }
            cx.update(|_, cx| popped.update(cx, |_, window, _| window.remove_window()))
                .expect("the panel's window");
        }
        cx.run_until_parked();
        assert_eq!((cx.windows().len(), sides(cx)), (1, before), "{panel:?}");

        // picking it in a side takes it back too
        move_out(cx);
        shell.update(cx, |shell, cx| {
            shell.diff.column.sides = before;
            cx.notify();
        });
        cx.run_until_parked();
        assert_eq!((cx.windows().len(), sides(cx)), (1, before), "{panel:?}");
    }
}

#[gpui::test]
fn alt_o_shows_the_artifacts_over_the_diff_column_and_puts_it_back(cx: &mut TestAppContext) {
    let (shell, cx) = bare_shell(cx);
    shell.update(cx, |shell, cx| {
        let one = r#"{"workspaces":[{"ws":"work","agent":{"state":"idle"},"repos":[],"iceboxed":false,"blocked":false}]}"#;
        shell.controller.apply_sidebar(one).expect("reads");
        shell.controller.open_workspace("work");
        cx.notify();
    });
    cx.simulate_resize(gpui::size(px(1600.0), px(1000.0)));
    cx.run_until_parked();
    cx.update(|window, cx| shell.update(cx, |shell, cx| window.focus(&shell.window.focus, cx)));

    let right = |cx: &mut VisualTestContext| {
        cx.simulate_keystrokes("alt-o");
        cx.run_until_parked();
        shell.read_with(cx, |shell, _| shell.diff.column.sides.of(Side::Right))
    };

    let before = shell.read_with(cx, |shell, _| shell.diff.column.sides.of(Side::Right));

    assert_eq!(
        [before, right(cx), right(cx)],
        [Content::Diff, Content::Artifacts, Content::Diff]
    );
}

#[gpui::test]
fn a_plan_offers_approval_only_while_its_document_waits(cx: &mut TestAppContext) {
    let (shell, cx) = bare_shell(cx);
    shell.update(cx, |shell, cx| {
        let one = listed(&[("work", "idle")]);
        shell.controller.apply_sidebar(&one).expect("reads");
        shell.controller.open_workspace("work");
        cx.notify();
    });
    cx.simulate_resize(gpui::size(px(1600.0), px(1000.0)));
    cx.run_until_parked();
    cx.update(|window, cx| shell.update(cx, |shell, cx| window.focus(&shell.window.focus, cx)));
    cx.simulate_keystrokes("alt-o");
    cx.run_until_parked();
    shell.update(cx, |shell, cx| {
        let rows = r#"{"artifacts":[{"ws":"work","id":"a","kind":"plan","title":"Plan","source":"plan mode","at":1}]}"#;
        let list = ViewKey::Artifacts(Some("work".to_owned()));
        artifacts_host::read(shell, &list, &Ok(rows.to_owned()), cx);
        cx.notify();
    });
    cx.run_until_parked();
    // The list read asked for the text, which fails with no server: answer it as one would.
    shell.update(cx, |shell, cx| {
        let rows = r##"{"artifacts":[{"ws":"work","id":"a","kind":"plan","title":"Plan","source":"plan mode","at":1,"text":"# Plan"}]}"##;
        let one = ViewKey::Artifact("work".to_owned(), "a".to_owned());
        artifacts_host::read(shell, &one, &Ok(rows.to_owned()), cx);
        cx.notify();
    });
    let offered = |cx: &mut VisualTestContext, requests: &str| {
        shell.update(cx, |shell, cx| {
            artifacts_host::plan_view::requests_read(shell, requests);
            cx.notify();
        });
        cx.run_until_parked();
        cx.debug_bounds("artifact-plan").is_some()
    };
    let waiting = r##"{"rows":[{"id":"chat:work:r1","ws":"work","argv":[],"cwd":"/","why":"","tainted":false,"taint":[],"createdAt":0,"expiresAt":1,"status":"pending","digest":"r1","kind":"prompt","prompt":{"request":"r1","plan":"# Plan"}}]}"##;

    assert_eq!(
        [
            offered(cx, r#"{"rows":[]}"#),
            offered(cx, waiting),
            offered(cx, r#"{"rows":[]}"#)
        ],
        [false, true, false]
    );

    // A plan waiting elsewhere never replaces the one on screen.
    shell.update(cx, |shell, cx| {
        let rows = r#"{"artifacts":[{"ws":"work","id":"a","kind":"plan","title":"Plan","source":"plan mode","at":1},{"ws":"other","id":"b","kind":"plan","title":"Other","source":"plan mode","at":2}]}"#;
        let list = ViewKey::Artifacts(Some("work".to_owned()));
        artifacts_host::read(shell, &list, &Ok(rows.to_owned()), cx);
        cx.notify();
    });
    let both = r##"{"rows":[{"id":"chat:work:r1","ws":"work","argv":[],"cwd":"/","why":"","tainted":false,"taint":[],"createdAt":0,"expiresAt":1,"status":"pending","digest":"r1","kind":"prompt","prompt":{"request":"r1","plan":"# Plan"}},{"id":"chat:other:r2","ws":"other","argv":[],"cwd":"/","why":"","tainted":false,"taint":[],"createdAt":0,"expiresAt":1,"status":"pending","digest":"r2","kind":"prompt","prompt":{"request":"r2","plan":"# Other"}}]}"##;
    assert!(offered(cx, both));

    // `y` answers: with no server the post fails, and only that failure shows the key took.
    offered(cx, waiting);
    cx.simulate_keystrokes("y");
    cx.run_until_parked();
    let said = shell.update(cx, |shell, _| {
        shell
            .reports
            .errors
            .newest()
            .filter(|fault| fault.message.starts_with("plan not answered"))
            .count()
    });

    assert_eq!(said, 1);

    // The Plan side draws the same plan and its buttons, in the artifacts' place.
    shell.update_in(cx, |shell, window, cx| {
        shell.layers.overlay = Overlay::Composer;
        artifacts_host::show_plan(shell, window, cx);
    });
    offered(cx, waiting);
    let sides = shell.read_with(cx, |shell, _| {
        let sides = shell.diff.column.sides;
        [Content::Plan, Content::Artifacts].map(|content| sides.shows(content))
    });

    // Show plan takes the keyboard back for `y` when the side already shows.
    let focused = shell.update_in(cx, |shell, window, cx| {
        window.focus(&cx.focus_handle(), cx);
        artifacts_host::show_plan(shell, window, cx);
        shell.window.focus.is_focused(window)
    });
    assert!(focused);

    assert_eq!(
        (sides, cx.debug_bounds("artifact-plan").is_some()),
        ([true, false], true)
    );
}

#[gpui::test]
fn a_comment_on_a_paragraph_survives_a_send_that_fails(cx: &mut TestAppContext) {
    let (shell, cx) = bare_shell(cx);
    shell.update(cx, |shell, cx| {
        let one = listed(&[("work", "idle")]);
        shell.controller.apply_sidebar(&one).expect("reads");
        shell.controller.open_workspace("work");
        cx.notify();
    });
    cx.simulate_resize(gpui::size(px(1600.0), px(1000.0)));
    cx.run_until_parked();
    cx.update(|window, cx| shell.update(cx, |shell, cx| window.focus(&shell.window.focus, cx)));
    cx.simulate_keystrokes("alt-o");
    cx.run_until_parked();
    shell.update(cx, |shell, cx| {
        let rows = r#"{"artifacts":[{"ws":"work","id":"a","kind":"plan","title":"Plan","source":"tmp","at":1}]}"#;
        let list = ViewKey::Artifacts(Some("work".to_owned()));
        artifacts_host::read(shell, &list, &Ok(rows.to_owned()), cx);
        cx.notify();
    });
    cx.run_until_parked();
    // The list read asked for the text, which fails with no server: answer it as one would.
    shell.update(cx, |shell, cx| {
        let rows = r##"{"artifacts":[{"ws":"work","id":"a","kind":"plan","title":"Plan","source":"tmp","at":1,"text":"# Plan\n\nAdd the store."}]}"##;
        let one = ViewKey::Artifact("work".to_owned(), "a".to_owned());
        artifacts_host::read(shell, &one, &Ok(rows.to_owned()), cx);
        cx.notify();
    });
    cx.run_until_parked();

    cx.simulate_keystrokes("c");
    cx.run_until_parked();
    let block = cx.debug_bounds("artifact-block-1").expect("a paragraph");
    cx.simulate_click(block.center(), gpui::Modifiers::none());
    cx.run_until_parked();
    assert!(
        cx.debug_bounds("artifact-draft").is_some(),
        "the click opens a comment"
    );
    cx.simulate_keystrokes("w h y enter");
    cx.run_until_parked();
    let written = shell.read_with(cx, |shell, _| artifacts_host::comments_view::held(shell));
    cx.simulate_keystrokes("ctrl-enter");
    cx.run_until_parked();

    let (kept, logged) = shell.read_with(cx, |shell, _| {
        (
            artifacts_host::comments_view::held(shell),
            shell
                .reports
                .errors
                .newest()
                .any(|fault| fault.message.starts_with("work: comments not sent")),
        )
    });
    assert_eq!(written, [("why".to_owned(), false)]);
    assert_eq!((kept, logged), (written, true));

    // the artifacts' own window takes a comment too
    let main = cx.update(|window, _| window.window_handle());
    cx.update(|window, cx| {
        shell.update(cx, |shell, cx| {
            popout_host::move_out(shell, Panel::Artifacts, window, cx);
        });
    });
    cx.run_until_parked();
    let popped = cx.windows().into_iter().find(|window| *window != main);
    let mut popped = VisualTestContext::from_window(popped.expect("the panel's window"), cx);
    let block = popped
        .debug_bounds("artifact-block-0")
        .expect("the heading");
    popped.simulate_click(block.center(), gpui::Modifiers::none());
    popped.run_until_parked();
    popped.simulate_keystrokes("o k enter");
    popped.run_until_parked();
    assert_eq!(
        shell.read_with(&popped, |shell, _| artifacts_host::comments_view::held(
            shell
        )
        .len()),
        2
    );
}

#[gpui::test]
fn alt_k_puts_the_tasks_beside_the_agent_and_gives_the_side_back(cx: &mut TestAppContext) {
    let (shell, cx) = bare_shell(cx);
    shell.update(cx, |shell, cx| {
        let one = listed(&[("work", "idle")]);
        shell.controller.apply_sidebar(&one).expect("reads");
        shell.controller.open_workspace("work");
        cx.notify();
    });
    cx.simulate_resize(gpui::size(px(1600.0), px(1000.0)));
    cx.run_until_parked();
    cx.update(|window, cx| shell.update(cx, |shell, cx| window.focus(&shell.window.focus, cx)));

    let press = |cx: &mut VisualTestContext| {
        cx.simulate_keystrokes("alt-k");
        cx.run_until_parked();
        cx.debug_bounds("tasks-panel").is_some()
    };

    assert_eq!([press(cx), press(cx)], [true, false]);
    assert!(press(cx));
    cx.simulate_keystrokes("alt-d");
    cx.run_until_parked();
    assert!(cx.debug_bounds("tasks-panel").is_none());
}

#[gpui::test]
fn alt_u_puts_the_inbox_over_the_tasks_and_gives_them_back(cx: &mut TestAppContext) {
    let (shell, cx) = bare_shell(cx);
    shell.update(cx, |shell, cx| {
        let one = listed(&[("work", "idle")]);
        shell.controller.apply_sidebar(&one).expect("reads");
        shell.controller.open_workspace("work");
        cx.notify();
    });
    cx.simulate_resize(gpui::size(px(1600.0), px(1000.0)));
    cx.run_until_parked();

    let drawn = ["alt-u", "alt-k", "alt-u", "alt-u"].map(|chord| {
        cx.simulate_keystrokes(chord);
        cx.run_until_parked();
        ["inbox-panel", "tasks-panel"].map(|panel| cx.debug_bounds(panel).is_some())
    });

    assert_eq!(
        drawn,
        [[true, false], [false, true], [true, false], [false, true]]
    );
}

#[gpui::test]
fn the_read_panes_are_drawn_on_either_side_and_in_one_pane(cx: &mut TestAppContext) {
    let (shell, cx) = bare_shell(cx);
    shell.update(cx, |shell, cx| {
        let one = listed(&[("work", "idle")]);
        shell.controller.apply_sidebar(&one).expect("reads");
        shell.controller.open_workspace("work");
        cx.notify();
    });
    let panels = [
        (Content::Tasks, "tasks-panel"),
        (Content::Inbox, "inbox-panel"),
        (Content::Feedback, "feedback-panel"),
        (Content::Ci, "ci-panel"),
        (Content::Requests, "requests-pane"),
    ];

    cx.simulate_resize(gpui::size(px(1600.0), px(1000.0)));
    cx.run_until_parked();
    for side in [Side::Left, Side::Right] {
        for (content, panel) in panels {
            shell.update(cx, |shell, cx| {
                shell.diff.column.sides = Sides::default().picked(side, content);
                cx.notify();
            });
            cx.run_until_parked();

            assert!(cx.debug_bounds(panel).is_some(), "{content:?} on {side:?}");
        }
    }

    shell.update(cx, |shell, _| shell.diff.column.sides = Sides::default());
    cx.simulate_resize(gpui::size(px(700.0), px(900.0)));
    cx.run_until_parked();
    for (content, panel) in panels {
        let drawn = [(), ()].map(|()| {
            shell.update(cx, |shell, cx| content_host::toggle(shell, content, cx));
            cx.run_until_parked();
            cx.debug_bounds(panel).is_some()
        });

        assert_eq!(drawn, [true, false], "{content:?} in one pane");
    }
}

#[gpui::test]
fn the_inbox_icon_shows_a_side_and_a_press_on_a_handled_row_shows_the_turns(
    cx: &mut TestAppContext,
) {
    let (shell, cx) = bare_shell(cx);
    shell.update(cx, |shell, cx| {
        let one = listed(&[("work", "idle")]);
        shell.controller.apply_sidebar(&one).expect("reads");
        shell.controller.open_workspace("work");
        cx.notify();
    });
    cx.simulate_resize(gpui::size(px(1600.0), px(1000.0)));
    cx.run_until_parked();

    shell.update(cx, |shell, cx| {
        let press = crate::indicators_view::Act::Press(indicators::Kind::Inbox);
        header_host::peek_indicator(shell, press, cx);
        let inbox = r#"{"ws":"work","handled":1,"events":[{"category":"info","summary":"Old",
            "ageSecs":1,"read":true,"stuck":false,"id":"old","atMs":1,"turnAt":1}]}"#;
        shell.tab_read(&ViewKey::Inbox("work".to_owned()), Ok(inbox.to_owned()), cx);
    });
    cx.run_until_parked();
    let row = |cx: &mut VisualTestContext| cx.debug_bounds("inbox-row-old").expect("a row");
    let closed = row(cx);
    cx.simulate_click(closed.center(), gpui::Modifiers::default());
    cx.run_until_parked();

    let (chosen, shown) = shell.read_with(cx, |shell, _| {
        let sides = shell.diff.column.sides;
        let shown = [Content::Inbox, Content::Turns].map(|content| sides.shows(content));

        (shell.inbox.opened("old"), shown)
    });
    assert_eq!((chosen, shown), (Some(true), [true, true]));
}

#[gpui::test]
fn a_press_on_an_unread_row_says_it_is_not_handled_yet(cx: &mut TestAppContext) {
    let (shell, cx) = bare_shell(cx);
    shell.update(cx, |shell, cx| {
        let one = listed(&[("work", "idle")]);
        shell.controller.apply_sidebar(&one).expect("reads");
        shell.controller.open_workspace("work");
        cx.notify();
    });
    cx.simulate_resize(gpui::size(px(1600.0), px(1000.0)));
    cx.run_until_parked();

    shell.update(cx, |shell, cx| {
        let press = crate::indicators_view::Act::Press(indicators::Kind::Inbox);
        header_host::peek_indicator(shell, press, cx);
        let inbox = r#"{"ws":"work","handled":0,"events":[{"category":"info","summary":"New",
            "ageSecs":1,"read":false,"stuck":false,"id":"new","atMs":1}]}"#;
        shell.tab_read(&ViewKey::Inbox("work".to_owned()), Ok(inbox.to_owned()), cx);
    });
    cx.run_until_parked();
    let row = cx.debug_bounds("inbox-row-new").expect("a row");
    cx.simulate_click(row.center(), gpui::Modifiers::default());
    cx.run_until_parked();

    let (notice, turns) = shell.read_with(cx, |shell, _| {
        (
            shell.reports.notice.clone(),
            shell.diff.column.sides.shows(Content::Turns),
        )
    });
    assert_eq!((notice.as_deref(), turns), (Some("Not handled yet"), false));
}

#[gpui::test]
fn the_artifacts_icon_lists_what_there_is_and_opens_the_one_picked(cx: &mut TestAppContext) {
    let (shell, cx) = bare_shell(cx);
    shell.update(cx, |shell, cx| {
        let one = listed(&[("work", "idle")]);
        shell.controller.apply_sidebar(&one).expect("reads");
        shell.controller.open_workspace("work");
        cx.notify();
    });
    cx.simulate_resize(gpui::size(px(1600.0), px(1000.0)));
    cx.run_until_parked();
    let none = cx.debug_bounds("header-artifacts").is_none();

    shell.update(cx, |shell, cx| {
        let rows = r#"{"artifacts":[
            {"ws":"work","id":"a","kind":"plan","title":"Plan","source":"tmp","at":2},
            {"ws":"work","id":"b","kind":"review","title":"Review","source":"tmp","at":1}]}"#;
        let key = ViewKey::Artifacts(Some("work".to_owned()));
        artifacts_host::read(shell, &key, &Ok(rows.to_owned()), cx);
        cx.notify();
    });
    cx.run_until_parked();

    let picked = ["artifact-row-b", "artifact-row-a"].map(|row| {
        let icon = cx.debug_bounds("header-artifacts").expect("an icon");
        cx.simulate_mouse_move(icon.center(), None, gpui::Modifiers::default());
        cx.run_until_parked();
        // a review starts folded behind its head
        if cx.debug_bounds(row).is_none() {
            let head = cx.debug_bounds("artifact-head-Reviews").expect("a head");
            cx.simulate_mouse_move(head.center(), None, gpui::Modifiers::default());
            cx.simulate_click(head.center(), gpui::Modifiers::default());
            cx.run_until_parked();
        }
        let at = cx.debug_bounds(row).expect(row).center();
        cx.simulate_mouse_move(at, None, gpui::Modifiers::default());
        cx.simulate_click(at, gpui::Modifiers::default());
        cx.run_until_parked();
        shell.read_with(cx, |shell, _| {
            (
                shell.diff.column.sides.of(Side::Right),
                artifacts_host::picked(shell),
            )
        })
    });

    assert!(none);
    assert_eq!(
        picked,
        ["b", "a"].map(|id| (Content::Artifacts, Some(id.to_owned())))
    );
}

#[gpui::test]
fn the_header_button_opens_and_closes_the_turns_in_one_pane_and_in_a_split(
    cx: &mut TestAppContext,
) {
    let (shell, cx) = bare_shell(cx);
    shell.update(cx, |shell, cx| {
        let one = r#"{"workspaces":[{"ws":"work","agent":{"state":"idle"},"repos":[],"iceboxed":false,"blocked":false}]}"#;
        shell.controller.apply_sidebar(one).expect("reads");
        shell.controller.open_workspace("work");
        cx.notify();
    });

    for width in [700.0, 1600.0] {
        cx.simulate_resize(gpui::size(px(width), px(900.0)));
        cx.run_until_parked();

        let drawn = [(); 2].map(|()| {
            let button = cx.debug_bounds("header-turns").expect("a button");
            cx.simulate_click(button.center(), gpui::Modifiers::default());
            cx.run_until_parked();
            shell.read_with(cx, |shell, _| split_view::turns_drawn(shell))
        });

        assert_eq!(drawn, [true, false], "{width}");
    }
}

#[gpui::test]
fn the_header_button_closes_unfocused_turns_and_shows_covered_ones(cx: &mut TestAppContext) {
    let (shell, cx) = bare_shell(cx);
    shell.update(cx, |shell, cx| {
        let one = r#"{"workspaces":[{"ws":"work","agent":{"state":"idle"},"repos":[],"iceboxed":false,"blocked":false}]}"#;
        shell.controller.apply_sidebar(one).expect("reads");
        shell.controller.open_workspace("work");
        cx.notify();
    });
    cx.simulate_resize(gpui::size(px(1600.0), px(900.0)));
    cx.run_until_parked();
    let press = |cx: &mut VisualTestContext| {
        let button = cx.debug_bounds("header-turns").expect("a button");
        cx.simulate_click(button.center(), gpui::Modifiers::default());
        cx.run_until_parked();
        shell.read_with(cx, |shell, _| shell.turns_shown())
    };

    let opened = press(cx);
    shell.update(cx, |shell, _| shell.focus_turns(false));
    let closed = press(cx);
    let reopened = press(cx);
    shell.update(cx, |shell, cx| {
        shell.layers.overlay = Overlay::Composer;
        cx.notify();
    });
    cx.run_until_parked();
    let uncovered = press(cx);

    assert_eq!(
        [opened, closed, reopened, uncovered],
        [true, false, true, true]
    );
}

#[gpui::test]
fn the_turns_keep_their_side_across_a_screen_without_panels(cx: &mut TestAppContext) {
    let (shell, cx) = bare_shell(cx);
    shell.update(cx, |shell, cx| {
        let one = r#"{"workspaces":[{"ws":"work","agent":{"state":"idle"},"repos":[],"iceboxed":false,"blocked":false}]}"#;
        shell.controller.apply_sidebar(one).expect("reads");
        shell.controller.open_workspace("work");
        cx.notify();
    });
    cx.run_until_parked();
    cx.update(|window, cx| shell.update(cx, |shell, cx| shell.toggle_turns(window, cx)));

    for screen in [Screen::Work, Screen::Fleet] {
        let row = SCREENS
            .iter()
            .find(|row| row.screen == screen)
            .expect("a row");
        cx.update(|window, cx| {
            shell.update(cx, |shell, cx| shell.show_screen(row, window, cx));
        });
        cx.run_until_parked();
    }

    let left = shell.read_with(cx, |shell, _| shell.diff.column.sides.of(Side::Left));
    assert_eq!(left, Content::Turns);
}

#[gpui::test]
fn a_left_click_on_a_card_opens_its_workspace_and_a_right_click_does_not(cx: &mut TestAppContext) {
    let (shell, cx) = bare_shell(cx);
    shell.update(cx, |shell, cx| {
        let one = r#"{"workspaces":[{"ws":"work","agent":{"state":"idle"},"repos":[],"iceboxed":false,"blocked":false}]}"#;
        shell.controller.apply_sidebar(one).expect("reads");
        cx.notify();
    });
    cx.run_until_parked();
    let focused = |shell: &Shell| shell.controller.workspaces().focused().map(str::to_owned);

    let full = cx.debug_bounds("card-work").expect("a card");
    cx.simulate_mouse_down(
        full.center(),
        MouseButton::Right,
        gpui::Modifiers::default(),
    );
    cx.simulate_mouse_up(
        full.center(),
        MouseButton::Right,
        gpui::Modifiers::default(),
    );
    cx.run_until_parked();
    let after_right = shell.read_with(cx, |shell, _| focused(shell));
    cx.simulate_keystrokes("escape");

    // Work lists nothing, so the other screen a card is clicked from is Reviews.
    shell.update(cx, |shell, cx| {
        let review = r#"{"workspaces":[{"ws":"work","agent":{"state":"idle"},"repos":[],"iceboxed":false,"blocked":false,"review":true}]}"#;
        shell.controller.apply_sidebar(review).expect("reads");
        cx.notify();
    });
    let seen: Vec<_> = [false, true]
        .into_iter()
        .map(|compact| {
            if compact {
                shell.update(cx, |shell, cx| {
                    shell.controller.close_tab();
                    cx.notify();
                });
                cx.update(|window, cx| {
                    shell.update(cx, |shell, cx| shell.replay("v", window, cx));
                });
            }
            shell.update(cx, |shell, cx| {
                shell.layers.overlay = Overlay::Tab(Tab::Prs);
                cx.notify();
            });
            cx.run_until_parked();
            let card = cx.debug_bounds("card-work").expect("a card");
            cx.simulate_click(card.center(), gpui::Modifiers::default());
            cx.run_until_parked();
            shell.read_with(cx, |shell, _| {
                (focused(shell), shell.open_tab(), shell.controller.compact())
            })
        })
        .collect();

    let work = Some("work".to_owned());
    assert_eq!(after_right, None);
    assert_eq!(seen, [(work.clone(), None, false), (work, None, true)]);
}

#[gpui::test]
fn leaving_the_prs_screen_by_any_route_stops_listing_your_own(cx: &mut TestAppContext) {
    let (shell, cx) = bare_shell(cx);

    let seen: Vec<bool> = [Overlay::Tab(Tab::Mine), Overlay::None]
        .into_iter()
        .map(|overlay| {
            shell.update(cx, |shell, cx| {
                shell.layers.overlay = overlay;
                cx.notify();
            });
            cx.run_until_parked();
            shell.read_with(cx, |shell, _| shell.tabs.prs().yours())
        })
        .collect();

    assert_eq!(seen, [true, false]);
}

#[gpui::test]
fn a_card_action_on_the_prs_screen_runs_on_its_workspace(cx: &mut TestAppContext) {
    let (shell, cx) = bare_shell(cx);
    shell.update(cx, |shell, cx| {
        let one = listed(&[("work", "idle")]);
        shell.controller.apply_sidebar(&one).expect("reads");
        cx.notify();
    });
    let prs = SCREENS
        .iter()
        .find(|row| row.screen == Screen::Prs)
        .expect("a row");

    let sent = cx.update(|window, cx| {
        shell.update(cx, |shell, cx| {
            shell.controller.search("elsewhere");
            shell.show_screen(prs, window, cx);
            shell.choose("work", ob_gui_api::Action::Freeze, window, cx);

            (
                shell.reach.actions.sent(),
                shell.controller.workspaces().focused().map(str::to_owned),
            )
        })
    });

    assert_eq!(sent, (1, Some("work".to_owned())));
}

#[gpui::test]
fn the_review_panel_attaches_to_a_running_session_and_starts_none(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let reviews =
        include_str!("../../../proto/fixtures/gui/gui-prs.reviews.json").replace("review-7", "ws1");
    let (shell, cx) = bare_shell(cx);
    for (running, name) in [(false, "review-idle"), (true, "review-running")] {
        let root = PathBuf::from("/tmp").join(format!("obg-{name}-{}", std::process::id()));
        let host = crate::test_ptyd::fake_host(&root, [crate::test_ptyd::Attach::Hold]);
        host.lock().expect("lock").running = running;
        shell.update(cx, |shell, cx| {
            shell.panes.terminals = Terminals::new(root.clone(), Theme::darcula());
            shell.reviews.agent = review_agent::ReviewAgent::default();
            shell
                .tabs
                .apply(&ViewKey::Prs(PrKind::Reviews), Ok(reviews.clone()));
            shell.layers.overlay = Overlay::Tab(Tab::Prs);
            cx.notify();
        });
        let begun = Instant::now();
        while shell.read_with(cx, |shell, _| !shell.reviews.agent.answered()) {
            assert!(begun.elapsed() < Duration::from_secs(5), "no check: {name}");
            cx.run_until_parked();
            std::thread::yield_now();
        }
        cx.run_until_parked();

        assert!(cx.debug_bounds("review-agent").is_some(), "{name}");
        assert_eq!(cx.debug_bounds("start-agent").is_some(), !running, "{name}");
        assert_eq!(
            shell.read_with(cx, |shell, _| shell.panes.terminals.has("agent-ws1")),
            running,
            "{name}"
        );
        std::fs::remove_dir_all(&root).expect("removes");
    }
}

#[gpui::test]
fn the_review_panel_offers_a_start_once_its_session_ends(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let reviews =
        include_str!("../../../proto/fixtures/gui/gui-prs.reviews.json").replace("review-7", "ws1");
    let (shell, cx) = bare_shell(cx);
    let root = PathBuf::from("/tmp").join(format!("obg-review-ended-{}", std::process::id()));
    // a replacement attached before the session stops must end too
    let exits = std::iter::repeat_with(|| crate::test_ptyd::Attach::Exit).take(1000);
    let host = crate::test_ptyd::fake_host(&root, exits);
    shell.update(cx, |shell, cx| {
        shell.panes.terminals = Terminals::new(root.clone(), Theme::darcula());
        shell
            .tabs
            .apply(&ViewKey::Prs(PrKind::Reviews), Ok(reviews.clone()));
        shell.layers.overlay = Overlay::Tab(Tab::Prs);
        cx.notify();
    });
    let until = |cx: &mut VisualTestContext, has: bool| {
        let begun = Instant::now();
        while shell.read_with(cx, |shell, _| shell.panes.terminals.has("agent-ws1")) != has {
            assert!(begun.elapsed() < Duration::from_secs(5), "attached: {has}");
            shell.update(cx, |shell, cx| shell.revive_agent(cx));
            cx.run_until_parked();
            std::thread::yield_now();
        }
    };
    until(cx, true);
    shell.update_in(cx, |shell, window, cx| {
        let pane = shell
            .panes
            .terminals
            .focus_handle("agent-ws1", cx)
            .expect("live");
        window.focus(&pane, cx);
    });
    cx.run_until_parked();

    host.lock().expect("lock").running = false;
    until(cx, false);

    assert!(cx.debug_bounds("start-agent").is_some());
    let back = shell.update_in(cx, |shell, window, _| shell.window.focus.is_focused(window));
    assert!(back, "the gone pane gives the keys back");
    std::fs::remove_dir_all(&root).expect("removes");
}

#[gpui::test]
fn opening_the_review_workspace_from_its_panel_keeps_the_keys(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let reviews =
        include_str!("../../../proto/fixtures/gui/gui-prs.reviews.json").replace("review-7", "ws1");
    let (shell, cx) = bare_shell(cx);
    let root = PathBuf::from("/tmp").join(format!("obg-review-own-{}", std::process::id()));
    let _host = crate::test_ptyd::fake_host(&root, [crate::test_ptyd::Attach::Hold]);
    shell.update(cx, |shell, cx| {
        shell.panes.terminals = Terminals::new(root.clone(), Theme::darcula());
        shell
            .controller
            .apply_sidebar(&listed(&[("ws1", "idle")]))
            .expect("reads");
        shell
            .tabs
            .apply(&ViewKey::Prs(PrKind::Reviews), Ok(reviews.clone()));
        shell.layers.overlay = Overlay::Tab(Tab::Prs);
        cx.notify();
    });
    let begun = Instant::now();
    while !shell.read_with(cx, |shell, _| shell.panes.terminals.has("agent-ws1")) {
        assert!(begun.elapsed() < Duration::from_secs(5), "never attached");
        cx.run_until_parked();
        std::thread::yield_now();
    }
    shell.update_in(cx, |shell, window, cx| {
        let pane = shell
            .panes
            .terminals
            .focus_handle("agent-ws1", cx)
            .expect("live");
        window.focus(&pane, cx);
    });
    cx.run_until_parked();

    shell.update_in(cx, |shell, window, cx| shell.go_to("ws1", window, cx));
    cx.run_until_parked();

    let kept = shell.update_in(cx, |shell, window, cx| {
        shell
            .panes
            .terminals
            .focus_handle("agent-ws1", cx)
            .is_some_and(|pane| pane.is_focused(window))
    });
    assert!(kept);
    std::fs::remove_dir_all(&root).expect("removes");
}

#[gpui::test]
fn the_review_panel_retries_no_failed_attach_on_a_server_event(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let reviews =
        include_str!("../../../proto/fixtures/gui/gui-prs.reviews.json").replace("review-7", "ws1");
    let (shell, cx) = bare_shell(cx);
    let root = PathBuf::from("/tmp").join(format!("obg-review-refused-{}", std::process::id()));
    let _host = crate::test_ptyd::fake_host(&root, [crate::test_ptyd::Attach::Refuse]);
    shell.update(cx, |shell, cx| {
        shell.panes.terminals = Terminals::new(root.clone(), Theme::darcula());
        shell
            .tabs
            .apply(&ViewKey::Prs(PrKind::Reviews), Ok(reviews.clone()));
        shell.layers.overlay = Overlay::Tab(Tab::Prs);
        cx.notify();
    });
    let settle = |cx: &mut VisualTestContext| {
        let begun = Instant::now();
        while !shell.read_with(cx, |shell, _| shell.reviews.agent.answered()) {
            assert!(begun.elapsed() < Duration::from_secs(5), "no check");
            cx.run_until_parked();
            std::thread::yield_now();
        }
        cx.run_until_parked();
    };
    settle(cx);

    shell.update(cx, |shell, cx| shell.revive_agent(cx));
    settle(cx);

    // a retry would have attached: the host holds every attach after the refused one
    assert!(shell.update(cx, |shell, cx| {
        shell.panes.terminals.has("agent-ws1")
            && shell
                .panes
                .terminals
                .focus_handle("agent-ws1", cx)
                .is_none()
    }));
    assert!(cx.debug_bounds("start-agent").is_none());
    std::fs::remove_dir_all(&root).expect("removes");
}

#[gpui::test]
fn a_hover_popover_waits_then_closes_on_leave_escape_and_a_screen_change(cx: &mut TestAppContext) {
    const TASKS: Hung = Hung::Indicator(indicators::Kind::Tasks);
    let (shell, cx) = work_shell(cx, None);
    let feed = |cx: &mut VisualTestContext, input: Input| {
        shell.update(cx, |shell, cx| popover_glue::feed(shell, input, cx));
        cx.run_until_parked();
    };
    let wait = |cx: &mut VisualTestContext, millis| {
        cx.executor().advance_clock(Duration::from_millis(millis));
        cx.run_until_parked();
    };
    let open = |cx: &mut VisualTestContext| {
        shell.read_with(cx, |shell, _| shell.menus.popover.open().is_some())
    };
    let rest = |cx: &mut VisualTestContext| {
        feed(cx, Input::Over(TASKS, false));
        feed(cx, Input::Over(TASKS, true));
        wait(cx, 500);
    };

    feed(cx, Input::Over(TASKS, true));
    wait(cx, 499);
    let early = open(cx);
    wait(cx, 1);
    let rested = open(cx);
    feed(cx, Input::Over(TASKS, false));
    wait(cx, 150);
    let left = open(cx);
    assert_eq!((early, rested, left), (false, true, false));

    rest(cx);
    cx.simulate_keystrokes("escape");
    assert!(!open(cx), "escape");

    rest(cx);
    cx.simulate_keystrokes("f1");
    assert!(!open(cx), "screen change");
}

#[gpui::test]
fn pinning_the_ci_graph_closes_the_header_details(cx: &mut TestAppContext) {
    let (shell, cx) = work_shell(cx, None);

    let open = cx.update(|_, cx| {
        shell.update(cx, |shell, cx| {
            shell.tops.shown.as_mut().expect("a header").details_open = true;
            header_host::header_press(shell, Press::PinChecks, cx);
            shell.tops.shown.as_ref().expect("a header").details_open
        })
    });

    assert!(!open);
}

#[gpui::test]
fn an_arrival_flashes_the_bell_until_its_timer_runs_out(cx: &mut TestAppContext) {
    use crate::controls::button::Bell::{Flash, Lit, Quiet};
    let (shell, cx) = bare_shell(cx);
    let look = |cx: &mut VisualTestContext| {
        cx.run_until_parked();
        shell.read_with(cx, |shell, _| shell.menus.needed.bell.look())
    };
    let before = look(cx);

    shell.update(cx, |shell, cx| {
        let waiting = listed(&[("asks", "waiting-for-input")]);
        shell.take_sidebar(&waiting, cx).expect("reads");
    });
    let arrived = look(cx);
    let ticks = [(); 4].map(|()| {
        cx.executor().advance_clock(Duration::from_millis(200));
        look(cx)
    });

    assert_eq!((before, arrived), (Quiet, Flash));
    assert_eq!(ticks, [Lit, Flash, Lit, Lit]);
}

#[gpui::test]
fn the_startup_bindings_read_arms_the_configs_chords(cx: &mut TestAppContext) {
    let (shell, cx) = bare_shell(cx);
    let body = include_str!("../../../proto/fixtures/gui/gui-bindings.full.json");

    let chords = shell.update(cx, |shell, cx| {
        shell.on_event(Event::Read(ViewKey::Bindings, Ok(body.to_owned())), cx);
        shell.tabs.window_keys()
    });

    assert_eq!(
        chords,
        [
            ("alt-g".to_owned(), "lazy note".to_owned()),
            ("alt-j".to_owned(), "proposals".to_owned()),
        ]
    );
}

#[gpui::test]
fn alt_space_opens_what_needs_you_first_and_again_the_next(cx: &mut TestAppContext) {
    let (shell, cx) = bare_shell(cx);
    let fixture = include_str!("../../../proto/fixtures/gui/gui-sidebar.full.json");
    let mut sidebar: serde_json::Value = serde_json::from_str(fixture).expect("the fixture");
    let first = sidebar["workspaces"][0].clone();
    let row = |ws: &str, since: u64| {
        let mut row = first.clone();
        row["ws"] = ws.into();
        row["group"] = "waiting-for-input".into();
        row["waitingSince"] = since.into();
        row
    };
    sidebar["workspaces"] = vec![row("late", 9), row("early", 2)].into();
    shell.update(cx, |shell, _| {
        shell
            .controller
            .apply_sidebar(&sidebar.to_string())
            .expect("a sidebar");
    });
    let focused = |cx: &mut VisualTestContext, chord: &str| {
        cx.simulate_keystrokes(chord);
        shell.read_with(cx, |shell, _| {
            shell.controller.workspaces().focused().map(str::to_owned)
        })
    };
    let before = focused(cx, "alt-g");

    let got = [focused(cx, "alt-space"), focused(cx, "alt-space")];

    assert_ne!(before, Some("early".to_owned()));
    assert_eq!(got, [Some("early".to_owned()), Some("late".to_owned())]);
}

#[gpui::test]
fn a_workspace_that_leaves_the_list_takes_its_held_state(cx: &mut TestAppContext) {
    const SIDEBAR: &str = include_str!("../../../proto/fixtures/gui/gui-sidebar.full.json");
    let (shell, cx) = bare_shell(cx);

    let held = shell.update(cx, |shell, cx| {
        shell.take_sidebar(SIDEBAR, cx).expect("reads");
        let listed = shell.controller.workspaces().cards()[0].ws.clone();
        shell.diff.diffs.set_cap(2);
        for ws in [listed.as_str(), "gone"] {
            shell.panes.show_shell(ws.to_owned());
            shell.diff.diffs.ensure(ws);
        }
        shell.root_composer();
        shell.forget_unlisted();

        (
            [listed.as_str(), "gone"]
                .map(|ws| (shell.panes.shows_shell(ws), shell.diff.diffs.has(ws))),
            shell.composers.has(ORCHESTRATOR),
        )
    });

    assert_eq!(held, ([(true, true), (false, false)], true));
}

#[gpui::test]
fn the_filter_key_searches_settings_and_escape_ends_the_search(cx: &mut TestAppContext) {
    let (shell, cx) = bare_shell(cx);
    cx.run_until_parked();
    cx.simulate_keystrokes("ctrl-,");
    cx.run_until_parked();

    cx.simulate_keystrokes("/");
    cx.run_until_parked();
    cx.simulate_input("stall");
    cx.run_until_parked();
    let typed = shell.update(cx, |shell, _| {
        shell.tabs.settings_shown().typed().to_owned()
    });
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    let left = shell.update(cx, |shell, _| {
        shell.tabs.settings_shown().typed().to_owned()
    });
    cx.simulate_keystrokes("/");
    cx.run_until_parked();
    cx.simulate_input("load");
    cx.simulate_keystrokes("enter escape");
    cx.run_until_parked();
    let after_enter = shell.update(cx, |shell, _| {
        shell.tabs.settings_shown().typed().to_owned()
    });

    assert_eq!(
        (typed.as_str(), left.as_str(), after_enter.as_str()),
        ("stall", "", "")
    );
}

#[gpui::test]
fn the_filter_key_searches_the_list_arrows_move_in_it_and_escape_clears(cx: &mut TestAppContext) {
    let (shell, cx) = bare_shell(cx);
    let rows = listed(&[
        ("alpha", "idle"),
        ("bravo-one", "idle"),
        ("bravo-two", "idle"),
    ]);
    shell.update(cx, |shell, cx| {
        shell.take_sidebar(&rows, cx).expect("reads");
    });
    cx.run_until_parked();
    let found = |shell: &Shell| {
        let list = shell.controller.workspaces();
        let shown: Vec<String> = list.shown().map(|card| card.ws.clone()).collect();

        (shown, list.selected().map(|card| card.ws.clone()))
    };

    cx.simulate_keystrokes("/");
    cx.run_until_parked();
    cx.simulate_input("brv");
    cx.run_until_parked();
    let typed = shell.update(cx, |shell, _| found(shell));
    cx.simulate_keystrokes("down");
    cx.run_until_parked();
    let (moved, peeked) = shell.update(cx, |shell, _| {
        let peeked = shell.controller.peek(true).map(str::to_owned);

        (found(shell).1, peeked)
    });
    assert_eq!(peeked.as_deref(), Some("bravo-two"));
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    let (cleared, value) = shell.update(cx, |shell, cx| {
        (
            found(shell).0.len(),
            shell.search.field.read(cx).value().to_string(),
        )
    });

    cx.simulate_keystrokes("/");
    cx.run_until_parked();
    cx.simulate_input("two");
    cx.run_until_parked();
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    let opened = shell.update(cx, |shell, _| shown_ws(shell));

    assert_eq!(
        typed,
        (
            vec!["bravo-one".to_owned(), "bravo-two".to_owned()],
            Some("bravo-one".to_owned())
        )
    );
    assert_eq!(
        (moved.as_deref(), cleared, value.as_str(), opened.as_deref()),
        (Some("bravo-two"), 3, "", Some("bravo-two"))
    );

    let kept = cx.update(|window, cx| {
        shell.update(cx, |shell, cx| {
            window.blur(cx);
            shell.press_in_list("/", window, cx);

            shell.search.typing(window, cx)
        })
    });
    assert!(kept);
}

#[gpui::test]
fn the_search_key_on_finished_finds_in_its_list(cx: &mut TestAppContext) {
    let (shell, cx) = bare_shell(cx);

    cx.update(|window, cx| {
        shell.update(cx, |shell, cx| shell.show(Screen::Finished, window, cx));
    });
    cx.run_until_parked();
    cx.simulate_keystrokes("/");
    cx.run_until_parked();
    let typing =
        cx.update(|window, cx| shell.update(cx, |shell, cx| shell.finished.typing(window, cx)));

    assert!(typing);
}

/// Own workspaces in this order, each with its attention group.
fn listed(rows: &[(&str, &str)]) -> String {
    let rows: Vec<_> = rows
        .iter()
        .map(|(ws, group)| {
            serde_json::json!({"ws": ws, "agent": {"state": "idle"}, "repos": [], "iceboxed": false,
                "blocked": false, "group": group})
        })
        .collect();

    serde_json::json!({ "workspaces": rows }).to_string()
}

fn shown_ws(shell: &Shell) -> Option<String> {
    shell
        .controller
        .workspaces()
        .focused_listed()
        .map(str::to_owned)
}

#[gpui::test]
fn the_first_list_shows_the_waiting_workspace_and_a_later_one_keeps_it(cx: &mut TestAppContext) {
    let (shell, cx) = bare_shell(cx);

    let (first, later, expanded) = shell.update(cx, |shell, cx| {
        let one = listed(&[("idle", "idle"), ("asks", "waiting-for-input")]);
        shell.take_sidebar(&one, cx).expect("reads");
        let first = shown_ws(shell);
        let two = listed(&[("idle", "waiting-for-input"), ("asks", "idle")]);
        shell.take_sidebar(&two, cx).expect("reads");

        (first, shown_ws(shell), !shell.controller.collapsed())
    });

    assert_eq!(first.as_deref(), Some("asks"));
    assert_eq!(later.as_deref(), Some("asks"));
    assert!(expanded);
}

#[gpui::test]
fn losing_the_only_shown_workspace_shows_another(cx: &mut TestAppContext) {
    let (shell, cx) = bare_shell(cx);

    let shown = shell.update(cx, |shell, cx| {
        let one = listed(&[("a", "idle"), ("b", "idle")]);
        shell.take_sidebar(&one, cx).expect("reads");
        let two = listed(&[("b", "idle")]);
        shell.take_sidebar(&two, cx).expect("reads");

        shown_ws(shell)
    });

    assert_eq!(shown.as_deref(), Some("b"));
}

#[gpui::test]
fn the_fleet_tab_moves_to_what_needs_you_and_a_picked_workspace_stays(cx: &mut TestAppContext) {
    let (shell, cx) = bare_shell(cx);
    let fleet = SCREENS
        .iter()
        .find(|row| row.screen == Screen::Fleet)
        .expect("a row");

    shell.update(cx, |shell, cx| {
        let one = listed(&[("idle", "idle"), ("asks", "waiting-for-input")]);
        shell.take_sidebar(&one, cx).expect("reads");
    });
    let picked = cx.update(|window, cx| {
        shell.update(cx, |shell, cx| {
            shell.follow(Goto::Workspace("idle".to_owned()), window, cx);

            shown_ws(shell)
        })
    });
    let clicked = cx.update(|window, cx| {
        shell.update(cx, |shell, cx| {
            shell.show_screen(fleet, window, cx);

            shown_ws(shell)
        })
    });

    assert_eq!(picked.as_deref(), Some("idle"));
    assert_eq!(clicked.as_deref(), Some("asks"));
}

#[gpui::test]
fn the_tab_that_takes_over_from_a_removed_workspace_has_a_terminal(cx: &mut TestAppContext) {
    const SIDEBAR: &str = include_str!("../../../proto/fixtures/gui/gui-sidebar.full.json");
    let mut without: serde_json::Value = serde_json::from_str(SIDEBAR).expect("json");
    without["workspaces"]
        .as_array_mut()
        .expect("rows")
        .retain(|row| row["ws"] != "ws2");
    let (shell, cx) = bare_shell(cx);

    shell.update(cx, |shell, cx| {
        shell.take_sidebar(SIDEBAR, cx).expect("reads");
        shell.controller.open_workspace("ws1");
        shell.controller.open_workspace("ws2");
        shell.take_sidebar(&without.to_string(), cx).expect("reads");
    });
    cx.run_until_parked();
    let started = shell.update(cx, |shell, _| {
        let id = session_id("ws1", shell.kind_of("ws1"));

        !matches!(shell.panes.terminals.view(&id), Err(message) if message == "Not started")
    });

    assert!(started);
}

#[gpui::test]
fn an_agent_read_swaps_the_exited_pane_for_its_replacement(cx: &mut TestAppContext) {
    const SIDEBAR: &str = include_str!("../../../proto/fixtures/gui/gui-sidebar.full.json");
    cx.executor().allow_parking();
    let root = PathBuf::from("/tmp").join(format!("obg-swap-{}", std::process::id()));
    std::fs::remove_dir_all(&root).unwrap_or_default();
    let _host = crate::test_ptyd::fake_host(&root, [crate::test_ptyd::Attach::Exit]);
    let (shell, cx) = bare_shell(cx);
    shell.update(cx, |shell, cx| {
        shell.take_sidebar(SIDEBAR, cx).expect("reads");
        shell.controller.open_workspace("ws1");
        shell.panes.terminals = Terminals::new(root.clone(), Theme::darcula());
        shell.panes.terminals.ensure("ws1", PaneKind::Claude, cx);
    });
    let begun = Instant::now();
    while !shell.read_with(cx, |shell, _| shell.panes.terminals.is_over("agent-ws1")) {
        assert!(begun.elapsed() < Duration::from_secs(5), "no exit");
        cx.run_until_parked();
        std::thread::yield_now();
    }

    shell.update(cx, |shell, cx| {
        let changed = Event::Read(ViewKey::Agent("ws1".to_owned()), Ok("busy".to_owned()));
        shell.on_event(changed, cx);
    });
    cx.run_until_parked();

    assert!(shell.read_with(cx, |shell, _| {
        shell.panes.terminals.type_into("agent-ws1", "")
    }));
    std::fs::remove_dir_all(&root).expect("removes");
}

#[gpui::test]
fn a_focus_move_on_the_orchestrator_screen_attaches_no_workspace_terminal(cx: &mut TestAppContext) {
    const SIDEBAR: &str = include_str!("../../../proto/fixtures/gui/gui-sidebar.full.json");
    let mut without: serde_json::Value = serde_json::from_str(SIDEBAR).expect("json");
    without["workspaces"]
        .as_array_mut()
        .expect("rows")
        .retain(|row| row["ws"] != "ws2");
    let (shell, cx) = bare_shell(cx);

    shell.update(cx, |shell, cx| {
        shell.take_sidebar(SIDEBAR, cx).expect("reads");
        shell.controller.open_workspace("ws1");
        shell.controller.open_workspace("ws2");
        shell.layers.overlay = Overlay::Tab(Tab::Orchestrator);
        shell.take_sidebar(&without.to_string(), cx).expect("reads");
    });
    cx.run_until_parked();
    let attached = shell.update(cx, |shell, _| {
        let id = session_id("ws1", shell.kind_of("ws1"));
        shell.panes.terminals.has(&id)
    });

    assert!(!attached);
}

#[gpui::test]
fn the_orchestrators_model_is_sent_only_once_its_restart_is_confirmed(cx: &mut TestAppContext) {
    const AGENT: &str = include_str!("../../../proto/fixtures/gui/gui-agent.waiting.json");
    let mut view: serde_json::Value = serde_json::from_str(AGENT).expect("json");
    let setting = serde_json::json!({"value": "opus", "source": "role"});
    view["settings"] = serde_json::json!({"model": setting, "effort": setting});
    let (shell, cx) = bare_shell(cx);
    let sent = |cx: &mut VisualTestContext| shell.update(cx, |shell, _| shell.reach.actions.sent());
    let choose = |cx: &mut VisualTestContext| {
        shell.update_in(cx, |shell, window, cx| {
            shell.layers.overlay = Overlay::Tab(Tab::Orchestrator);
            shell.apply_orchestrator(&view.to_string(), cx);
            more_host::click_picker(shell, ORCHESTRATOR, window, cx);
            more_host::picker_press(
                shell,
                PickerPress::Choose(agent_picker::Field::Model, "haiku"),
                window,
                cx,
            );
        });
        cx.run_until_parked();
    };

    choose(cx);
    let asked = sent(cx);
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    let cancelled = sent(cx);
    choose(cx);
    cx.simulate_keystrokes("enter");
    // a focused button is pressed when the key comes up
    cx.simulate_event(gpui::KeyUpEvent {
        keystroke: gpui::Keystroke::parse("enter").expect("a key"),
    });
    cx.run_until_parked();
    let confirmed = sent(cx);

    assert_eq!((asked, cancelled, confirmed), (0, 0, 1));
}

#[gpui::test]
fn a_composer_with_nothing_to_draw_for_the_new_focus_attaches_its_terminal(
    cx: &mut TestAppContext,
) {
    const SIDEBAR: &str = include_str!("../../../proto/fixtures/gui/gui-sidebar.full.json");
    let mut without: serde_json::Value = serde_json::from_str(SIDEBAR).expect("json");
    without["workspaces"]
        .as_array_mut()
        .expect("rows")
        .retain(|row| row["ws"] != "ws2");
    let (shell, cx) = bare_shell(cx);

    shell.update(cx, |shell, cx| {
        shell.take_sidebar(SIDEBAR, cx).expect("reads");
        shell.controller.open_workspace("ws1");
        shell.controller.open_workspace("ws2");
        shell.layers.overlay = Overlay::Composer;
        shell.take_sidebar(&without.to_string(), cx).expect("reads");
    });
    cx.run_until_parked();
    let attached = shell.update(cx, |shell, _| {
        let id = session_id("ws1", shell.kind_of("ws1"));
        shell.panes.terminals.has(&id)
    });

    assert!(attached);
}

#[gpui::test]
fn each_side_hides_maximizes_and_comes_back_by_mouse_and_key(cx: &mut TestAppContext) {
    use Shows::{Both, Left, Right};
    const SIDEBAR: &str = include_str!("../../../proto/fixtures/gui/gui-sidebar.full.json");
    let root = tempfile::tempdir().expect("a root");
    std::fs::create_dir_all(root.path().join(".overbridge")).expect("meta");
    let (shell, cx) = bare_shell(cx);
    cx.simulate_resize(gpui::size(px(1600.0), px(900.0)));
    shell.update(cx, |shell, cx| {
        shell.launched.root = root.path().to_path_buf();
        shell.take_sidebar(SIDEBAR, cx).expect("reads");
        shell.controller.open_workspace("ws1");
        cx.notify();
    });
    cx.run_until_parked();
    let saved = |cx: &mut VisualTestContext| {
        cx.run_until_parked();
        layout_file::load(root.path()).split.shows
    };
    let click = |cx: &mut VisualTestContext, button: &'static str| {
        let at = cx.debug_bounds(button).expect(button).center();
        cx.simulate_click(at, gpui::Modifiers::default());
        saved(cx)
    };
    let press = |cx: &mut VisualTestContext, key: &str| {
        cx.simulate_keystrokes(key);
        saved(cx)
    };

    let seen = [
        click(cx, "left-hide"),
        click(cx, "left-show"),
        click(cx, "right-hide"),
        click(cx, "right-show"),
        click(cx, "right-maximize"),
        click(cx, "split-restore"),
        click(cx, "left-maximize"),
        click(cx, "split-restore"),
        press(cx, "alt-a"),
        press(cx, "alt-a"),
        press(cx, "alt-d"),
        press(cx, "alt-d"),
        press(cx, "alt-z"),
        press(cx, "alt-z"),
        press(cx, "alt-z"),
        press(cx, "alt-d"),
        press(cx, "alt-z"),
    ];

    let kept = cx.update(|window, cx| {
        shell.update(cx, |shell, cx| {
            shell.go_to("ws1", window, cx);
            (shell.diff.column.split.shows, shell.diff_workspace())
        })
    });

    assert_eq!(kept, (Right, Some("ws1".to_owned())));
    assert_eq!(
        seen,
        [
            Right, Both, Left, Both, Right, Both, Left, Both, Right, Both, Both, Left, Both, Left,
            Both, Both, Right
        ]
    );
}

#[gpui::test]
fn a_diff_on_the_left_hides_and_comes_back_by_key(cx: &mut TestAppContext) {
    use Shows::{Both, Left, Right};
    const SIDEBAR: &str = include_str!("../../../proto/fixtures/gui/gui-sidebar.full.json");
    let root = tempfile::tempdir().expect("a root");
    std::fs::create_dir_all(root.path().join(".overbridge")).expect("meta");
    let (shell, cx) = bare_shell(cx);
    cx.simulate_resize(gpui::size(px(1600.0), px(900.0)));
    shell.update(cx, |shell, cx| {
        shell.launched.root = root.path().to_path_buf();
        shell.diff.column.sides = Sides::default().picked(Side::Left, Content::Diff);
        shell.take_sidebar(SIDEBAR, cx).expect("reads");
        shell.controller.open_workspace("ws1");
        cx.notify();
    });
    cx.run_until_parked();

    let seen = ["alt-d", "alt-d", "alt-d", "alt-a", "alt-d"].map(|key| {
        cx.simulate_keystrokes(key);
        cx.run_until_parked();
        shell.read_with(cx, |shell, _| {
            (
                shell.diff.column.split.shows,
                shell.diff_workspace().is_some(),
            )
        })
    });

    assert_eq!(
        seen,
        [
            (Both, true),
            (Right, false),
            (Both, true),
            (Left, true),
            (Right, false)
        ]
    );
}

#[gpui::test]
fn what_draws_on_the_agent_side_brings_it_back_and_a_covered_pane_keeps_it(
    cx: &mut TestAppContext,
) {
    use Shows::{Both, Right};
    const SIDEBAR: &str = include_str!("../../../proto/fixtures/gui/gui-sidebar.full.json");
    let root = tempfile::tempdir().expect("a root");
    std::fs::create_dir_all(root.path().join(".overbridge")).expect("meta");
    let (shell, cx) = bare_shell(cx);
    cx.simulate_resize(gpui::size(px(1600.0), px(900.0)));
    shell.update(cx, |shell, cx| {
        shell.launched.root = root.path().to_path_buf();
        shell.take_sidebar(SIDEBAR, cx).expect("reads");
        shell.controller.open_workspace("ws1");
        cx.notify();
    });
    cx.run_until_parked();
    let shows = |cx: &mut VisualTestContext| {
        cx.run_until_parked();
        shell.read_with(cx, |shell, _| shell.diff.column.split.shows)
    };

    cx.simulate_keystrokes("alt-a");
    let hidden = shows(cx);
    cx.simulate_keystrokes("ctrl-alt-c");
    let resumed = shows(cx);
    cx.simulate_keystrokes("alt-a");
    cx.update(|window, cx| shell.update(cx, |shell, cx| shell.leader_shell(window, cx)));
    let led = shows(cx);
    cx.simulate_keystrokes("alt-a");
    cx.update(|window, cx| {
        shell.update(cx, |shell, cx| more_host::open_more(shell, window, cx));
    });
    let menu = shows(cx);
    cx.update(|window, cx| {
        shell.update(cx, |shell, cx| {
            shell.more.menu.open = None;
            shell.toggle_agent(window, cx);
        });
    });
    cx.run_until_parked();
    let covered = cx.update(|window, cx| {
        shell.update(cx, |shell, cx| {
            shell.layers.overlay = Overlay::Tab(Tab::Orchestrator);
            shell.toggle_agent(window, cx);
            (shell.diff.column.split.shows, shell.layers.overlay.covers())
        })
    });

    assert_eq!(
        (hidden, resumed, led, menu, covered),
        (Right, Both, Both, Both, (Right, true))
    );
}

#[gpui::test]
fn a_turn_opens_the_full_diff_and_the_leader_keeps_a_side_shell(cx: &mut TestAppContext) {
    const SIDEBAR: &str = include_str!("../../../proto/fixtures/gui/gui-sidebar.full.json");
    let (shell, cx) = bare_shell(cx);
    cx.simulate_resize(gpui::size(px(1600.0), px(900.0)));
    shell.update(cx, |shell, cx| {
        shell.diff.column.sides = Sides::default().picked(Side::Right, Content::Shell);
        shell.take_sidebar(SIDEBAR, cx).expect("reads");
        shell.controller.open_workspace("ws1");
        cx.notify();
    });
    cx.run_until_parked();

    let seen = shell.update_in(cx, |shell, window, cx| {
        shell.leader_shell(window, cx);
        let flagged = shell.panes.shows_shell("ws1");
        shell.show_turn_diff("ws1", 1, None, cx);
        (flagged, shell.full_diff().map(str::to_owned))
    });

    assert_eq!(seen, (false, Some("ws1".to_owned())));
}

#[gpui::test]
fn picking_the_other_sides_content_swaps_them_and_saves_it(cx: &mut TestAppContext) {
    const SIDEBAR: &str = include_str!("../../../proto/fixtures/gui/gui-sidebar.full.json");
    let root = tempfile::tempdir().expect("a root");
    std::fs::create_dir_all(root.path().join(".overbridge")).expect("meta");
    let (shell, cx) = bare_shell(cx);
    cx.simulate_resize(gpui::size(px(1600.0), px(900.0)));
    shell.update(cx, |shell, cx| {
        shell.launched.root = root.path().to_path_buf();
        shell.diff.column.sides = Sides::default();
        shell.take_sidebar(SIDEBAR, cx).expect("reads");
        shell.controller.open_workspace("ws1");
        cx.notify();
    });
    cx.run_until_parked();

    let pick = cx.debug_bounds("side-left-picker").expect("a picker");
    cx.simulate_click(pick.center(), gpui::Modifiers::default());
    cx.run_until_parked();
    let open = shell.read_with(cx, |shell, _| shell.more.menu.sides.open.is_some());
    cx.simulate_keystrokes("down down enter");
    cx.run_until_parked();
    let shown = shell.read_with(cx, |shell, _| shell.diff.column.sides);

    assert_eq!(
        (open, shown, layout_file::load(root.path()).sides),
        (
            true,
            Sides::default().picked(Side::Left, Content::Diff),
            shown
        )
    );
}

#[gpui::test]
fn the_armada_screen_shows_the_panel_picked_by_toggle_or_key_and_keeps_it(cx: &mut TestAppContext) {
    use ob_gui_views::{ArmadaPanel, Fetch, FetchError};

    struct Running;

    impl Fetch for Running {
        fn get(&self, _path: &str) -> Result<String, FetchError> {
            Ok(include_str!("../../../proto/fixtures/gui/gui-armadas.full.json").to_owned())
        }
    }

    let root = tempfile::tempdir().expect("a root");
    std::fs::create_dir_all(root.path().join(".overbridge")).expect("meta");
    let (shell, cx) = bare_shell(cx);
    cx.simulate_resize(gpui::size(px(1600.0), px(900.0)));
    cx.update(|window, cx| {
        shell.update(cx, |shell, cx| {
            shell.launched.root = root.path().to_path_buf();
            shell.tabs.armada().refresh(&Running);
            shell.show(Screen::Armada, window, cx);
        });
    });
    let seen = |cx: &mut VisualTestContext| {
        cx.run_until_parked();
        (
            cx.debug_bounds("armada-diagram").is_some(),
            cx.debug_bounds("armada-work").is_some(),
            layout_file::load(root.path()).armada,
        )
    };

    let opened = seen(cx);
    let switch = cx.debug_bounds("armada-view").expect("a toggle");
    let second = gpui::point(
        px(f32::from(switch.size.width).mul_add(0.75, f32::from(switch.left()))),
        switch.center().y,
    );
    cx.simulate_click(second, gpui::Modifiers::default());
    let clicked = seen(cx);
    cx.simulate_keystrokes("v");
    let keyed = seen(cx);

    assert_eq!(
        (opened, clicked, keyed),
        (
            (true, false, ArmadaPanel::Diagram),
            (false, true, ArmadaPanel::List),
            (true, false, ArmadaPanel::Diagram),
        )
    );
}

#[gpui::test]
fn a_wide_window_draws_the_sdk_view_on_the_agent_side(cx: &mut TestAppContext) {
    const SIDEBAR: &str = include_str!("../../../proto/fixtures/gui/gui-sidebar.full.json");
    let (shell, cx) = bare_shell(cx);
    cx.simulate_resize(gpui::size(px(1600.0), px(900.0)));
    shell.update(cx, |shell, cx| {
        shell.take_sidebar(SIDEBAR, cx).expect("reads");
        shell.sdk = sdk_view::SdkViews::new(true, ["ws1".to_owned()].into());
        shell.controller.open_workspace("ws1");
        cx.notify();
    });
    cx.run_until_parked();

    assert!(
        cx.debug_bounds("split-handle").is_some(),
        "the split layout"
    );
    assert!(cx.debug_bounds("sdk-view-pane").is_some());
}

#[gpui::test]
fn ctrl_o_draws_a_commands_output_in_the_diffs_place_and_closing_gives_the_diff_back(
    cx: &mut TestAppContext,
) {
    const SIDEBAR: &str = include_str!("../../../proto/fixtures/gui/gui-sidebar.full.json");
    let ran = serde_json::json!({ "state": "running", "next": 2, "events": [
        { "type": "tool-start", "id": "t1", "name": "Bash", "input": "make test", "reason": "Test" },
        { "type": "tool-end", "id": "t1", "output": "running\nerror: no", "failed": true },
    ] });
    let (shell, cx) = bare_shell(cx);
    cx.simulate_resize(gpui::size(px(1600.0), px(900.0)));
    shell.update(cx, |shell, cx| {
        shell.take_sidebar(SIDEBAR, cx).expect("reads");
        shell.sdk = sdk_view::SdkViews::new(true, ["ws1".to_owned()].into());
        shell.controller.open_workspace("ws1");
        cx.notify();
    });
    cx.run_until_parked();
    shell.update(cx, |shell, cx| {
        let key = ViewKey::Chat("ws1".to_owned());
        sdk_view::read(shell, &key, Ok(&ran.to_string()), cx);
    });
    cx.run_until_parked();

    cx.simulate_keystrokes("ctrl-o");
    cx.run_until_parked();
    let opened = cx.debug_bounds("output-pane").is_some();
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    let closed = cx.debug_bounds("output-pane").is_none();
    cx.simulate_keystrokes("alt-shift-d ctrl-o");
    cx.run_until_parked();
    let over_full_diff = cx.debug_bounds("output-pane").is_some();
    let text = shell.read_with(cx, |shell, _| {
        let thread = shell.sdk.thread("ws1").expect("read");
        thread.output("t1").map(|output| output.text)
    });

    assert_eq!((opened, closed, over_full_diff), (true, true, true));
    assert_eq!(text.as_deref(), Some("running\nerror: no"));
}

#[gpui::test]
fn three_questions_are_drawn_with_previews_and_answered_together(cx: &mut TestAppContext) {
    const SIDEBAR: &str = include_str!("../../../proto/fixtures/gui/gui-sidebar.full.json");
    let ask = serde_json::json!({ "state": "running", "next": 1, "events": [{
        "type": "question",
        "request": "r1",
        "questions": [
            { "question": "One?", "options": [
                { "label": "a", "preview": "<div><h1>A</h1></div>" },
                { "label": "b", "preview": "<img src=x>" },
            ] },
            { "question": "Two?", "options": [{ "label": "c" }] },
            { "question": "Three?", "options": [{ "label": "d" }] },
        ],
    }] });
    let (shell, cx) = bare_shell(cx);
    cx.simulate_resize(gpui::size(px(1600.0), px(900.0)));
    shell.update(cx, |shell, cx| {
        shell.take_sidebar(SIDEBAR, cx).expect("reads");
        shell.sdk = sdk_view::SdkViews::new(true, ["ws1".to_owned()].into());
        shell.controller.open_workspace("ws1");
        cx.notify();
    });
    cx.run_until_parked();
    shell.update(cx, |shell, cx| {
        sdk_view::read(
            shell,
            &ViewKey::Chat("ws1".to_owned()),
            Ok(&ask.to_string()),
            cx,
        );
    });
    cx.run_until_parked();
    let previewed = cx.debug_bounds("sdk-ask-preview-0-0").is_some();
    let picture_only = cx.debug_bounds("sdk-ask-preview-0-1").is_some();
    shell.update(cx, |shell, _| shell.layers.overlay = Overlay::Composer);
    cx.simulate_keystrokes("1");
    let covered = shell.read_with(cx, |shell, _| shell.sdk.picked("ws1", 0, 0));
    shell.update(cx, |shell, _| shell.layers.overlay = Overlay::None);
    cx.simulate_keystrokes("2");
    shell.update(cx, |shell, cx| {
        shell.sdk.write("ws1", 1, "mine");
        cx.notify();
    });
    cx.run_until_parked();
    let field = |shell: &Shell, cx: &App| shell.sdk.own_field("ws1", 1, cx);
    let typed = shell.read_with(cx, field);
    for option in ["sdk-ask-option-1-0", "sdk-ask-option-2-0"] {
        let at = cx.debug_bounds(option).expect("drawn").center();
        cx.simulate_click(at, gpui::Modifiers::default());
        cx.run_until_parked();
    }
    let replaced = shell.read_with(cx, field);
    let answers = shell.read_with(cx, |shell, _| shell.sdk.answers("ws1"));
    let picked = [("One?", "b"), ("Two?", "c"), ("Three?", "d")];

    assert_eq!((previewed, picture_only), (true, false));
    assert!(!covered, "a digit reached the question behind the composer");
    assert_eq!(typed.as_deref(), Some("mine"));
    assert_eq!(replaced.as_deref(), Some(""));
    assert_eq!(
        answers,
        Some(
            picked
                .map(|(asked, label)| (asked.to_owned(), label.to_owned()))
                .into()
        )
    );
}

#[gpui::test]
fn dragging_the_divider_resizes_the_split_and_a_double_click_resets_it(cx: &mut TestAppContext) {
    const SIDEBAR: &str = include_str!("../../../proto/fixtures/gui/gui-sidebar.full.json");
    let root = tempfile::tempdir().expect("a root");
    std::fs::create_dir_all(root.path().join(".overbridge")).expect("meta");
    let (shell, cx) = bare_shell(cx);
    cx.simulate_resize(gpui::size(px(1600.0), px(900.0)));
    shell.update(cx, |shell, cx| {
        shell.launched.root = root.path().to_path_buf();
        shell.diff.column.split = Split::default();
        shell.take_sidebar(SIDEBAR, cx).expect("reads");
        shell.controller.open_workspace("ws1");
        cx.notify();
    });
    cx.run_until_parked();
    let width = |cx: &mut VisualTestContext| {
        cx.run_until_parked();
        shell.read_with(cx, |shell, _| shell.diff.column.px)
    };
    let drag_to = |cx: &mut VisualTestContext, left: f32| {
        let from = cx.debug_bounds("split-handle").expect("a handle").center();
        let to = gpui::point(px(left), from.y);
        let held = Some(MouseButton::Left);
        cx.simulate_mouse_down(from, MouseButton::Left, gpui::Modifiers::default());
        cx.simulate_mouse_move(to, held, gpui::Modifiers::default());
        cx.simulate_mouse_move(to, held, gpui::Modifiers::default());
        cx.simulate_mouse_up(to, MouseButton::Left, gpui::Modifiers::default());
    };

    let before = width(cx);
    drag_to(cx, 1000.0);
    let dragged = width(cx);
    let saved = layout_file::load(root.path()).split != Split::default();
    drag_to(cx, 1599.0);
    let narrowest = width(cx);
    let handle = cx.debug_bounds("split-handle").expect("a handle").center();
    cx.simulate_event(gpui::MouseDownEvent {
        position: handle,
        button: MouseButton::Left,
        click_count: 2,
        ..Default::default()
    });
    cx.simulate_event(MouseUpEvent {
        position: handle,
        button: MouseButton::Left,
        click_count: 2,
        ..Default::default()
    });
    let reset = width(cx);
    let from = cx.debug_bounds("split-handle").expect("a handle").center();
    let to = gpui::point(px(1000.0), from.y);
    cx.simulate_mouse_down(from, MouseButton::Left, gpui::Modifiers::default());
    cx.simulate_mouse_move(to, Some(MouseButton::Left), gpui::Modifiers::default());
    cx.simulate_mouse_move(to, Some(MouseButton::Left), gpui::Modifiers::default());
    cx.simulate_resize(gpui::size(px(900.0), px(900.0)));
    cx.run_until_parked();
    cx.simulate_mouse_up(to, MouseButton::Left, gpui::Modifiers::default());
    cx.run_until_parked();
    let saved_without_split = layout_file::load(root.path()).split != Split::default();

    assert_eq!(
        (
            before,
            dragged,
            saved,
            narrowest,
            reset,
            saved_without_split
        ),
        (432.0, 600.0, true, 320.0, 432.0, true)
    );
}

#[gpui::test]
fn typing_under_the_thread_sends_the_message_to_the_orchestrator(cx: &mut TestAppContext) {
    let dir = PathBuf::from("/tmp").join(format!("obg-root-say-{}", std::process::id()));
    let (daemon, posted) = crate::test_obd::fake_obd(&dir, r#"{"id":"act-1","status":"ok"}"#, "{}");
    let (shell, cx) = bare_shell(cx);
    shell.update(cx, |shell, cx| {
        shell.chat.enabled = true;
        shell.launched.root.clone_from(&dir);
        shell.reach.daemon = Some(daemon);
        shell.thread_read(Ok(r#"{"events":[{"type":"user","text":"hi"}]}"#.to_owned()));
        cx.notify();
    });

    cx.simulate_keystrokes("f1");
    shell.update(cx, |shell, _| shell.layers.cover = Cover::Gallery);
    cx.simulate_keystrokes("n o enter escape");
    cx.simulate_keystrokes("g o ? enter");
    cx.run_until_parked();

    let stayed = cx.debug_bounds("orchestrator-thread").is_some()
        && cx.debug_bounds("orchestrator-prompt").is_some();
    let sent: Vec<_> = posted
        .lock()
        .expect("lock")
        .iter()
        .filter(|body| body["action"] == "send")
        .map(|body| body["args"].clone())
        .collect();
    std::fs::remove_dir_all(&dir).unwrap_or_default();
    assert_eq!(
        (stayed, sent),
        (
            true,
            vec![serde_json::json!({ "workspace": "@root", "text": "go?" })]
        )
    );
}

#[gpui::test]
fn the_orchestrator_screen_draws_the_thread_and_enter_returns_to_the_terminal(
    cx: &mut TestAppContext,
) {
    let (shell, cx) = bare_shell(cx);
    shell.update(cx, |shell, cx| {
        shell.chat.enabled = true;
        let said = r#"{"events":[{"type":"user","text":"hi"}]}"#;
        shell.thread_read(Ok(said.to_owned()));
        cx.notify();
    });
    let mut after = |keys: &str| {
        cx.simulate_keystrokes(keys);
        cx.run_until_parked();
        cx.debug_bounds("orchestrator-thread").is_some()
    };
    let opened = [after("f1"), after("enter")];
    shell.update(cx, |shell, cx| {
        shell.thread = OrchestratorThread::default();
        let grown = r#"{"events":[{"type":"tool-start","id":"t1","name":"Bash"}]}"#;
        shell.thread_read(Ok(grown.to_owned()));
        cx.notify();
    });
    cx.run_until_parked();
    let arrived = cx.debug_bounds("orchestrator-thread").is_some();

    assert_eq!((opened, arrived), ([true, false], false));
}

#[gpui::test]
fn two_edits_in_a_row_draw_as_one_shared_row(cx: &mut TestAppContext) {
    let (shell, cx) = bare_shell(cx);
    shell.update(cx, |shell, cx| {
        shell.chat.enabled = true;
        let edits = r#"{"events":[
            {"type":"tool-start","id":"1","name":"Edit","input":"/w/a.rs"},
            {"type":"tool-start","id":"2","name":"Edit","input":"/w/b.rs"}
        ]}"#;
        shell.thread_read(Ok(edits.to_owned()));
        cx.notify();
    });
    cx.simulate_keystrokes("f1");
    cx.run_until_parked();

    assert!(cx.debug_bounds("orchestrator-thread").is_some());
}

#[gpui::test]
fn a_digit_on_the_thread_answers_the_pending_question(cx: &mut TestAppContext) {
    let theme = Theme::darcula();
    cx.update(|cx| kit::init(&theme, cx));
    let mut made = None;
    let (_, cx) = cx.add_window_view(|window, cx| {
        let launch = Launch {
            started: Instant::now(),
            options: Options {
                exit_after_first_frame: false,
                report_first_frame: false,
                idle_seconds: None,
                visit_rounds: 0,
                watch_theme: false,
                report_frames: false,
            },
            theme,
            settings: Settings { sock: None },
            stub: None,
            theme_changes: None,
        };
        let controller = Controller::new(Workspaces::new(Vec::new()), Vec::new());
        let shell = cx.new(|cx| Shell::new(launch, controller, cx.focus_handle(), window, cx));
        made = Some(shell.clone());
        gpui_component::Root::new(shell, window, cx)
    });
    let shell = made.expect("a shell");
    cx.simulate_keystrokes("f1");
    shell.update(cx, |shell, cx| {
        shell.chat.enabled = true;
        let asked = r#"{"events":[{"type":"tool-start","id":"q1","name":"AskUserQuestion","input":"{\"questions\":[{\"question\":\"Go?\",\"options\":[{\"label\":\"Yes\"}]}]}"}]}"#;
        shell.thread = OrchestratorThread::default();
        shell.thread_read(Ok(asked.to_owned()));
        shell.thread.show_terminal(false);
        cx.notify();
    });
    cx.run_until_parked();
    let listed = cx.debug_bounds("orchestrator-choice-2").is_some();
    shell.update(cx, |shell, _| shell.layers.cover = Cover::Gallery);
    cx.simulate_keystrokes("1");
    cx.run_until_parked();
    let covered = shell.update(cx, |shell, _| {
        shell.layers.cover = Cover::None;
        shell.reports.notice.clone()
    });
    cx.simulate_keystrokes("1");
    cx.run_until_parked();
    let told = shell.update(cx, |shell, _| newest_error(shell));
    cx.simulate_keystrokes("a 1");
    cx.run_until_parked();
    let drafting = shell.read_with(cx, |shell, _| shell.reports.notice.clone());

    assert_eq!(
        (listed, covered, told.as_deref(), drafting),
        (true, None, Some(NO_ORCHESTRATOR), None)
    );
}

#[gpui::test]
fn the_running_count_in_the_status_bar_opens_the_running_screen(cx: &mut TestAppContext) {
    let theme = Theme::darcula();
    cx.update(|cx| kit::init(&theme, cx));
    let mut made = None;
    let (_, cx) = cx.add_window_view(|window, cx| {
        let launch = Launch {
            started: Instant::now(),
            options: Options {
                exit_after_first_frame: false,
                report_first_frame: false,
                idle_seconds: None,
                visit_rounds: 0,
                watch_theme: false,
                report_frames: false,
            },
            theme,
            settings: Settings { sock: None },
            stub: None,
            theme_changes: None,
        };
        let controller = Controller::new(Workspaces::new(Vec::new()), Vec::new());
        let shell = cx.new(|cx| Shell::new(launch, controller, cx.focus_handle(), window, cx));
        made = Some(shell.clone());
        gpui_component::Root::new(shell, window, cx)
    });
    let shell = made.expect("a shell");
    shell.update(cx, |shell, cx| {
        shell.link.apps = Some(2);
        cx.notify();
    });
    cx.run_until_parked();
    let count = cx.debug_bounds("status-apps").expect("a count");

    cx.simulate_click(count.center(), gpui::Modifiers::default());
    cx.run_until_parked();

    let open = shell.update(cx, |shell, _| shell.open_tab());
    assert_eq!(open, Some(Tab::Running));
}

#[gpui::test]
fn go_to_on_a_main_row_opens_its_repo_on_the_repos_screen(cx: &mut TestAppContext) {
    let (shell, cx) = bare_shell(cx);
    let apps = include_str!("../../../proto/fixtures/gui/gui-apps.full.json");
    let repos = include_str!("../../../proto/fixtures/gui/gui-repos.full.json");
    shell.update_in(cx, |shell, window, cx| {
        assert_eq!(shell.repos.apply(&Ok(repos.to_owned())), Ok(true));
        shell.toggle_tab(Tab::Running, window, cx);
        assert!(shell.running.model.apply(&Ok(apps.to_owned())));
    });
    cx.run_until_parked();

    cx.simulate_keystrokes("6 j g");
    cx.run_until_parked();

    let (open, marked) = shell.update(cx, |shell, _| {
        (shell.open_tab(), shell.repos.picked.clone())
    });
    let listed = cx.debug_bounds("repos-page-web").is_some();
    assert_eq!(
        (open, marked.as_deref(), listed),
        (Some(Tab::Repos), Some("web"), true)
    );
}

#[gpui::test]
fn main_ci_in_the_status_bar_opens_its_repos_page(cx: &mut TestAppContext) {
    let (shell, cx) = bare_shell(cx);
    shell.update(cx, |shell, cx| {
        let one = r#"{"workspaces":[],"mains":[{"repo":"api","state":"failing"}]}"#;
        shell.controller.apply_sidebar(one).expect("reads");
        let repos = include_str!("../../../proto/fixtures/gui/gui-repos.full.json");
        assert_eq!(shell.repos.apply(&Ok(repos.to_owned())), Ok(true));
        cx.notify();
    });
    cx.run_until_parked();
    let main = cx.debug_bounds("status-main-api").expect("main CI");

    cx.simulate_click(main.center(), gpui::Modifiers::default());
    cx.run_until_parked();

    let open = shell.update(cx, |shell, _| shell.open_tab());
    let listed = cx.debug_bounds("repos-page-api").is_some();
    assert_eq!((open, listed), (Some(Tab::Repos), true));
}

#[gpui::test]
fn only_fleet_draws_a_rail_and_its_count_opens_the_first_workspace(cx: &mut TestAppContext) {
    let theme = Theme::darcula();
    cx.update(|cx| kit::init(&theme, cx));
    let mut made = None;
    let (_, cx) = cx.add_window_view(|window, cx| {
        let launch = Launch {
            started: Instant::now(),
            options: Options {
                exit_after_first_frame: false,
                report_first_frame: false,
                idle_seconds: None,
                visit_rounds: 0,
                watch_theme: false,
                report_frames: false,
            },
            theme,
            settings: Settings { sock: None },
            stub: None,
            theme_changes: None,
        };
        let mut controller = Controller::new(Workspaces::new(Vec::new()), Vec::new());
        controller
            .apply_sidebar(include_str!(
                "../../../proto/fixtures/gui/gui-sidebar.full.json"
            ))
            .expect("reads the fixture");
        let shell = cx.new(|cx| Shell::new(launch, controller, cx.focus_handle(), window, cx));
        made = Some(shell.clone());
        gpui_component::Root::new(shell, window, cx)
    });
    let shell = made.expect("a shell");
    shell.update(cx, |shell, _| shell.controller.hover("ws1", true));
    cx.simulate_keystrokes("f1");
    cx.run_until_parked();
    let still_held = shell.update(cx, |shell, _| shell.controller.hover("ws1", false));
    let off_fleet = ["f1", "f4", "f11"].map(|screen| {
        cx.simulate_keystrokes(screen);
        cx.run_until_parked();
        cx.debug_bounds("rail-paused").is_some()
    });
    cx.simulate_keystrokes("f2");
    cx.run_until_parked();
    shell.update(cx, |shell, cx| {
        shell.controller.toggle_sidebar();
        shell.controller.open_workspace("ws1");
        cx.notify();
    });
    cx.run_until_parked();
    let count = cx.debug_bounds("rail-paused").expect("a count");

    shell.update(cx, |shell, _| shell.controller.hover("ws1", true));
    cx.simulate_click(count.center(), gpui::Modifiers::default());
    cx.run_until_parked();

    let opened = shell.update(cx, |shell, _| {
        let selected = shell.controller.workspaces().selected();
        let selected = selected.map(|card| card.ws.clone());
        let held = shell.controller.hover("ws1", false);
        (shown_ws(shell), selected, held, shell.open_tab())
    });

    let ws2 = || Some("ws2".to_owned());
    assert_eq!(
        (still_held, off_fleet, opened),
        (false, [false; 3], (ws2(), ws2(), false, None))
    );

    shell.update(cx, |shell, cx| {
        let read = listed(&[("asks", "waiting-for-input"), ("ice", "iceboxed")]);
        shell.take_sidebar(&read, cx).expect("reads");
    });
    cx.run_until_parked();
    let centres = [
        "rail-plate-asks",
        "rail-iceboxed-icon",
        "rail-iceboxed-count",
    ]
    .map(|part| cx.debug_bounds(part).map(|bounds| bounds.center().x));

    // Half of the rail's width inside its border.
    assert_eq!(centres, [Some(px(25.5)); 3]);
}

#[gpui::test]
#[expect(clippy::arithmetic_side_effects, reason = "a pixel offset in a test")]
fn an_armada_head_and_its_rail_plate_offer_disbanding_it(cx: &mut TestAppContext) {
    let (shell, cx) = bare_shell(cx);
    shell.update(cx, |shell, cx| {
        let read = listed(&[("one", "idle")]);
        shell.take_sidebar(&read, cx).expect("reads");
        let armadas = serde_json::json!({"armadas": [{"name": "night", "mode": "pr",
            "paused": false, "items": [{"key": "app#1", "repo": "app", "id": "1",
                "title": "t", "status": "running", "workspace": "one"}]}]});
        assert!(shell.controller.apply_armadas(&armadas.to_string()));
        // a menu offers nothing while the server is down
        shell.link.server = ServerLink::new(Server::Connecting);
        cx.notify();
    });
    cx.run_until_parked();

    let asked = ["armada-night", "rail-armada-night"].map(|part| {
        if part.starts_with("rail") {
            shell.update(cx, |shell, cx| {
                shell.controller.toggle_sidebar();
                cx.notify();
            });
            cx.run_until_parked();
        }
        let at = cx.debug_bounds(part).expect("drawn").center();
        cx.simulate_mouse_down(at, MouseButton::Right, gpui::Modifiers::default());
        cx.simulate_mouse_up(at, MouseButton::Right, gpui::Modifiers::default());
        cx.run_until_parked();
        // "Disband…": the third row of the menu opened at the pointer
        cx.simulate_click(
            at + gpui::point(px(44.0), px(79.0)),
            gpui::Modifiers::default(),
        );
        cx.run_until_parked();
        let asked = cx.update(Window::has_active_dialog);
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();

        asked
    });

    assert_eq!(asked, [true, true]);
}

#[expect(clippy::arithmetic_side_effects, reason = "a pixel offset in a test")]
#[gpui::test]
fn the_armada_sidebar_card_offers_disbanding_and_folds_with_its_section(cx: &mut TestAppContext) {
    struct Night;

    impl ob_gui_views::Fetch for Night {
        fn get(&self, _path: &str) -> Result<String, FetchError> {
            Ok(
                serde_json::json!({"armadas": [{"name": "night", "mode": "pr",
                "paused": false, "items": [{"key": "app#1", "repo": "app", "id": "1",
                    "title": "t", "status": "running", "workspace": "one"}]}]})
                .to_string(),
            )
        }
    }

    let (shell, cx) = bare_shell(cx);
    cx.update(|window, cx| {
        shell.update(cx, |shell, cx| {
            let read = ob_gui_views::Fetch::get(&Night, "").expect("a body");
            assert!(shell.controller.apply_armadas(&read));
            shell.tabs.armada().refresh(&Night);
            // a menu offers nothing while the server is down
            shell.link.server = ServerLink::new(Server::Connecting);
            shell.show(Screen::Armada, window, cx);
        });
    });
    cx.run_until_parked();

    let at = cx
        .debug_bounds("armada-card-night")
        .expect("drawn")
        .center();
    cx.simulate_mouse_down(at, MouseButton::Right, gpui::Modifiers::default());
    cx.simulate_mouse_up(at, MouseButton::Right, gpui::Modifiers::default());
    cx.run_until_parked();
    // "Disband…": the third row of the menu opened at the pointer
    cx.simulate_click(
        at + gpui::point(px(44.0), px(79.0)),
        gpui::Modifiers::default(),
    );
    cx.run_until_parked();
    let asked = cx.update(Window::has_active_dialog);
    cx.simulate_keystrokes("escape");
    shell.update(cx, |shell, cx| {
        shell
            .tabs
            .armada()
            .toggle_section(ob_gui_views::ArmadaStanding::Running);
        cx.notify();
    });
    cx.run_until_parked();

    assert_eq!((asked, cx.debug_bounds("armada-card-night")), (true, None));
}

#[gpui::test]
fn an_armada_head_folds_its_workspaces_and_its_rail_plate_opens_one(cx: &mut TestAppContext) {
    let (shell, cx) = bare_shell(cx);
    shell.update(cx, |shell, cx| {
        let read = listed(&[("one", "idle"), ("two", "idle")]);
        shell.take_sidebar(&read, cx).expect("reads");
        let armadas = serde_json::json!({"armadas": [{"name": "night", "mode": "pr",
            "paused": false, "items": [{"key": "app#1", "repo": "app", "id": "1",
                "title": "t", "status": "running", "workspace": "one"}]}]});
        assert!(shell.controller.apply_armadas(&armadas.to_string()));
        cx.notify();
    });
    cx.run_until_parked();
    let click = |cx: &mut VisualTestContext, part: &'static str| {
        let at = cx.debug_bounds(part).expect("drawn").center();
        cx.simulate_click(at, gpui::Modifiers::default());
        cx.run_until_parked();
    };

    click(cx, "armada-night");
    let shown = shell.update(cx, |shell, _| {
        let selected = shell.tabs.armada_shown().selected().map(str::to_owned);
        (shell.open_tab(), selected)
    });
    assert_eq!(shown, (Some(Tab::Armada), Some("night".to_owned())));
    assert_eq!(cx.debug_bounds("armada-night"), None);
    cx.simulate_keystrokes("f2");
    cx.run_until_parked();
    click(cx, "armada-night");
    let folded = cx.debug_bounds("card-one").is_none();
    assert_eq!(shell.update(cx, |shell, _| shell.open_tab()), None);
    click(cx, "armada-night");
    cx.simulate_keystrokes("f2");
    cx.run_until_parked();
    click(cx, "card-one");
    let opened = shell.update(cx, |shell, _| shown_ws(shell));
    shell.update(cx, |shell, cx| {
        shell.controller.open_workspace("two");
        shell.controller.toggle_sidebar();
        cx.notify();
    });
    cx.run_until_parked();
    click(cx, "rail-armada-night");
    let from_rail = shell.update(cx, |shell, _| shown_ws(shell));

    let one = Some("one".to_owned());
    assert_eq!((folded, opened, from_rail), (true, one.clone(), one));
}

#[gpui::test]
fn the_empty_screen_button_and_the_fixture_scenario_open_the_orchestrator(cx: &mut TestAppContext) {
    let dir = std::env::temp_dir().join(format!("obg-ask-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("dir");
    let theme = Theme::darcula();
    cx.update(|cx| kit::init(&theme, cx));

    let mut open = |stub: Option<ob_gui_fixture::Server>, click: bool| {
        let theme = theme.clone();
        let mut made = None;
        let (_, cx) = cx.add_window_view(|window, cx| {
            let launch = Launch {
                started: Instant::now(),
                options: Options {
                    exit_after_first_frame: false,
                    report_first_frame: false,
                    idle_seconds: None,
                    visit_rounds: 0,
                    watch_theme: false,
                    report_frames: false,
                },
                theme,
                settings: Settings { sock: None },
                stub,
                theme_changes: None,
            };
            let controller = Controller::new(Workspaces::new(Vec::new()), Vec::new());
            let shell = cx.new(|cx| Shell::new(launch, controller, cx.focus_handle(), window, cx));
            made = Some(shell.clone());
            gpui_component::Root::new(shell, window, cx)
        });
        let shell = made.expect("a shell");
        cx.run_until_parked();
        if click {
            shell.update(cx, |shell, cx| {
                shell.link.list = ListState::Ready;
                shell.link.server = ServerLink::new(Server::Connecting);
                cx.notify();
            });
            cx.run_until_parked();
            let button = cx.debug_bounds("ask-orchestrator").expect("a button");
            cx.simulate_click(button.center(), gpui::Modifiers::default());
            cx.run_until_parked();
            let clicked = shell.read_with(cx, |shell, _| shell.open_tab());
            cx.simulate_keystrokes("alt-1 f3");
            cx.run_until_parked();
            return (clicked, shell.read_with(cx, |shell, _| shell.open_tab()));
        }
        (shell.read_with(cx, |shell, _| shell.open_tab()), None)
    };

    let clicked = open(None, true);
    let server = ob_gui_fixture::Server::start(&dir.join("obd.sock"), Scenario::Orchestrator)
        .expect("starts");
    let scenario = open(Some(server), false);

    let _removed = std::fs::remove_dir_all(&dir);
    assert_eq!(
        (clicked, scenario),
        (
            (Some(Tab::Orchestrator), Some(Tab::Prs)),
            (Some(Tab::Orchestrator), None)
        )
    );
}

#[gpui::test]
fn change_levels_edits_the_mapping_until_saved_or_escaped(cx: &mut TestAppContext) {
    let sock = PathBuf::from("/tmp").join(format!("obg-levels-{}.sock", std::process::id()));
    let _server = ob_gui_fixture::Server::start(&sock, Scenario::Full).expect("binds");
    let (shell, cx) = bare_shell(cx);
    cx.update(|window, cx| {
        shell.update(cx, |shell, cx| {
            shell.reach.daemon = Some(Daemon::new(sock.clone(), Duration::from_secs(2)));
            shell.toggle_tab(Tab::Work, window, cx);
        });
    });
    cx.run_until_parked();
    cx.simulate_keystrokes("m");
    cx.run_until_parked();
    let press = |cx: &mut VisualTestContext, press| {
        cx.update(|window, cx| {
            shell.update(cx, |shell, cx| {
                work_host::press_levels(shell, press, window, cx);
            });
        });
        cx.run_until_parked();
    };
    let editing = |cx: &mut VisualTestContext| {
        shell.update(cx, |shell, cx| {
            shell
                .work
                .levels_fields
                .as_ref()
                .map(|fields| fields[2].read(cx).value().to_string())
        })
    };

    press(cx, LevelsPress::Change);
    let opened = editing(cx);
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    let escaped = editing(cx);
    press(cx, LevelsPress::Change);
    press(cx, LevelsPress::Save);
    let refused = editing(cx);
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    let left = editing(cx);
    press(cx, LevelsPress::Change);
    shell.update(cx, |shell, cx| work_host::reread_mapped(shell, true, cx));
    let saved = editing(cx);
    std::fs::remove_file(&sock).unwrap_or_default();

    assert_eq!(
        (opened, escaped, refused, left, saved),
        (
            Some("Feature".to_owned()),
            None,
            Some("Feature".to_owned()),
            None,
            None
        )
    );
}

#[gpui::test]
fn the_ticket_filter_takes_typing_until_escape_or_enter(cx: &mut TestAppContext) {
    let theme = Theme::darcula();
    cx.update(|cx| kit::init(&theme, cx));
    let mut made = None;
    let (_, cx) = cx.add_window_view(|window, cx| {
        let launch = Launch {
            started: Instant::now(),
            options: Options {
                exit_after_first_frame: false,
                report_first_frame: false,
                idle_seconds: None,
                visit_rounds: 0,
                watch_theme: false,
                report_frames: false,
            },
            theme,
            settings: Settings { sock: None },
            stub: None,
            theme_changes: None,
        };
        let controller = Controller::new(Workspaces::new(Vec::new()), Vec::new());
        let shell = cx.new(|cx| Shell::new(launch, controller, cx.focus_handle(), window, cx));
        made = Some(shell.clone());
        gpui_component::Root::new(shell, window, cx)
    });
    let shell = made.expect("a shell");
    cx.update(|window, cx| {
        shell.update(cx, |shell, cx| shell.toggle_tab(Tab::Work, window, cx));
    });
    cx.run_until_parked();

    cx.simulate_keystrokes("/");
    cx.run_until_parked();
    cx.simulate_input("label:ui");
    cx.run_until_parked();
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    let entered = shell.update(cx, |shell, _| shell.tabs.work().filter().to_owned());
    cx.simulate_input("x");
    cx.run_until_parked();
    let after_enter = shell.update(cx, |shell, _| shell.tabs.work().filter().to_owned());

    cx.simulate_keystrokes("/");
    cx.run_until_parked();
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    let escaped = shell.update(cx, |shell, cx| {
        (
            shell.tabs.work().filter().to_owned(),
            shell.work.filter.read(cx).value().to_string(),
        )
    });

    cx.simulate_keystrokes("/");
    cx.run_until_parked();
    cx.simulate_keystrokes("f2");
    cx.run_until_parked();
    assert!(cx.update(|window, cx| shell.read(cx).window.focus.is_focused(window)));

    assert_eq!(
        (entered, after_enter, escaped),
        (
            "label:ui".to_owned(),
            "label:ui".to_owned(),
            (String::new(), String::new())
        )
    );
}

#[test]
fn a_question_mark_is_text_only_while_a_field_has_the_keyboard() {
    let cases: [(Overlay, &[Field], bool); 8] = [
        (Overlay::None, &[], false),
        (Overlay::None, &[Field::Popup], true),
        (Overlay::Composer, &[], true),
        (Overlay::Review, &[], false),
        (Overlay::Review, &[Field::Note], true),
        (Overlay::None, &[Field::Change], true),
        (Overlay::None, &[Field::Note], false),
        (Overlay::None, &[Field::Denial], true),
    ];

    for (overlay, open, expect) in cases {
        assert_eq!(is_typing(overlay, open), expect, "{open:?}");
    }
}

#[gpui::test]
fn the_turns_take_a_side_persist_and_give_way_to_a_narrow_window(cx: &mut TestAppContext) {
    let root = tempfile::tempdir().expect("a root");
    std::fs::create_dir_all(root.path().join(".overbridge")).expect("meta");
    let (shell, cx) = bare_shell(cx);
    cx.simulate_resize(gpui::size(px(1600.0), px(900.0)));
    shell.update(cx, |shell, cx| {
        shell.launched.root = root.path().to_path_buf();
        shell
            .take_sidebar(
                include_str!("../../../proto/fixtures/gui/gui-sidebar.full.json"),
                cx,
            )
            .expect("reads");
        shell.controller.open_workspace("ws1");
        cx.notify();
    });
    cx.run_until_parked();
    let press = |cx: &mut VisualTestContext, keys: &str| {
        cx.simulate_keystrokes(keys);
        cx.run_until_parked();
    };
    let seen = |cx: &mut VisualTestContext| {
        shell.read_with(cx, |shell, _| {
            let sides = shell.diff.column.sides;
            (
                sides.of(Side::Left),
                sides.of(Side::Right),
                shell.turns_focused(),
            )
        })
    };

    shell.update(cx, |shell, _| {
        shell.diff.column.sides = shell.diff.column.sides.picked(Side::Right, Content::Turns);
    });
    cx.update(|window, cx| {
        shell.update(cx, |shell, cx| {
            let intent = TurnsIntent::Turn {
                ws: "ws1".to_owned(),
                turn_at: 1000,
            };
            shell.run_turns_intent(intent, window, cx);
        });
    });
    cx.run_until_parked();
    let asked_for_diff = seen(cx);
    shell.update(cx, |shell, _| shell.diff.column.sides = Sides::default());
    press(cx, "alt-n");
    let opened = seen(cx);
    let kept = layout_file::load(root.path()).sides;
    press(cx, "alt-z");
    let zoomed = shell.read_with(cx, |shell, _| shell.diff.column.split.shows);
    press(cx, "alt-z");
    press(cx, "alt-n");
    press(cx, "alt-n");
    let shut = seen(cx);
    cx.simulate_resize(gpui::size(px(700.0), px(900.0)));
    press(cx, "alt-n");
    let narrow = seen(cx);
    press(cx, "alt-r");
    let asked = shell.read_with(cx, |shell, _| {
        (shell.diff.column.single, shell.turns_focused())
    });

    assert_eq!(
        (opened, shut, narrow),
        (
            (Content::Turns, Content::Diff, true),
            (Content::Claude, Content::Diff, false),
            (Content::Claude, Content::Diff, true),
        )
    );
    assert_eq!(
        (kept.of(Side::Left), kept.of(Side::Right)),
        (Content::Turns, Content::Diff)
    );
    assert_eq!(asked, (Some(Content::Requests), false));
    assert_eq!(zoomed, Shows::only(Side::Left));
    assert_eq!(asked_for_diff, (Content::Diff, Content::Turns, false));
}

#[gpui::test]
fn a_new_milestone_widens_its_button_until_pressed(cx: &mut TestAppContext) {
    let (shell, cx) = requests_shell(cx);
    let entry = r#"{"atMs":1,"kind":"opened","repo":"o/app","number":7,"title":"t","url":"https://example.test/7","ws":"ws1"}"#;
    let read = |cx: &mut VisualTestContext, body: String| {
        shell.update(cx, |shell, cx| {
            shell.on_event(Event::Read(ViewKey::Milestones, Ok(body)), cx);
            cx.notify();
        });
        cx.run_until_parked();
        cx.debug_bounds("title-milestones")
            .expect("the button")
            .size
            .width
    };
    cx.update(|_, cx| cx.set_reduce_motion(true));
    cx.simulate_resize(gpui::size(px(1600.0), px(1000.0)));

    let rest = read(cx, r#"{"entries":[]}"#.to_owned());
    let announcing = read(cx, format!(r#"{{"entries":[{entry}]}}"#));
    let bounds = cx.debug_bounds("title-milestones").expect("the button");
    cx.simulate_click(bounds.center(), gpui::Modifiers::default());
    let pressed = cx
        .debug_bounds("title-milestones")
        .expect("the button")
        .size
        .width;

    assert!(rest < px(60.0), "{rest:?}");
    assert!(announcing > px(200.0), "{announcing:?}");
    assert_eq!(pressed, rest);
    assert!(!shell.read_with(cx, |shell, _| shell.menus.milestones.open));
}

#[gpui::test]
fn a_press_with_the_log_open_only_closes_it(cx: &mut TestAppContext) {
    let (shell, cx) = requests_shell(cx);
    let entry = r#"{"atMs":1,"kind":"opened","repo":"o/app","number":7,"title":"t","url":"https://example.test/7","ws":"ws1"}"#;
    cx.update(|_, cx| cx.set_reduce_motion(true));
    cx.simulate_resize(gpui::size(px(1600.0), px(1000.0)));
    for body in [
        r#"{"entries":[]}"#.to_owned(),
        format!(r#"{{"entries":[{entry}]}}"#),
    ] {
        shell.update(cx, |shell, cx| {
            shell.menus.milestones.open = true;
            shell.on_event(Event::Read(ViewKey::Milestones, Ok(body)), cx);
            cx.notify();
        });
        cx.run_until_parked();
    }

    let bounds = cx.debug_bounds("title-milestones").expect("the button");
    cx.simulate_mouse_move(bounds.center(), None, gpui::Modifiers::default());
    cx.run_until_parked();
    cx.simulate_click(bounds.center(), gpui::Modifiers::default());

    let left = shell.read_with(cx, |shell, _| {
        let menu = &shell.menus.milestones;
        (menu.open, menu.news.text())
    });
    assert_eq!(left, (false, Some("PR opened".to_owned())));
}

#[gpui::test]
fn an_announcement_plays_out_and_the_resting_button_opens_the_log(cx: &mut TestAppContext) {
    let (shell, cx) = requests_shell(cx);
    let entry = r#"{"atMs":1,"kind":"opened","repo":"o/app","number":7,"title":"t","url":"https://example.test/7","ws":"ws2"}"#;
    cx.update(|_, cx| cx.set_reduce_motion(true));
    let read = |cx: &mut VisualTestContext, body: String| {
        shell.update(cx, |shell, cx| {
            shell.on_event(Event::Read(ViewKey::Milestones, Ok(body)), cx);
            cx.notify();
        });
        cx.run_until_parked();
    };
    let wait = |cx: &mut VisualTestContext, millis: u16| {
        cx.executor()
            .advance_clock(Duration::from_millis(u64::from(millis)));
        cx.run_until_parked();
    };
    let said = |cx: &mut VisualTestContext| {
        shell.read_with(cx, |shell, _| shell.menus.milestones.news.text())
    };

    read(cx, r#"{"entries":[]}"#.to_owned());
    read(cx, format!(r#"{{"entries":[{entry}]}}"#));
    let first = said(cx);
    wait(cx, motion::NEWS_WHAT_MS);
    let second = said(cx);
    wait(cx, motion::NEWS_WHICH_MS);
    let rested = said(cx);
    let bounds = cx.debug_bounds("title-milestones").expect("the button");
    cx.simulate_mouse_move(bounds.center(), None, gpui::Modifiers::default());
    cx.simulate_click(bounds.center(), gpui::Modifiers::default());

    assert_eq!(bounds.size.width, px(28.0));
    assert_eq!(
        (first, second, rested),
        (Some("PR opened".to_owned()), Some("app#7".to_owned()), None)
    );
    assert!(shell.read_with(cx, |shell, _| shell.menus.milestones.open));
}

#[gpui::test]
fn a_press_on_an_announcement_opens_its_workspace(cx: &mut TestAppContext) {
    let (shell, cx) = requests_shell(cx);
    let entry = r#"{"atMs":1,"kind":"opened","repo":"o/app","number":7,"title":"t","url":"https://example.test/7","ws":"ws2"}"#;
    cx.update(|_, cx| cx.set_reduce_motion(true));
    for body in [
        r#"{"entries":[]}"#.to_owned(),
        format!(r#"{{"entries":[{entry}]}}"#),
    ] {
        shell.update(cx, |shell, cx| {
            shell.on_event(Event::Read(ViewKey::Milestones, Ok(body)), cx);
            cx.notify();
        });
        cx.run_until_parked();
    }

    let bounds = cx.debug_bounds("title-milestones").expect("the button");
    cx.simulate_mouse_move(bounds.center(), None, gpui::Modifiers::default());
    cx.simulate_click(bounds.center(), gpui::Modifiers::default());
    cx.run_until_parked();

    let focused = shell.read_with(cx, |shell, _| {
        shell.controller.panel_workspace().map(str::to_owned)
    });
    assert_eq!(focused.as_deref(), Some("ws2"));
}

fn requests_shell(cx: &mut TestAppContext) -> (Entity<Shell>, &mut VisualTestContext) {
    let theme = Theme::darcula();
    cx.update(|cx| kit::init(&theme, cx));
    let mut controller = Controller::new(Workspaces::new(Vec::new()), Vec::new());
    controller
        .apply_sidebar(include_str!(
            "../../../proto/fixtures/gui/gui-sidebar.full.json"
        ))
        .expect("reads the fixture");
    let ws = "ws1".to_owned();
    controller.open_workspace(&ws);
    let mut made = None;
    let (_, cx) = cx.add_window_view(|window, cx| {
        let launch = Launch {
            started: Instant::now(),
            options: Options {
                exit_after_first_frame: false,
                report_first_frame: false,
                idle_seconds: None,
                visit_rounds: 0,
                watch_theme: false,
                report_frames: false,
            },
            theme,
            settings: Settings { sock: None },
            stub: None,
            theme_changes: None,
        };
        let reborrowed = &mut *window;
        let shell = cx.new(|cx| Shell::new(launch, controller, cx.focus_handle(), reborrowed, cx));
        made = Some(shell.clone());
        gpui_component::Root::new(shell, window, cx)
    });
    let shell = made.expect("a shell");

    (shell, cx)
}

#[gpui::test]
fn alt_r_opens_the_requests_on_a_side_and_approves_only_a_card_in_view(cx: &mut TestAppContext) {
    let (shell, cx) = requests_shell(cx);
    let ws = "ws1".to_owned();
    let rows = include_str!("../../../proto/fixtures/gui/gui-requests.full.json").to_owned();
    let on_side = |shell: &Shell| shell.diff.column.sides.side_of(Content::Requests).is_some();
    let shown = |shell: &Shell| {
        (
            on_side(shell),
            shell.layers.overlay.covers(),
            requests_side::waiting_in(shell, &ws),
            shell.requests.cursor(),
        )
    };

    shell.update(cx, |shell, _| {
        shell.requests = RequestsHost::new(std::env::temp_dir(), None, false);
    });
    cx.simulate_keystrokes("alt-r");
    shell.update(cx, |shell, _| shell.requests.apply(Ok(rows)));
    let opened = shell.read_with(cx, |shell, _| shown(shell));
    let press = |cx: &mut VisualTestContext, top_focused: bool| {
        shell.update(cx, |shell, _| shell.tops.focused = top_focused);
        cx.simulate_keystrokes("j");
        shell.read_with(cx, |shell, _| shell.requests.cursor())
    };
    let moved = [press(cx, true), press(cx, false)];
    cx.simulate_keystrokes("alt-r");
    let closed = shell.read_with(cx, |shell, _| on_side(shell));

    assert_eq!((opened, closed), ((true, false, 2, 0), false));
    assert_eq!(moved, [0, 1]);

    cx.simulate_keystrokes("alt-r j");
    cx.run_until_parked();
    let mut armed = |height: f32| {
        cx.simulate_resize(gpui::size(px(1600.0), px(height)));
        cx.run_until_parked();
        cx.simulate_keystrokes("escape a");
        cx.run_until_parked();
        shell.read_with(cx, |shell, _| shell.requests.wants_escape())
    };

    assert_eq!([armed(1000.0), armed(160.0)], [true, false]);
    assert!(armed(1000.0));

    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    let once = cx
        .debug_bounds("request-button-0")
        .expect("a button")
        .center();
    cx.simulate_click(once, gpui::Modifiers::default());
    cx.run_until_parked();
    cx.simulate_event(gpui::MouseDownEvent {
        position: once,
        click_count: 2,
        ..Default::default()
    });
    cx.simulate_event(MouseUpEvent {
        position: once,
        click_count: 2,
        ..Default::default()
    });
    cx.run_until_parked();
    let repeated = shell.read_with(cx, |shell, _| shell.requests.wants_escape());

    shell.update(cx, |shell, cx| {
        shell.press_request("escape", cx);
        shell.layers.cover = Cover::Gallery;
        shell.press_request("a", cx);
    });
    let covered = shell.read_with(cx, |shell, _| shell.requests.wants_escape());

    assert_eq!([repeated, covered], [true, false]);
}

type Floating = (&'static str, fn(&mut Shell, bool));

#[gpui::test]
fn a_panel_floating_over_the_requests_blocks_an_approval(cx: &mut TestAppContext) {
    let floating: [Floating; 2] = [
        ("the needs-you panel", |shell, on| {
            shell.menus.needed.open = on;
        }),
        ("the milestones panel", |shell, on| {
            shell.menus.milestones.open = on;
        }),
    ];
    let (shell, cx) = requests_shell(cx);
    let rows = include_str!("../../../proto/fixtures/gui/gui-requests.full.json").to_owned();
    shell.update(cx, |shell, _| {
        shell.requests = RequestsHost::new(std::env::temp_dir(), None, false);
    });
    cx.simulate_resize(gpui::size(px(1600.0), px(1000.0)));
    cx.simulate_keystrokes("alt-r");
    shell.update(cx, |shell, _| shell.requests.apply(Ok(rows)));
    cx.run_until_parked();
    cx.simulate_keystrokes("j");
    cx.run_until_parked();

    for (name, float) in floating {
        shell.update(cx, |shell, cx| {
            float(shell, true);
            shell.press_request("a", cx);
        });
        assert!(
            !shell.read_with(cx, |shell, _| shell.requests.wants_escape()),
            "{name}"
        );
        shell.update(cx, |shell, _| float(shell, false));
    }
    shell.update(cx, |shell, cx| shell.press_request("a", cx));
    assert!(shell.read_with(cx, |shell, _| shell.requests.wants_escape()));
}

#[gpui::test]
fn a_header_menu_over_the_requests_blocks_an_approval(cx: &mut TestAppContext) {
    let (shell, cx) = requests_shell(cx);
    let rows = include_str!("../../../proto/fixtures/gui/gui-requests.full.json").to_owned();
    shell.update(cx, |shell, _| {
        shell.requests = RequestsHost::new(std::env::temp_dir(), None, false);
    });
    cx.simulate_resize(gpui::size(px(1600.0), px(1000.0)));
    cx.simulate_keystrokes("alt-r");
    shell.update(cx, |shell, _| shell.requests.apply(Ok(rows)));
    cx.run_until_parked();
    cx.simulate_keystrokes("j");
    cx.run_until_parked();
    shell.update(cx, |shell, cx| {
        shell.tops.shown.as_mut().expect("a header").details_open = true;
        shell.press_request("a", cx);
    });
    let under_menu = shell.read_with(cx, |shell, _| shell.requests.wants_escape());

    assert!(!under_menu);
    shell.update(cx, |shell, cx| {
        shell.tops.shown.as_mut().expect("a header").details_open = false;
        shell.press_request("a", cx);
    });
    assert!(shell.read_with(cx, |shell, _| shell.requests.wants_escape()));
    cx.simulate_keystrokes("escape");
}

const ONE_AGENT: &str = r#"{"workspaces":[{"ws":"work","agent":{"state":"idle"},"repos":[],"iceboxed":false,"blocked":false},{"ws":"side","agent":{"state":"idle"},"repos":[],"iceboxed":false,"blocked":false}]}"#;

/// A manual request of `manual` and a pending one of `pending`, served to a shell with two workspaces.
fn asked_shell<'cx>(
    cx: &'cx mut TestAppContext,
    manual: &str,
    pending: &str,
) -> (Entity<Shell>, &'cx mut VisualTestContext) {
    let (shell, cx) = bare_shell(cx);
    let rows = include_str!("../../../proto/fixtures/gui/gui-requests.full.json")
        .replacen("\"ws1\"", &format!("\"{manual}\""), 1)
        .replacen("\"ws1\"", &format!("\"{pending}\""), 1);
    cx.simulate_resize(gpui::size(px(1600.0), px(1000.0)));
    shell.update(cx, |shell, cx| {
        shell.requests = RequestsHost::new(std::env::temp_dir(), None, false);
        shell.requests.apply(Ok(rows));
        shell.controller.apply_sidebar(ONE_AGENT).expect("reads");
        shell.controller.open_workspace("work");
        cx.notify();
    });
    cx.run_until_parked();

    (shell, cx)
}

fn press_header(cx: &mut VisualTestContext) {
    let button = cx.debug_bounds("header-requests").expect("a count");
    cx.simulate_click(button.center(), gpui::Modifiers::default());
    cx.run_until_parked();
}

/// The listed entries: the keys of the picked one's buttons, and whether it is the only one that waits.
fn listed_entries(shell: &Shell) -> (Vec<&'static str>, bool) {
    let sections = shell.requests.sections();
    let keys = sections.buttons.iter().map(|button| button.key).collect();

    (keys, sections.queue.is_empty())
}

#[gpui::test]
fn the_header_counts_and_the_pane_lists_only_the_shown_workspaces_requests(
    cx: &mut TestAppContext,
) {
    let (shell, cx) = asked_shell(cx, "side", "work");

    press_header(cx);
    let (keys, alone) = shell.update(cx, |shell, _| listed_entries(shell));
    shell.update(cx, |shell, cx| {
        shell.controller.open_workspace("side");
        cx.notify();
    });
    cx.run_until_parked();
    let other = shell.update(cx, |shell, _| listed_entries(shell));

    assert!(alone && !keys.is_empty());
    assert_eq!(other, (vec!["d", "N"], true));
}

#[gpui::test]
fn the_orchestrator_counts_and_lists_what_no_workspace_owns(cx: &mut TestAppContext) {
    let (shell, cx) = asked_shell(cx, "work", "@root");

    cx.update(|window, cx| {
        shell.update(cx, |shell, cx| {
            shell.toggle_tab(Tab::Orchestrator, window, cx);
            cx.notify();
        });
    });
    cx.run_until_parked();
    press_header(cx);
    let (keys, alone) = shell.update(cx, |shell, _| listed_entries(shell));

    assert!(shell.read_with(cx, |shell, _| requests_side::on_root(shell)));
    assert!(alone);
    assert!(keys.len() > 2, "{keys:?}");
}

const PROPOSALS: &str = include_str!("../../../proto/fixtures/gui/gui-proposals.full.json");

/// The change is laid out over a few frames: its room, its columns, then its lines.
fn redraw(shell: &Entity<Shell>, cx: &mut VisualTestContext) {
    for _ in 0..4 {
        shell.update(cx, |_, cx| cx.notify());
        cx.run_until_parked();
    }
}

/// The proposals of `host` on a side of `ws1`, drawn whole.
fn open_proposals(shell: &Entity<Shell>, cx: &mut VisualTestContext, host: ProposalsHost) {
    shell.update(cx, |shell, _| shell.proposals = host);
    cx.simulate_resize(gpui::size(px(1600.0), px(1000.0)));
    cx.simulate_keystrokes("alt-p");
    shell.update(cx, |shell, _| {
        shell.proposals.apply(Ok(PROPOSALS.to_owned()));
    });
    redraw(shell, cx);
}

/// Presses `name` on the proposals pane. Whether it asks to confirm a decision.
fn asks_after(shell: &Entity<Shell>, cx: &mut VisualTestContext, name: &str) -> bool {
    let key = Key {
        name: name.to_owned(),
        modifiers: Modifiers::NONE,
    };
    cx.update(|window, cx| {
        shell.update(cx, |shell, cx| {
            proposals_side::key(shell, &key, Some(name), window, cx);
            shell.proposals.wants_escape()
        })
    })
}

#[gpui::test]
fn the_proposals_pane_takes_clicks_on_its_buttons_and_on_a_line(cx: &mut TestAppContext) {
    let (shell, cx) = requests_shell(cx);
    open_proposals(
        &shell,
        cx,
        ProposalsHost::new(std::env::temp_dir(), None, false),
    );
    let state = |cx: &mut VisualTestContext| {
        shell.read_with(cx, |shell, _| {
            (shell.proposals.wants_escape(), shell.proposals.writing())
        })
    };
    let click = |cx: &mut VisualTestContext, selector: &'static str| {
        let at = cx.debug_bounds(selector).expect(selector).center();
        cx.simulate_click(at, gpui::Modifiers::default());
        cx.run_until_parked();
        state(cx)
    };

    let approve = click(cx, "proposal-button-0");
    let cancel = click(cx, "proposal-button-1");
    // The added line, under the heads of the file and the hunk and one unchanged line.
    shell.update(cx, |shell, cx| {
        proposals_side::picked(shell, Pick::Line(3), cx);
    });
    let noting = state(cx);

    assert_eq!(
        [approve, cancel, noting],
        [(true, false), (false, false), (true, true)]
    );
}

#[gpui::test]
fn the_proposals_pane_lists_the_shown_workspaces_and_the_orchestrator_the_rest(
    cx: &mut TestAppContext,
) {
    let (shell, cx) = asked_shell(cx, "work", "work");
    let rows = PROPOSALS
        .replacen("\"ws1\"", "\"work\"", 1)
        .replacen("\"ws1\"", "\"side\"", 1);
    let rules = include_str!("../../../proto/fixtures/gui/gui-requests.full.json").to_owned();
    shell.update(cx, |shell, cx| {
        shell.proposals = ProposalsHost::new(std::env::temp_dir(), None, false);
        shell.proposals.apply(Ok(rows));
        shell.proposals.apply_rules(Ok(rules));
        cx.notify();
    });
    cx.run_until_parked();
    let press = |cx: &mut VisualTestContext| {
        let button = cx.debug_bounds("header-proposals").expect("a count");
        cx.simulate_click(button.center(), gpui::Modifiers::default());
        cx.run_until_parked();
    };
    let listed = |cx: &mut VisualTestContext| {
        shell.read_with(cx, |shell, _| {
            shell.proposals.shown().map(|shown| shown.subject)
        })
    };

    press(cx);
    let own = listed(cx);
    shell.update(cx, |shell, cx| {
        shell.controller.open_workspace("side");
        cx.notify();
    });
    cx.run_until_parked();
    let other = listed(cx);
    cx.update(|window, cx| {
        shell.update(cx, |shell, cx| {
            shell.toggle_tab(Tab::Orchestrator, window, cx);
            cx.notify();
        });
    });
    cx.run_until_parked();
    press(cx);
    let unowned = listed(cx);

    assert!(shell.read_with(cx, |shell, _| proposals_side::on_root(shell)));
    assert_eq!(
        [own, other, unowned],
        [
            Some(ProposalSubject::File {
                ws: "work".to_owned(),
                id: 1,
                rev: 1,
            }),
            Some(ProposalSubject::File {
                ws: "side".to_owned(),
                id: 2,
                rev: 3,
            }),
            Some(ProposalSubject::Config {
                id: "fedcba9876543210fedcba9876543210".to_owned(),
                digest: "b4c1".to_owned(),
            }),
        ]
    );
}

/// `work` with nothing waiting, its diff beside the agent when `width` has room for both.
fn quiet_shell(cx: &mut TestAppContext, width: f32) -> (Entity<Shell>, &mut VisualTestContext) {
    let (shell, cx) = bare_shell(cx);
    cx.simulate_resize(gpui::size(px(width), px(1000.0)));
    cx.update(|window, cx| {
        shell.update(cx, |shell, cx| {
            shell.requests = RequestsHost::new(std::env::temp_dir(), None, false);
            shell.proposals = ProposalsHost::new(std::env::temp_dir(), None, false);
            shell.controller.apply_sidebar(ONE_AGENT).expect("reads");
            shell.controller.open_workspace("work");
            window.focus(&shell.window.focus, cx);
            cx.notify();
        });
    });
    redraw(&shell, cx);

    (shell, cx)
}

/// The requests named wait in `work`, and one proposal when `proposed`. What is then drawn over the diff.
fn set_waiting(
    shell: &Entity<Shell>,
    cx: &mut VisualTestContext,
    requests: &[&str],
    proposed: bool,
) -> Option<Content> {
    let fixture = include_str!("../../../proto/fixtures/gui/gui-requests.full.json");
    let mut asked: serde_json::Value = serde_json::from_str(fixture).expect("json");
    let rows: Vec<serde_json::Value> = requests
        .iter()
        .map(|name| {
            let mut row = asked["rows"][1].clone();
            row["ws"] = "work".into();
            row["id"] = name.repeat(32).into();
            row
        })
        .collect();
    asked["rows"] = rows.into();
    let proposals = if proposed {
        PROPOSALS.replace("\"ws1\"", "\"work\"")
    } else {
        r#"{"rows":[]}"#.to_owned()
    };
    shell.update(cx, |shell, _| {
        shell.requests.apply(Ok(asked.to_string()));
        shell.proposals.apply(Ok(proposals));
    });

    over_diff(shell, cx)
}

fn over_diff(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Option<Content> {
    redraw(shell, cx);
    shell.read_with(cx, |shell, _| pending_side::covering(shell, "work"))
}

fn diff_has_keys(shell: &Entity<Shell>, cx: &VisualTestContext) -> bool {
    shell.read_with(cx, |shell, _| {
        shell
            .diff
            .column
            .has_keyboard("work", shell.diff.column.width())
    })
}

#[gpui::test]
fn a_request_takes_the_diffs_place_without_the_keyboard_until_none_waits(cx: &mut TestAppContext) {
    let (shell, cx) = quiet_shell(cx, 1600.0);
    shell.update(cx, |shell, _| shell.diff.column.focus("work"));
    let state = |cx: &VisualTestContext| {
        shell.read_with(cx, |shell, _| {
            (requests_side::focused(shell), shell.requests.wants_escape())
        })
    };

    assert_eq!(
        set_waiting(&shell, cx, &["a"], false),
        Some(Content::Requests)
    );
    assert!(cx.debug_bounds("requests-pane").is_some());
    cx.simulate_keystrokes("a y");
    assert_eq!(
        (diff_has_keys(&shell, cx), state(cx)),
        (true, (false, false))
    );
    assert_eq!(
        shell.read_with(cx, |shell, _| popout_host::saved_sides(shell)),
        Sides::default()
    );

    let pressed = [(), ()].map(|()| {
        let approve = cx.debug_bounds("request-button-0").expect("a button");
        cx.simulate_click(approve.center(), gpui::Modifiers::default());
        cx.run_until_parked();
        state(cx)
    });
    assert_eq!(pressed, [(true, false), (true, true)]);

    assert_eq!(set_waiting(&shell, cx, &[], false), None);
    assert!(diff_has_keys(&shell, cx));
}

#[gpui::test]
fn only_a_new_item_covers_a_diff_the_user_went_back_to(cx: &mut TestAppContext) {
    let (shell, cx) = quiet_shell(cx, 1600.0);

    let first = [(&[][..], true), (&["a"][..], true), (&[][..], true)]
        .map(|(requests, proposed)| set_waiting(&shell, cx, requests, proposed));
    assert_eq!(
        first,
        [Content::Proposals, Content::Requests, Content::Proposals].map(Some)
    );

    cx.update(|window, cx| shell.update(cx, |shell, cx| shell.toggle_diff(window, cx)));
    let back = over_diff(&shell, cx);
    assert_eq!((back, diff_has_keys(&shell, cx)), (None, true));
    assert_eq!(
        set_waiting(&shell, cx, &["a"], true),
        Some(Content::Requests)
    );
    cx.simulate_keystrokes("alt-r");
    assert!(shell.read_with(cx, |shell, _| requests_side::focused(shell)));
    cx.simulate_keystrokes("alt-r");
    assert_eq!(over_diff(&shell, cx), None);

    shell.update(cx, |shell, _| {
        shell.diff.column.sides = Sides::default().picked(Side::Right, Content::Tasks);
    });
    assert_eq!(set_waiting(&shell, cx, &["a", "b"], true), None);
    shell.update(cx, |shell, _| shell.diff.column.sides = Sides::default());
    assert_eq!(over_diff(&shell, cx), None);
    assert_eq!(
        set_waiting(&shell, cx, &["a", "b", "c"], true),
        Some(Content::Requests)
    );
}

#[gpui::test]
fn a_diff_being_commented_on_is_covered_only_after_the_note(cx: &mut TestAppContext) {
    let (shell, cx) = quiet_shell(cx, 1600.0);
    let writing = shell.update(cx, |shell, _| {
        let read = crate::proposals_files::files("a.txt", "@@ -1 +1,2 @@\n x\n+y\n");
        shell.diff.diffs.ensure("work");
        let pane = shell.diff.diffs.get("work").expect("a pane");
        pane.set_files(read.files, Vec::new());
        pane.pick(Pick::Line(3));
        pane.pick(Pick::Command(Command::Comment(ob_gui_diff::Side::New)));
        shell.diff.diffs.writing("work")
    });

    assert!(writing);
    assert_eq!(set_waiting(&shell, cx, &["a"], false), None);
    shell.update(cx, |shell, _| shell.diff.diffs.retain(|_| false));
    assert_eq!(over_diff(&shell, cx), Some(Content::Requests));

    shell.update(cx, |shell, _| {
        let read = crate::proposals_files::files("a.txt", "@@ -1 +1,2 @@\n x\n+y\n");
        shell.diff.diffs.ensure("work");
        let pane = shell.diff.diffs.get("work").expect("a pane");
        pane.set_files(read.files, Vec::new());
        pane.pick(Pick::Line(3));
        pane.pick(Pick::Command(Command::Comment(ob_gui_diff::Side::New)));
    });
    assert_eq!(over_diff(&shell, cx), None);
}

#[gpui::test]
fn a_diff_asked_for_before_the_next_draw_is_not_covered(cx: &mut TestAppContext) {
    let (shell, cx) = quiet_shell(cx, 1600.0);
    assert_eq!(
        set_waiting(&shell, cx, &["a"], false),
        Some(Content::Requests)
    );
    cx.update(|window, cx| shell.update(cx, |shell, cx| shell.toggle_diff(window, cx)));
    assert_eq!(set_waiting(&shell, cx, &[], false), None);

    shell.update(cx, |shell, _| {
        let asked = include_str!("../../../proto/fixtures/gui/gui-requests.full.json");
        let mut asked: serde_json::Value = serde_json::from_str(asked).expect("json");
        let mut row = asked["rows"][1].clone();
        row["ws"] = "work".into();
        row["id"] = "b".repeat(32).into();
        asked["rows"] = vec![row].into();
        shell.requests.apply(Ok(asked.to_string()));
        pending_side::dismiss(shell);
    });

    assert_eq!(over_diff(&shell, cx), None);
}

#[gpui::test]
fn in_one_pane_a_request_covers_the_diff_and_never_the_terminal(cx: &mut TestAppContext) {
    let (shell, cx) = quiet_shell(cx, 700.0);
    let drawn = |cx: &mut VisualTestContext| {
        let pane = cx.debug_bounds("requests-pane").is_some();
        let placement = shell.read_with(cx, |shell, _| shell.placement("work"));
        (pane, placement)
    };

    set_waiting(&shell, cx, &["a"], false);
    assert_eq!(drawn(cx), (false, Placement::Hidden));

    shell.update(cx, |shell, _| shell.diff.column.open_full("work"));
    assert_eq!(over_diff(&shell, cx), None);
    set_waiting(&shell, cx, &["a", "b"], false);
    cx.simulate_keystrokes("a y");
    let armed = shell.read_with(cx, |shell, _| shell.requests.wants_escape());
    assert_eq!((drawn(cx), armed), ((true, Placement::Full), false));

    set_waiting(&shell, cx, &[], false);
    assert_eq!(drawn(cx), (false, Placement::Full));
}

#[gpui::test]
fn a_proposal_decision_names_the_revision_that_was_drawn(cx: &mut TestAppContext) {
    let dir = PathBuf::from("/tmp").join(format!("obg-prop-side-{}", std::process::id()));
    let (daemon, posted) =
        crate::test_obd::fake_obd(&dir, r#"{"id":"act-1","status":"ok"}"#, PROPOSALS);
    std::fs::create_dir_all(dir.join(".overbridge")).expect("meta");
    let token = dir.join(".overbridge").join(ob_action::HUMAN_TOKEN_FILE);
    std::fs::write(token, "s3cret\n").expect("token");
    let (shell, cx) = requests_shell(cx);
    open_proposals(
        &shell,
        cx,
        ProposalsHost::new(dir.clone(), Some(daemon), false),
    );

    let revised = PROPOSALS
        .replacen("\"rev\": 1", "\"rev\": 2", 1)
        .replacen("+y", "+z", 1);
    shell.update(cx, |shell, _| shell.proposals.apply(Ok(revised)));
    let undrawn = asks_after(&shell, cx, "a");
    shell.update(cx, |shell, _| {
        shell.proposals.apply(Ok(PROPOSALS.to_owned()));
    });
    redraw(&shell, cx);
    let drawn = asks_after(&shell, cx, "a");
    asks_after(&shell, cx, "y");
    cx.run_until_parked();

    let sent: Vec<serde_json::Value> = posted
        .lock()
        .expect("lock")
        .iter()
        .map(|body| body["args"].clone())
        .collect();
    std::fs::remove_dir_all(&dir).unwrap_or_default();
    assert_eq!([undrawn, drawn], [false, true]);
    assert_eq!(
        sent,
        [serde_json::json!({"workspace": "ws1", "id": 1, "rev": 1, "verdict": "approve"})]
    );
}

type Covering = (&'static str, fn(&mut Shell, bool));

#[gpui::test]
fn a_covered_or_unread_proposal_is_not_approved(cx: &mut TestAppContext) {
    let covers: [Covering; 2] = [
        ("a view over the window", |shell, on| {
            shell.layers.cover = if on { Cover::Gallery } else { Cover::None };
        }),
        ("the header's menu", |shell, on| {
            shell.tops.shown.as_mut().expect("a header").details_open = on;
        }),
    ];
    let (shell, cx) = requests_shell(cx);
    open_proposals(
        &shell,
        cx,
        ProposalsHost::new(std::env::temp_dir(), None, false),
    );

    for (name, cover) in covers {
        shell.update(cx, |shell, _| cover(shell, true));
        assert!(!asks_after(&shell, cx, "a"), "{name}");
        shell.update(cx, |shell, _| cover(shell, false));
        redraw(&shell, cx);
    }
    assert!(asks_after(&shell, cx, "a"));
    asks_after(&shell, cx, "escape");

    let long = "+y\\n".repeat(200);
    let cut = PROPOSALS
        .replacen("\"rev\": 1", "\"rev\": 2", 1)
        .replacen("+1,2 @@", "+1,201 @@", 1)
        .replacen("+y\\n", &long, 1);
    shell.update(cx, |shell, _| shell.proposals.apply(Ok(cut)));
    redraw(&shell, cx);
    assert!(!asks_after(&shell, cx, "a"), "the end is below the pane");
}

#[gpui::test]
fn a_workspace_tab_loads_its_column_and_reads_again_off_the_ui_thread(cx: &mut TestAppContext) {
    const DIFF: &str = r#"{"repos":[{"repo":"repo","diff":"diff --git a/a.txt b/a.txt\n--- a/a.txt\n+++ b/a.txt\n@@ -1 +1 @@\n-one\n+two\n"}]}"#;
    let dir = PathBuf::from("/tmp").join(format!("obg-column-{}", std::process::id()));
    let (daemon, posted) = crate::test_obd::fake_obd(&dir, "{}", DIFF);
    let theme = Theme::darcula();
    cx.update(|cx| kit::init(&theme, cx));
    let mut controller = Controller::new(Workspaces::new(Vec::new()), Vec::new());
    controller
        .apply_sidebar(include_str!(
            "../../../proto/fixtures/gui/gui-sidebar.full.json"
        ))
        .expect("reads the fixture");
    let ws = controller.workspaces().cards()[0].ws.clone();
    controller.open_workspace(&ws);
    let mut made = None;
    let (_, cx) = cx.add_window_view(|window, cx| {
        let launch = Launch {
            started: Instant::now(),
            options: Options {
                exit_after_first_frame: false,
                report_first_frame: false,
                idle_seconds: None,
                visit_rounds: 0,
                watch_theme: false,
                report_frames: false,
            },
            theme: theme.clone(),
            settings: Settings { sock: None },
            stub: None,
            theme_changes: None,
        };
        let reborrowed = &mut *window;
        let shell = cx.new(|cx| Shell::new(launch, controller, cx.focus_handle(), reborrowed, cx));
        made = Some(shell.clone());
        gpui_component::Root::new(shell, window, cx)
    });
    let shell = made.expect("a shell");
    let files = |shell: &mut Shell| {
        shell
            .diff
            .diffs
            .get(&ws)
            .map(|pane| pane.state().files().len())
    };

    shell.update(cx, |shell, cx| {
        shell.diff.diffs = Diffs::new(dir.clone(), theme.clone(), Some(daemon));
        shell.diff.column.read = None;
        cx.notify();
    });
    cx.run_until_parked();
    let loaded = shell.update(cx, |shell, _| files(shell));

    shell.update(cx, |shell, cx| {
        if let Some(pane) = shell.diff.diffs.get(&ws) {
            pane.set_files(Vec::new(), Vec::new());
        }
        let changed = Event::Read(ViewKey::Agent(ws.clone()), Ok("busy".to_owned()));
        shell.on_event(changed, cx);
    });
    cx.run_until_parked();
    let reloaded = shell.update(cx, |shell, _| files(shell));

    let scope = |shell: &mut Shell| shell.diff.diffs.scope(&ws);
    let asked = shell.update(cx, |shell, cx| {
        shell.switch_scope(&ws, Scope::Uncommitted, cx);
        scope(shell)
    });
    cx.run_until_parked();
    let switched = shell.update(cx, |shell, _| scope(shell));

    let kept = shell.update(cx, |shell, cx| {
        shell.diff.switch_error = Some(("other".to_owned(), "failed".to_owned()));
        shell.switch_scope(&ws, Scope::Uncommitted, cx);
        cx.notify();
        shell.diff.switch_error.clone()
    });
    cx.run_until_parked();
    let still = shell.update(cx, |shell, _| shell.diff.switch_error.take());

    let turn_asked = shell.update(cx, |shell, cx| {
        shell.show_turn_diff(&ws, 1, None, cx);
        scope(shell)
    });
    cx.run_until_parked();
    let turn_shown = shell.update(cx, |shell, _| scope(shell));

    let posts = || posted.lock().expect("lock").len();
    let posting = shell.update(cx, |shell, cx| {
        shell.apply_patch(&ws, PatchAction::Stage, "patch", cx);
        posts()
    });
    cx.run_until_parked();
    let landed = posts();
    std::fs::remove_dir_all(&dir).unwrap_or_default();

    assert_eq!((loaded, reloaded), (Some(1), Some(1)));
    assert_eq!((asked, switched), (Scope::Branch, Scope::Uncommitted));
    assert_eq!((turn_asked, turn_shown), (Scope::Uncommitted, Scope::Turn));
    assert_eq!((posting, landed), (0, 1));
    assert_eq!(still, kept);
}

#[gpui::test]
fn the_reviews_screen_reads_the_selected_reviews_diff_and_d_fills_the_window(
    cx: &mut TestAppContext,
) {
    let sock = PathBuf::from("/tmp").join(format!("obg-rd-{}.sock", std::process::id()));
    let _server = ob_gui_fixture::Server::start(&sock, Scenario::Full).expect("binds");
    let theme = Theme::darcula();
    cx.update(|cx| kit::init(&theme, cx));
    let controller = Controller::new(Workspaces::new(Vec::new()), Vec::new());
    let mut made = None;
    let (_, cx) = cx.add_window_view(|window, cx| {
        let launch = Launch {
            started: Instant::now(),
            options: Options {
                exit_after_first_frame: false,
                report_first_frame: false,
                idle_seconds: None,
                visit_rounds: 0,
                watch_theme: false,
                report_frames: false,
            },
            theme: theme.clone(),
            settings: Settings { sock: None },
            stub: None,
            theme_changes: None,
        };
        let reborrowed = &mut *window;
        let shell = cx.new(|cx| Shell::new(launch, controller, cx.focus_handle(), reborrowed, cx));
        made = Some(shell.clone());
        gpui_component::Root::new(shell, window, cx)
    });
    let shell = made.expect("a shell");
    cx.update(|window, cx| {
        shell.update(cx, |shell, cx| {
            shell.reach.daemon = Some(Daemon::new(sock.clone(), Duration::from_secs(2)));
            shell.toggle_tab(Tab::Prs, window, cx);
        });
    });
    cx.run_until_parked();
    let read = shell.update(cx, |shell, _| {
        shell
            .reviews
            .diff
            .pane()
            .is_some_and(|pane| pane.rows() > 1)
    });
    let carded = cx.debug_bounds("pr-app#7").is_some();
    cx.simulate_keystrokes("shift-d");
    cx.run_until_parked();
    let full = shell.update(cx, |shell, _| shell.reviews.diff.full());
    let away = shell.update(cx, |shell, _| shell.controller.collapsed());
    cx.simulate_keystrokes("shift-d f2");
    cx.run_until_parked();
    let back = shell.update(cx, |shell, _| shell.controller.collapsed());
    cx.simulate_keystrokes("f4");
    cx.run_until_parked();
    let compact = cx.update(|window, cx| {
        shell.update(cx, |shell, cx| {
            shell.press_in_list("v", window, cx);
            shell.controller.compact()
        })
    });

    assert_eq!(
        (read, carded, full, away, back, compact),
        (true, true, true, false, false, true)
    );
}

#[gpui::test]
fn a_suggestions_button_posts_its_start(cx: &mut TestAppContext) {
    let sock = PathBuf::from("/tmp").join(format!("obg-picks-{}.sock", std::process::id()));
    let _server = ob_gui_fixture::Server::start(&sock, Scenario::Full).expect("binds");
    let theme = Theme::darcula();
    cx.update(|cx| kit::init(&theme, cx));
    let controller = Controller::new(Workspaces::new(Vec::new()), Vec::new());
    let mut made = None;
    let (_, cx) = cx.add_window_view(|window, cx| {
        let launch = Launch {
            started: Instant::now(),
            options: Options {
                exit_after_first_frame: false,
                report_first_frame: false,
                idle_seconds: None,
                visit_rounds: 0,
                watch_theme: false,
                report_frames: false,
            },
            theme: theme.clone(),
            settings: Settings { sock: None },
            stub: None,
            theme_changes: None,
        };
        let reborrowed = &mut *window;
        let shell = cx.new(|cx| Shell::new(launch, controller, cx.focus_handle(), reborrowed, cx));
        made = Some(shell.clone());
        gpui_component::Root::new(shell, window, cx)
    });
    let shell = made.expect("a shell");
    cx.update(|window, cx| {
        shell.update(cx, |shell, cx| {
            shell.reach.daemon = Some(Daemon::new(sock.clone(), Duration::from_secs(2)));
            shell.toggle_tab(Tab::Work, window, cx);
        });
    });
    cx.run_until_parked();
    let noted = |shell: &mut Shell| {
        shell
            .tabs
            .work()
            .picks()
            .map(|found| !found.picks[0].notes.is_empty())
    };
    let before = shell.update(cx, |shell, _| noted(shell));

    let button = cx
        .debug_bounds("work-pick-start-0")
        .expect("a button")
        .center();
    cx.simulate_click(button, gpui::Modifiers::default());
    cx.run_until_parked();
    let after = shell.update(cx, |shell, _| noted(shell));
    std::fs::remove_file(&sock).unwrap_or_default();

    assert_eq!((before, after), (Some(false), Some(true)));
}

#[gpui::test]
fn the_perf_window_key_reads_the_new_window_and_reload_needs_a_server(cx: &mut TestAppContext) {
    let sock = PathBuf::from("/tmp").join(format!("obg-perf-{}.sock", std::process::id()));
    let _server = ob_gui_fixture::Server::start(&sock, Scenario::Errors).expect("binds");
    let theme = Theme::darcula();
    cx.update(|cx| kit::init(&theme, cx));
    let controller = Controller::new(Workspaces::new(Vec::new()), Vec::new());
    let mut made = None;
    let (_, cx) = cx.add_window_view(|window, cx| {
        let launch = Launch {
            started: Instant::now(),
            options: Options {
                exit_after_first_frame: false,
                report_first_frame: false,
                idle_seconds: None,
                visit_rounds: 0,
                watch_theme: false,
                report_frames: false,
            },
            theme: theme.clone(),
            settings: Settings { sock: None },
            stub: None,
            theme_changes: None,
        };
        let reborrowed = &mut *window;
        let shell = cx.new(|cx| Shell::new(launch, controller, cx.focus_handle(), reborrowed, cx));
        made = Some(shell.clone());
        gpui_component::Root::new(shell, window, cx)
    });
    let shell = made.expect("a shell");
    cx.update(|window, cx| {
        shell.update(cx, |shell, cx| shell.toggle_tab(Tab::Perf, window, cx));
    });
    cx.run_until_parked();
    cx.simulate_keystrokes("r");
    cx.run_until_parked();
    let without_server = shell.update(cx, |shell, _| newest_error(shell));

    shell.update(cx, |shell, _| {
        shell.reach.daemon = Some(Daemon::new(sock.clone(), Duration::from_secs(2)));
    });
    cx.simulate_keystrokes("w");
    cx.run_until_parked();
    let notes = shell.update(cx, |shell, _| {
        format!("{:?}", shell.tabs.perf_shown().notes())
    });
    std::fs::remove_file(&sock).unwrap_or_default();

    assert_eq!(without_server.as_deref(), Some(DOWN));
    assert!(
        notes.contains("fails every read"),
        "the new window was read: {notes}"
    );
}

#[test]
fn a_command_chord_is_never_the_bare_key() {
    let cases = [
        ("d", "d"),
        ("cmd-d", "super-d"),
        ("cmd-enter", "super-enter"),
    ];
    for (typed, want) in cases {
        let keystroke = gpui::Keystroke::parse(typed).expect("a keystroke");

        assert_eq!(key_of(&keystroke).name, want, "{typed}");
    }
}

#[gpui::test]
fn hiding_ci_picked_from_a_menu_gives_the_side_back(cx: &mut TestAppContext) {
    const SIDEBAR: &str = include_str!("../../../proto/fixtures/gui/gui-sidebar.full.json");
    let (shell, cx) = bare_shell(cx);
    cx.simulate_resize(gpui::size(px(1600.0), px(900.0)));
    shell.update(cx, |shell, cx| {
        shell.take_sidebar(SIDEBAR, cx).expect("reads");
        shell.controller.open_workspace("ws1");
        cx.notify();
    });
    cx.run_until_parked();

    let back = shell.update(cx, |shell, cx| {
        shell.diff.column.sides = Sides::default().picked(Side::Right, Content::Shell);
        content_host::replacing(shell, Side::Right, Content::Ci);
        shell.diff.column.sides = shell.diff.column.sides.picked(Side::Right, Content::Ci);
        content_host::toggle(shell, Content::Ci, cx);
        shell.diff.column.sides.of(Side::Right)
    });

    assert_eq!(back, Content::Shell);
}

#[gpui::test]
fn showing_the_ci_panel_closes_the_gallery(cx: &mut TestAppContext) {
    let (shell, cx) = bare_shell(cx);

    let cover = shell.update(cx, |shell, cx| {
        shell.layers.cover = Cover::Gallery;
        content_host::show(shell, Content::Ci, cx);
        shell.layers.cover
    });

    assert_eq!(cover, Cover::None);
}

#[gpui::test]
fn only_the_latest_decision_pressed_during_a_send_goes_out_after_it(cx: &mut TestAppContext) {
    let dir = std::env::temp_dir().join(format!("obg-decide-{}", std::process::id()));
    let (daemon, posted) = crate::test_obd::fake_obd(&dir, r#"{"id":"act-1","status":"ok"}"#, "{}");
    let (shell, cx) = bare_shell(cx);
    let mut actions = Actions::new(dir, Some(daemon));
    actions.use_stub();

    shell.update(cx, |shell, cx| {
        shell.reach.tab_actions = Arc::new(Mutex::new(actions));
        for offer in [Decide::Actioned, Decide::Actioned, Decide::Dismissed] {
            feedback_host::decide(shell, "ws1", "f1", offer, cx);
        }
    });
    cx.run_until_parked();

    let outcomes: Vec<_> = posted
        .lock()
        .expect("lock")
        .iter()
        .map(|body| body["args"]["outcome"].clone())
        .collect();
    assert_eq!(outcomes, ["actioned", "dismissed"]);
}

#[test]
fn only_cmd_k_alone_is_read_as_super_k() {
    let names = ["cmd-k", "cmd-shift-k", "cmd-alt-k", "ctrl-k"].map(|chord| {
        gpui::Keystroke::parse(chord)
            .map(|keystroke| palette_press(&keystroke))
            .unwrap()
    });

    assert_eq!(names, ["super-k", "shift-super-k", "alt-super-k", "ctrl-k"]);
}
