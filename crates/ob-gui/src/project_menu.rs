//! What a press of the header's IDE button does, from the read menu.

use ob_proto::gui::{TopMenu, TopProject};

const READING: &str = "Reading\u{2026}";
const NO_REPO: &str = "No repo in this workspace";

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Pick<'a> {
    Open(&'a TopProject),
    Choose(&'a [TopProject]),
    Say(String),
}

pub(crate) fn pick(menu: Option<&Result<TopMenu, String>>) -> Pick<'_> {
    match menu {
        None => Pick::Say(READING.to_owned()),
        Some(Err(why)) => Pick::Say(why.clone()),
        Some(Ok(menu)) => match menu.projects.as_slice() {
            [] => Pick::Say(NO_REPO.to_owned()),
            [only] => Pick::Open(only),
            several => Pick::Choose(several),
        },
    }
}

/// The command that opens the project's folder.
///
/// # Errors
///
/// No IDE is named for the repo.
pub(crate) fn argv(project: &TopProject) -> Result<Vec<String>, String> {
    let editor = project.editor.as_ref().ok_or_else(|| {
        format!(
            "No IDE for {}: set `ide` in config.yml, or IDE_EDITOR",
            project.repo
        )
    })?;

    Ok(editor.argv.iter().chain([&project.dir]).cloned().collect())
}

pub(crate) fn label(project: &TopProject) -> String {
    project.editor.as_ref().map_or_else(
        || format!("Open {}", project.repo),
        |editor| format!("Open {} in {}", project.repo, editor.name),
    )
}

#[cfg(test)]
mod tests {
    use ob_proto::gui::{TopEditor, TopMenu, TopProject};
    use pretty_assertions::assert_eq;

    use super::{Pick, argv, label, pick};

    fn project(repo: &str, editor: Option<&str>) -> TopProject {
        TopProject {
            repo: repo.to_owned(),
            dir: format!("/w/{repo}"),
            editor: editor.map(|name| TopEditor {
                name: name.to_owned(),
                argv: vec![name.to_owned()],
            }),
        }
    }

    fn menu(repos: &[&str]) -> TopMenu {
        TopMenu {
            ws: "w1".to_owned(),
            dir: "/w".to_owned(),
            editor: None,
            projects: repos
                .iter()
                .map(|repo| project(repo, Some("zed")))
                .collect(),
            kept: None,
            buttons: Vec::new(),
            keys: Vec::new(),
            prs: Vec::new(),
        }
    }

    #[test]
    fn a_press_with_nothing_to_open_says_why() {
        for (read, want) in [
            (None, "Reading\u{2026}"),
            (Some(Err("server down".to_owned())), "server down"),
            (Some(Ok(menu(&[]))), "No repo in this workspace"),
        ] {
            assert_eq!(pick(read.as_ref()), Pick::Say(want.to_owned()));
        }
    }

    #[test]
    fn one_repo_opens_at_once_and_several_are_listed() {
        let (one, two) = (Ok(menu(&["api"])), Ok(menu(&["api", "web"])));

        assert_eq!(pick(Some(&one)), Pick::Open(&project("api", Some("zed"))));
        assert!(matches!(pick(Some(&two)), Pick::Choose(listed) if listed.len() == 2));
    }

    #[test]
    fn the_ide_is_given_the_repo_folder() {
        let api = project("api", Some("zed"));

        assert_eq!(argv(&api), Ok(vec!["zed".to_owned(), "/w/api".to_owned()]));
        assert_eq!(label(&api), "Open api in zed");
    }

    #[test]
    fn a_repo_with_no_ide_says_how_to_set_one() {
        assert_eq!(
            argv(&project("api", None)),
            Err("No IDE for api: set `ide` in config.yml, or IDE_EDITOR".to_owned())
        );
    }
}
