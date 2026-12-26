use std::io::Write;

use ob_cli::Env;
use ob_proto::gui::{TopEditor, TopKey, TopKeyAction, TopMenu, TopMenuButton, TopMenuPr};
use ob_top_cmd::{Act, Action, Snapshot, TopPane, activate, buttons, custom_labels};

use crate::host::{Machine, Parts, on_path, resolved};
use crate::io::{RunIo, drive};
use crate::read::{System, workspace_scope};
use crate::top_run::{Detached, run_button};
use crate::{custom_button_for, explore_panel};

#[derive(Debug, Clone, PartialEq, Eq)]
enum Command {
    Pane {
        ws: Option<String>,
    },
    Button {
        id: String,
        repo: String,
        ws: Option<String>,
    },
    Menu {
        ws: Option<String>,
    },
    Explore {
        repo: String,
    },
    Usage,
}

/// `--name v` or `--name=v`; none for any other word.
fn options(rest: &[String], names: &[&str]) -> Option<Vec<(String, String)>> {
    let mut found = Vec::new();
    let mut words = rest.iter();

    while let Some(word) = words.next() {
        let (name, value) = match word.split_once('=') {
            Some((name, value)) => (name, value.to_owned()),
            None => (word.as_str(), words.next()?.clone()),
        };

        if !names.contains(&name) {
            return None;
        }

        found.push((name.to_owned(), value));
    }

    Some(found)
}

fn pick(found: &[(String, String)], name: &str) -> Option<String> {
    found
        .iter()
        .rev()
        .find(|(key, _)| key == name)
        .map(|(_, value)| value.clone())
        .filter(|value| !value.is_empty())
}

/// None for another command's words (`top refresh`, `top press`, `top sweep`, `explore shell`).
fn parse(args: &[String]) -> Option<Command> {
    let words: Vec<&str> = args.iter().map(String::as_str).collect();

    match words.as_slice() {
        ["top", rest @ ..] if rest.first().is_none_or(|word| word.starts_with('-')) => {
            let found = options(args.get(1..)?, &["--ws"])?;

            Some(Command::Pane {
                ws: pick(&found, "--ws"),
            })
        }
        ["top", "run", rest @ ..] => {
            let (id, rest) = match rest.split_first() {
                Some((id, rest)) if !id.starts_with('-') => (Some((*id).to_owned()), rest),
                _ => (None, rest),
            };
            let owned: Vec<String> = rest.iter().map(|word| (*word).to_owned()).collect();
            let found = options(&owned, &["--ws", "--repo"])?;

            Some(match (id, pick(&found, "--repo")) {
                (Some(id), Some(repo)) => Command::Button {
                    id,
                    repo,
                    ws: pick(&found, "--ws"),
                },
                _ => Command::Usage,
            })
        }
        ["top", "menu", ..] => {
            let found = options(args.get(2..)?, &["--ws"])?;

            Some(Command::Menu {
                ws: pick(&found, "--ws"),
            })
        }
        ["explore", "panel", repo] if !repo.starts_with('-') => Some(Command::Explore {
            repo: (*repo).to_owned(),
        }),
        _ => None,
    }
}

fn say(out: &mut dyn Write, text: &str) {
    // a closed stream cannot be reported anywhere
    writeln!(out, "{text}").unwrap_or_default();
}

fn workspace(env: &Env, named: Option<String>) -> Option<String> {
    named.or_else(|| env.name.clone())
}

fn menu(
    snap: &Snapshot,
    kept: Option<String>,
    installed: &dyn Fn(&str) -> bool,
    prs: &dyn Fn(&[String]) -> Vec<TopMenuPr>,
) -> TopMenu {
    let linked: Vec<String> = snap
        .links
        .iter()
        .filter(|link| link.pr.is_some())
        .map(|link| link.url.clone())
        .collect();

    let editor = buttons(snap).into_iter().find_map(|button| {
        let Action::Editor { cmd, .. } = button.action else {
            return None;
        };

        Some(TopEditor {
            name: cmd
                .first()
                .map_or_default(|program| program.rsplit('/').next().unwrap_or(program).to_owned()),
            argv: resolved(&cmd, installed),
        })
    });

    TopMenu {
        ws: snap.ws.clone(),
        dir: snap.dir.clone(),
        editor,
        kept,
        buttons: custom_labels(snap)
            .into_iter()
            .filter(|(custom, _)| {
                custom.run || custom.url.as_deref().is_some_and(|url| !url.is_empty())
            })
            .map(|(custom, label)| TopMenuButton {
                key: format!("{}/{}", custom.repo, custom.id),
                label,
            })
            .collect(),
        keys: keys(snap),
        prs: prs(&linked),
    }
}

