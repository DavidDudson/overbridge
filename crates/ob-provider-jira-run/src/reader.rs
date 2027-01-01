//! One ticket read whole for the reader.

use ob_proto::gui::{TicketDoc, TicketLink};
use ob_tickets::{ReadProvider, Run};

use crate::doc;
use crate::ticket::{is_written_key, view};
use crate::work_rows::NO_RESULT;

pub(crate) const READ: ReadProvider = ReadProvider::Program {
    claims: is_written_key,
    read,
};

/// A ticket with its subtasks and the tickets under it.
fn read(key: &str, run: &Run<'_>) -> Result<TicketDoc, String> {
    let said = ask(run, &view(key))?;
    let doc = doc::document(&said).ok_or_else(|| format!("jira: no ticket {key}"))?;
    // jira-cli exits non-zero when nothing matches, and alone it searches one project.
    let jql = format!("project IS NOT EMPTY AND parent = {key}");
    let under = match ask(run, &["issue", "list", "--jql", &jql, "--raw"]) {
        Ok(said) => doc::links(&said),
        Err(why) if why.contains(NO_RESULT) => Vec::new(),
        Err(why) => return Err(why),
    };
    let extra: Vec<TicketLink> = under
        .into_iter()
        .filter(|link| doc.children.iter().all(|held| held.id != link.id))
        .collect();

    Ok(TicketDoc {
        children: doc.children.iter().cloned().chain(extra).collect(),
        ..doc
    })
}

fn ask(run: &Run<'_>, words: &[&str]) -> Result<String, String> {
    let said = run(&[&["jira"], words].concat());

    if said.ok {
        Ok(said.stdout)
    } else {
        Err(format!("jira: {}", said.stderr.trim()))
    }
}

#[cfg(test)]
mod tests {
    use ob_tickets::Said;
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    #[test]
    fn a_ticket_gains_the_tickets_under_it_once() {
        let run = |words: &[&str]| {
            let sub = r#"{"key":"ENG-2","fields":{"summary":"Sub","status":{"name":"Done"}}}"#;
            let stdout = match words.get(2) {
                Some(&"view") => format!(r#"{{"key":"ENG-1","fields":{{"subtasks":[{sub}]}}}}"#),
                _ => format!(
                    r#"[{sub},{{"key":"ENG-3","fields":{{"summary":"Story","status":{{"name":"Done"}}}}}}]"#
                ),
            };

            Said {
                ok: true,
                stdout,
                stderr: String::new(),
            }
        };

        let doc = read("ENG-1", &run).unwrap_or_default();

        let ids: Vec<&str> = doc.children.iter().map(|child| child.id.as_str()).collect();
        assert_eq!(ids, ["ENG-2", "ENG-3"]);
    }

    #[rstest]
    #[case::nothing_under_it("No result found for given query", Ok(0))]
    #[case::search_failed("timeout", Err("jira: timeout".to_owned()))]
    fn only_an_empty_search_means_no_children(
        #[case] stderr: &str,
        #[case] expected: Result<usize, String>,
    ) {
        let run = |words: &[&str]| {
            let viewed = words.get(2) == Some(&"view");
            Said {
                ok: viewed,
                stdout: if viewed {
                    r#"{"key":"ENG-1","fields":{}}"#.to_owned()
                } else {
                    String::new()
                },
                stderr: stderr.to_owned(),
            }
        };

        assert_eq!(read("ENG-1", &run).map(|doc| doc.children.len()), expected);
    }
}
