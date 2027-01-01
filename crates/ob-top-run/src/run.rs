use std::io::Write;

use ob_cli::Env;
use ob_proto::gui::{
    TopEditor, TopKey, TopKeyAction, TopMenu, TopMenuButton, TopMenuPr, TopProject,
};
use ob_top_cmd::{Press, Snapshot, custom_labels, editor_command, ide_or_editor, presses};

use crate::custom_button_for;
use crate::read::{System, Tops, workspace_scope};
use crate::top_run::{Detached, run_button};

/// The command that stands in for one that is not installed.
const ALT_COMMANDS: &[(&str, &str)] = &[("zed", "zeditor")];

/// The menu's open PRs of the linked URLs, or why they were not read.
type Prs<'a> = dyn Fn(&[String]) -> Result<Vec<TopMenuPr>, String> + 'a;

pub struct RunIo<'a> {
    pub tops: Tops<'a>,
    pub kept: &'a dyn Fn(&str) -> Option<String>,
    pub prs: &'a Prs<'a>,
    pub out: &'a mut dyn Write,
    pub err: &'a mut dyn Write,
}

impl std::fmt::Debug for RunIo<'_> {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("RunIo").finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Command {
    Button {
        id: String,
        repo: String,
        ws: Option<String>,
    },
    Menu {
        ws: Option<String>,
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

/// None for another command's words (`top refresh`, `top sweep`).
fn parse(args: &[String]) -> Option<Command> {
    let words: Vec<&str> = args.iter().map(String::as_str).collect();

    match words.as_slice() {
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
    prs: &Prs<'_>,
) -> Result<TopMenu, String> {
    let linked: Vec<String> = snap
        .links
        .iter()
        .filter(|link| link.pr.is_some())
        .map(|link| link.url.clone())
        .collect();

    let top_editor = |cmd: Vec<String>| TopEditor {
        name: cmd
            .first()
            .map_or_default(|program| program.rsplit('/').next().unwrap_or(program).to_owned()),
        argv: resolved(&cmd, installed),
    };
    let editor = editor_command(snap).map(top_editor);
    let projects = snap
        .projects
        .iter()
        .map(|project| TopProject {
            repo: project.repo.clone(),
            dir: project.dir.clone(),
            editor: ide_or_editor(project.ide, project.editor.as_deref()).map(top_editor),
        })
        .collect();

    Ok(TopMenu {
        ws: snap.ws.clone(),
        dir: snap.dir.clone(),
        editor,
        projects,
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
        prs: prs(&linked)?,
    })
}

fn keys(snap: &Snapshot) -> Vec<TopKey> {
    let app = |at: usize| {
        let app = snap.apps.get(at)?;

        Some((app.repo.clone(), app.id.clone()))
    };

    presses(snap)
        .into_iter()
        .filter_map(|(key, press)| {
            let action = match press {
                Press::Open(url) => TopKeyAction::Open { url },
                Press::Start(at) => app(at).map(|(repo, id)| TopKeyAction::Start { repo, id })?,
                Press::Stop(at) => app(at).map(|(repo, id)| TopKeyAction::Stop { repo, id })?,
            };

            Some(TopKey {
                key: key.to_string(),
                action,
            })
        })
        .collect()
}

fn on_path(name: &str) -> bool {
    ob_spawn::find_program(name, std::env::var_os("PATH").unwrap_or_default()).is_some()
}

fn resolved(cmd: &[String], installed: &dyn Fn(&str) -> bool) -> Vec<String> {
    let Some((head, rest)) = cmd.split_first() else {
        return Vec::new();
    };
    let alt = ALT_COMMANDS
        .iter()
        .find(|(name, _)| name == head)
        .map(|(_, alt)| *alt)
        .filter(|alt| !installed(head) && installed(alt));

    alt.map_or_else(
        || cmd.to_vec(),
        |alt| {
            std::iter::once(alt.to_owned())
                .chain(rest.iter().cloned())
                .collect()
        },
    )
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
        Command::Menu { ws } => {
            let Some(ws) = workspace(env, ws) else {
                say(
                    io.err,
                    "overbridge: not inside a workspace. cd into one or pass --ws <name>",
                );

                return Some(1);
            };
            let scope = match workspace_scope(env, &ws) {
                Ok(scope) => scope,
                Err(fault) => {
                    say(io.err, &format!("overbridge: {fault}"));

                    return Some(1);
                }
            };
            let snap = System::new(env, io.tops).snapshot(&ws, &scope);

            let listed = menu(&snap, (io.kept)(&ws), &on_path, io.prs)
                .and_then(|menu| serde_json::to_string(&menu).map_err(|fault| fault.to_string()));

            match listed {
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
            let system = System::new(env, io.tops);
            let scope = match workspace_scope(env, &ws) {
                Ok(scope) => scope,
                Err(fault) => {
                    say(io.err, &format!("overbridge: {fault}"));

                    return Some(1);
                }
            };
            let found = custom_button_for(&ws, &scope, &system.cache(&ws), &system, (&repo, &id));
            let done = run_button(found, &repo, &id, &Detached);

            say(if done.code == 0 { io.out } else { io.err }, &done.message);

            done.code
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
    fn the_menu_names_the_editor_and_the_runnable_buttons() -> Result<(), serde_json::Error> {
        let snap: Snapshot = serde_json::from_str(
            r#"{"ws":"w1","dir":"/w/w1","links":[],"apps":[],"ide":null,"editor":"zed",
            "projects":[{"repo":"api","dir":"/w/w1/api","ide":"vscode","editor":null},{"repo":"web","dir":"/w/w1/web","ide":null,"editor":null}],
            "custom":[{"repo":"api","id":"check","label":"Run the check","side":"left","run":true,"env":{},"url":null,"text":null,"color":null},
            {"repo":"web","id":"ci","label":"CI","side":"left","run":false,"env":{},"url":"https://ci.test","text":"green","color":null},
            {"repo":"web","id":"age","label":"Age","side":"left","run":false,"env":{},"url":null,"text":"2d","color":null}]}"#,
        )?;

        let got = menu(
            &snap,
            Some("w1 is not finished".to_owned()),
            &|name| name == "zeditor",
            &|_| Ok(Vec::new()),
        );

        assert_eq!(
            serde_json::to_value(got.ok())?,
            serde_json::json!({
                "ws": "w1",
                "dir": "/w/w1",
                "editor": {"name": "zed", "argv": ["zeditor"]},
                "projects": [
                    {"repo": "api", "dir": "/w/w1/api", "editor": {"name": "code", "argv": ["code"]}},
                    {"repo": "web", "dir": "/w/w1/web"},
                ],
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
    fn the_menu_keys_open_links_and_toggle_apps() -> Result<(), Box<dyn std::error::Error>> {
        let snap: Snapshot = serde_json::from_str(
            r#"{"ws":"w1","dir":"/w/w1","ide":null,"editor":"zed","custom":[],
            "links":[{"label":"api#3","url":"https://pr.test/3","status":null,"item":null}],
            "apps":[{"repo":"api","id":"web","label":"Web","status":"stopped","available":true,"port":null,"url":null},
            {"repo":"api","id":"db","label":"DB","status":"running","available":true,"port":5432,"url":null}]}"#,
        )?;

        let got = menu(&snap, None, &|_| false, &|_| Ok(Vec::new()))?;
        let unread = menu(&snap, None, &|_| false, &|_| Err("damaged".to_owned()));

        assert_eq!(unread.err(), Some("damaged".to_owned()));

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
    fn zed_gives_way_to_zeditor_only_when_that_alone_is_installed() {
        let only_zeditor = |name: &str| name == "zeditor";
        let both = |_name: &str| true;
        let neither = |_name: &str| false;
        let cmd = args(&["zed", "/w/api"]);

        assert_eq!(resolved(&cmd, &only_zeditor), args(&["zeditor", "/w/api"]));
        assert_eq!(resolved(&cmd, &both), cmd);
        assert_eq!(resolved(&cmd, &neither), cmd);
        assert_eq!(
            resolved(&args(&["code", "."]), &only_zeditor),
            args(&["code", "."])
        );
    }

    #[test]
    fn the_commands_are_told_from_their_neighbours() {
        let button = |ws: Option<&str>| Command::Button {
            id: "deploy".to_owned(),
            repo: "api".to_owned(),
            ws: ws.map(str::to_owned),
        };
        let cases = [
            (
                vec!["top", "menu", "--ws", "w1"],
                Some(Command::Menu {
                    ws: Some("w1".to_owned()),
                }),
            ),
            (vec!["top", "menu", "--force"], None),
            (vec!["top"], None),
            (vec!["top", "--ws", "w1"], None),
            (vec!["top", "refresh", "--ws", "w1"], None),
            (vec!["top", "sweep"], None),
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
        ];

        for (words, want) in cases {
            assert_eq!(parse(&args(&words)), want, "{words:?}");
        }
    }
}