fn keys(snap: &Snapshot) -> Vec<TopKey> {
    let app = |at: usize| {
        let app = snap.apps.get(at)?;

        Some((app.repo.clone(), app.id.clone()))
    };

    buttons(snap)
        .into_iter()
        .filter_map(|button| {
            let key = button.key?;
            let action = match activate(&button, snap)? {
                Act::Open(url) => TopKeyAction::Open { url },
                Act::Start(at) => app(at).map(|(repo, id)| TopKeyAction::Start { repo, id })?,
                Act::Stop(at) => app(at).map(|(repo, id)| TopKeyAction::Stop { repo, id })?,
                Act::Spawn(_)
                | Act::Run(_)
                | Act::Pane(_)
                | Act::Cleanup
                | Act::Ready { .. }
                | Act::Merge(_)
                | Act::Back => return None,
            };

            Some(TopKey {
                key: key.to_string(),
                action,
            })
        })
        .collect()
}

/// The exit code; none for another command.
pub fn run(env: &Env, args: &[String], io: &mut RunIo<'_>) -> Option<i32> {
    let command = parse(args)?;

    Some(match command {
        Command::Usage => {
            say(
                io.err,
                "overbridge: usage: overbridge top run <id> --repo <name> [--ws name]",
            );

            1
        }
        Command::Explore { repo } => explore_panel::run(env, &repo, io),
        Command::Menu { ws } => {
            let Some(ws) = workspace(env, ws) else {
                say(
                    io.err,
                    "overbridge: not inside a workspace. cd into one or pass --ws <name>",
                );

                return Some(1);
            };
            let never = |_: &str| false;
            let snap = System::new(env, &never, &|| None, io.tops)
                .snapshot(&ws, &workspace_scope(env, &ws));

            match serde_json::to_string(&menu(&snap, (io.kept)(&ws), &on_path, io.prs)) {
                Ok(text) => {
                    say(io.out, &text);

                    0
                }
                Err(fault) => {
                    say(io.err, &format!("overbridge: {fault}"));

                    1
                }
            }
        }
        Command::Button { id, repo, ws } => {
            let Some(ws) = workspace(env, ws) else {
                say(
                    io.err,
                    "overbridge: not inside a workspace. cd into one or pass --ws <name>",
                );

                return Some(1);
            };
            let never = |_: &str| false;
            let system = System::new(env, &never, &|| None, io.tops);
            let scope = workspace_scope(env, &ws);
            let found = custom_button_for(&ws, &scope, &system.cache(&ws), &system, (&repo, &id));
            let done = run_button(found, &repo, &id, &Detached);

            say(if done.code == 0 { io.out } else { io.err }, &done.message);

            done.code
        }
        Command::Pane { ws } => {
            let Some(ws) = workspace(env, ws) else {
                say(
                    io.err,
                    "overbridge: not inside a workspace. cd into one or pass --ws <name>",
                );

                return Some(1);
            };

            if !io.terminal {
                say(io.err, "overbridge: overbridge top needs a terminal");

                return Some(1);
            }
            let machine = Machine::new(Parts {
                env,
                ws: ws.clone(),
                scope: None,
                mux: io.mux,
                own: io.own.clone(),
                serve: std::sync::Arc::clone(&io.serve),
                remove: io.remove,
                cleanable: io.cleanable,
                sample: io.sample,
                tops: io.tops,
                panel: None,
            });
            let mut pane = TopPane::new(machine, &ws, false, None);
            let wake_on = io.events.clone().map(|sock| (sock, format!("top:{ws}")));

            if drive(&mut pane, wake_on).is_err() {
                say(io.err, "overbridge: overbridge top needs a terminal");

                return Some(1);
            }

            0
        }
    })
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    fn args(words: &[&str]) -> Vec<String> {
        words.iter().map(|word| (*word).to_owned()).collect()
    }

    #[test]
    fn the_menu_is_what_the_pane_offers() -> Result<(), serde_json::Error> {
        let snap: Snapshot = serde_json::from_str(
            r#"{"ws":"w1","dir":"/w/w1","links":[],"apps":[],"headline":null,"title":null,"usage":null,"ide":null,"editor":"zed","panes":null,"back":null,"cleanup":false,"message":null,
            "custom":[{"repo":"api","id":"check","label":"Run the check","side":"left","run":true,"env":{},"url":null,"text":null,"color":null},
            {"repo":"web","id":"ci","label":"CI","side":"left","run":false,"env":{},"url":"https://ci.test","text":"green","color":null},
            {"repo":"web","id":"age","label":"Age","side":"left","run":false,"env":{},"url":null,"text":"2d","color":null}]}"#,
        )?;

        let got = menu(
            &snap,
            Some("w1 is not finished".to_owned()),
            &|name| name == "zeditor",
            &|_| Vec::new(),
        );

        assert_eq!(
            serde_json::to_value(got)?,
            serde_json::json!({
                "ws": "w1",
                "dir": "/w/w1",
                "editor": {"name": "zed", "argv": ["zeditor"]},
                "kept": "w1 is not finished",
                "buttons": [
                    {"key": "api/check", "label": "api Run the check"},
                    {"key": "web/ci", "label": "web CI: green"},
                ],
            })
        );
        Ok(())
    }

    #[test]
    fn the_menu_keys_open_links_and_toggle_apps_as_the_pane_does() -> Result<(), serde_json::Error>
    {
        let snap: Snapshot = serde_json::from_str(
            r#"{"ws":"w1","dir":"/w/w1","headline":null,"title":null,"usage":null,"ide":null,"editor":"zed","panes":null,"back":null,"cleanup":true,"message":null,"custom":[],
            "links":[{"label":"api#3","url":"https://pr.test/3","status":null,"item":null}],
            "apps":[{"repo":"api","id":"web","label":"Web","status":"stopped","available":true,"port":null,"url":null},
            {"repo":"api","id":"db","label":"DB","status":"running","available":true,"port":5432,"url":null}]}"#,
        )?;

        let got = menu(&snap, None, &|_| false, &|_| Vec::new());

        assert_eq!(
            serde_json::to_value(got.keys)?,
            serde_json::json!([
                {"key": "p", "kind": "open", "url": "https://pr.test/3"},
                {"key": "1", "kind": "start", "repo": "api", "id": "web"},
                {"key": "2", "kind": "stop", "repo": "api", "id": "db"},
            ])
        );
        Ok(())
    }

    #[test]
    fn the_three_commands_are_told_from_their_neighbours() {
        let button = |ws: Option<&str>| Command::Button {
            id: "deploy".to_owned(),
            repo: "api".to_owned(),
            ws: ws.map(str::to_owned),
        };
        let cases = [
            (vec!["top"], Some(Command::Pane { ws: None })),
            (
                vec!["top", "--ws", "w1"],
                Some(Command::Pane {
                    ws: Some("w1".to_owned()),
                }),
            ),
            (
                vec!["top", "--ws=w1"],
                Some(Command::Pane {
                    ws: Some("w1".to_owned()),
                }),
            ),
            (
                vec!["top", "menu", "--ws", "w1"],
                Some(Command::Menu {
                    ws: Some("w1".to_owned()),
                }),
            ),
            (vec!["top", "menu", "--force"], None),
            (vec!["top", "refresh", "--ws", "w1"], None),
            (vec!["top", "press", "b"], None),
            (vec!["top", "sweep"], None),
            (vec!["top", "--force"], None),
            (
                vec!["top", "run", "deploy", "--repo", "api"],
                Some(button(None)),
            ),
            (
                vec!["top", "run", "deploy", "--ws", "w1", "--repo=api"],
                Some(button(Some("w1"))),
            ),
            (vec!["top", "run", "deploy"], Some(Command::Usage)),
            (vec!["top", "run", "--repo", "api"], Some(Command::Usage)),
            (
                vec!["explore", "panel", "api"],
                Some(Command::Explore {
                    repo: "api".to_owned(),
                }),
            ),
            (vec!["explore", "panel"], None),
            (vec!["explore", "shell", "api"], None),
            (vec!["explore"], None),
        ];

        for (words, want) in cases {
            assert_eq!(parse(&args(&words)), want, "{words:?}");
        }
    }
}
