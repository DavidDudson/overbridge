use ob_gui_views::{ActionCall, app_call};
use ob_proto::gui::{TopKeyAction, TopMenu};

use crate::controller::Outcome;
use crate::more_menu::More;
use crate::pr_header::HeaderAction;

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Pressed {
    Window(Outcome),
    Open(String),
    App { call: ActionCall, told: String },
    Nothing(String),
}

pub(crate) fn resolve(menu: Result<TopMenu, String>, key: &str) -> Pressed {
    let menu = match menu {
        Ok(menu) => menu,
        Err(fault) => return otherwise(key, &fault),
    };
    let Some(found) = menu.keys.into_iter().find(|entry| entry.key == key) else {
        return otherwise(key, "no action");
    };
    let app = |repo: String, id: String, start: bool| Pressed::App {
        call: app_call(&menu.ws, &repo, &id, start),
        told: format!("{} {id}", if start { "starting" } else { "stopping" }),
    };

    match found.action {
        TopKeyAction::Open { url } => Pressed::Open(url),
        TopKeyAction::Start { repo, id } => app(repo, id, true),
        TopKeyAction::Stop { repo, id } => app(repo, id, false),
    }
}

fn otherwise(key: &str, why: &str) -> Pressed {
    HeaderAction::of_leader_key(key)
        .map(Outcome::Header)
        .or_else(|| More::of_leader_key(key).map(Outcome::Menu))
        .map_or_else(
            || Pressed::Nothing(format!("Leader {key}: {why}")),
            Pressed::Window,
        )
}

#[cfg(test)]
mod tests {
    use ob_gui_views::app_call;
    use ob_proto::gui::{TopKey, TopKeyAction, TopMenu};
    use pretty_assertions::assert_eq;

    use super::{Pressed, resolve};
    use crate::controller::Outcome;
    use crate::more_menu::More;
    use crate::pr_header::HeaderAction;

    fn menu() -> TopMenu {
        let key = |key: &str, action| TopKey {
            key: key.to_owned(),
            action,
        };
        let app = |id: &str| (("api".to_owned()), id.to_owned());
        let (repo, web) = app("web");
        let (other, db) = app("db");

        TopMenu {
            ws: "w1".to_owned(),
            dir: "/w1".to_owned(),
            editor: None,
            projects: Vec::new(),
            kept: None,
            buttons: Vec::new(),
            prs: Vec::new(),
            keys: vec![
                key(
                    "p",
                    TopKeyAction::Open {
                        url: "https://pr.test/3".to_owned(),
                    },
                ),
                key("1", TopKeyAction::Start { repo, id: web }),
                key(
                    "2",
                    TopKeyAction::Stop {
                        repo: other,
                        id: db,
                    },
                ),
            ],
        }
    }

    #[test]
    fn a_shared_key_opens_its_link_and_else_keeps_the_window_action() {
        let mut linked = menu();
        linked.keys.push(TopKey {
            key: "i".to_owned(),
            action: TopKeyAction::Open {
                url: "https://item.test/7".to_owned(),
            },
        });

        assert_eq!(
            [
                resolve(Ok(linked), "i"),
                resolve(Ok(menu()), "i"),
                resolve(Err("obd is down".to_owned()), "w"),
            ],
            [
                Pressed::Open("https://item.test/7".to_owned()),
                Pressed::Window(Outcome::Header(HeaderAction::Details)),
                Pressed::Window(Outcome::Menu(More::Item)),
            ]
        );
    }

    #[test]
    fn a_key_opens_its_link_toggles_its_app_or_says_why_not() {
        let got = ["p", "1", "2", "9"].map(|key| resolve(Ok(menu()), key));

        assert_eq!(
            got,
            [
                Pressed::Open("https://pr.test/3".to_owned()),
                Pressed::App {
                    call: app_call("w1", "api", "web", true),
                    told: "starting web".to_owned(),
                },
                Pressed::App {
                    call: app_call("w1", "api", "db", false),
                    told: "stopping db".to_owned(),
                },
                Pressed::Nothing("Leader 9: no action".to_owned()),
            ]
        );
        assert_eq!(
            resolve(Err("obd is down".to_owned()), "1"),
            Pressed::Nothing("Leader 1: obd is down".to_owned())
        );
    }
}
