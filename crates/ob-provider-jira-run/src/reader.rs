//! One ticket read whole for the reader.

use ob_proto::gui::{TicketDoc, TicketLink};
use ob_tickets::{ReadProvider, Run};

use crate::doc;
use crate::ticket::{is_written_key, view};

pub(crate) const READ: ReadProvider = ReadProvider::Program {
    claims: is_written_key,
    read,
};

/// A ticket with its subtasks and the tickets under it.
fn read(key: &str, run: &Run<'_>) -> Result<TicketDoc, String> {
    let said = ask(run, &view(key))?;
    let doc = doc::document(&said).ok_or_else(|| format!("jira: no ticket {key}"))?;
    // jira-cli exits non-zero when nothing matches, so a failed list is no children.
    let under = ask(
        run,
        &[
            "issue",
            "list",
            "--jql",
            &format!("parent = {key}"),
            "--raw",
            "-p",
            key.split_once('-').map_or(key, |(project, _)| project),
        ],
    )
    .map_or_default(|said| doc::links(&said));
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
}
