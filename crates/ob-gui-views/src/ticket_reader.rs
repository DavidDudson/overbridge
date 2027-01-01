//! The full-screen ticket reader: where it is, what it draws and what of tracker text reaches it.


use ob_gui_api::Token;
use ob_proto::gui::{TicketDoc, TicketLink, WorkRow};
use ob_worklist::age;

use crate::lines::Span;

/// One thing the reader can show.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TicketRef {
    pub id: String,
    /// A registered repo or `owner/name`, empty where the id names the ticket alone.
    pub repo: String,
}

impl TicketRef {
    /// The ticket a work list key names: `repo#12`, `ENG-1` or a project path.
    #[must_use]
    pub fn of_key(key: &str) -> Self {
        let (repo, id) = key.split_once('#').unwrap_or(("", key));
        Self {
            id: id.to_owned(),
            repo: repo.to_owned(),
        }
    }

    #[must_use]
    pub fn path(&self) -> String {
        let encoded = |text: &str| {
            text.chars()
                .map(|ch| match ch {
                    '%' | '&' | '#' | '?' | '+' | ' ' | '=' => format!("%{:02X}", u32::from(ch)),
                    _ => ch.to_string(),
                })
                .collect::<String>()
        };
        let path = format!("/view/ticket?id={}", encoded(&self.id));
        match self.repo.as_str() {
            "" => path,
            repo => format!("{path}&repo={}", encoded(repo)),
        }
    }
}

/// A level above a ticket that only the work list knows, such as an issue's project board.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Above {
    pub label: &'static str,
    pub target: TicketRef,
    pub title: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Entry {
    target: TicketRef,
    above: Vec<Above>,
}

impl Entry {
    const fn bare(target: TicketRef) -> Self {
        Self {
            target,
            above: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Read {
    Loading,
    Shown(Box<TicketDoc>),
    Failed(String),
}

/// The open reader: the tickets walked through, newest last, and what the last one read as.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TicketReader {
    trail: Vec<Entry>,
    read: Read,
    /// Which read is awaited, so that only its reply is taken. The caller numbers reads from 1, never one twice.
    awaiting: u64,
}

impl TicketReader {
    /// The reader on one row of the work list.
    #[must_use]
    pub fn on_row(row: &WorkRow) -> Self {
        let above = [
            ("initiative", &row.initiative, &row.initiative_title),
            ("epic", &row.epic, &row.epic_title),
        ]
        .into_iter()
        .filter_map(|(label, key, title)| {
            let key = key.as_deref().filter(|key| !key.is_empty())?;
            Some(Above {
                label,
                target: TicketRef::of_key(key),
                title: title.clone().unwrap_or_default(),
            })
        })
        .collect();

        Self {
            trail: vec![Entry {
                target: TicketRef {
                    id: row.id.clone(),
                    repo: row.repo.clone(),
                },
                above,
            }],
            read: Read::Loading,
            awaiting: 0,
        }
    }

    #[must_use]
    pub fn target(&self) -> Option<&TicketRef> {
        self.trail.last().map(|entry| &entry.target)
    }

    #[must_use]
    pub const fn read(&self) -> &Read {
        &self.read
    }

    /// The read whose reply `answered` takes.
    #[must_use]
    pub const fn awaiting(&self) -> u64 {
        self.awaiting
    }

    fn reading(mut self, read: u64) -> Self {
        self.read = Read::Loading;
        self.awaiting = read;
        self
    }

    /// Open a link, reading it from the start.
    #[must_use]
    pub fn follow(mut self, target: TicketRef, read: u64) -> Self {
        self.trail.push(Entry::bare(target));
        self.reading(read)
    }

    /// The ticket before this one; none when the first is shown, so the reader closes.
    #[must_use]
    pub fn back(mut self, read: u64) -> Option<Self> {
        self.trail.pop()?;
        (!self.trail.is_empty()).then(|| self.reading(read))
    }

    /// Read the shown ticket, the first time or again.
    #[must_use]
    pub fn again(self, read: u64) -> Self {
        self.reading(read)
    }

    /// What the read numbered `read` answered. A reply to a superseded read is dropped.
    #[must_use]
    pub fn answered(mut self, read: u64, reply: Result<TicketDoc, String>) -> Self {
        if self.awaiting == read {
            self.read = match reply {
                Ok(doc) => Read::Shown(Box::new(doc)),
                Err(why) => Read::Failed(clean(&why)),
            };
        }
        self
    }

    /// What the reader's header names: the shown ticket, else the one being read.
    #[must_use]
    pub fn title(&self) -> String {
        match &self.read {
            Read::Shown(doc) if doc.kind == "Draft" => {
                clean(&format!("{} · {}", doc.kind, doc.title))
            }
            Read::Shown(doc) => clean(&format!("{} · {} · {}", doc.id, doc.kind, doc.title)),
            Read::Loading | Read::Failed(_) => {
                self.target().map_or_default(|target| clean(&target.id))
            }
        }
    }

    /// The side column of the shown ticket.
    #[must_use]
    pub fn facts(&self) -> Vec<FactLine> {
        let (Some(entry), Read::Shown(doc)) = (self.trail.last(), &self.read) else {
            return Vec::new();
        };
        let pair = |name: &str, value: &str| FactLine::new(format!("{name}: {value}"), Token::Ink);
        let head = |text: &str| FactLine::new(text, Token::InkMuted);
        let linked = |link: &TicketLink| FactLine {
            span: Span::new(
                match link.status.as_str() {
                    // a draft has neither a number nor a state
                    "" => link.title.clone(),
                    status => format!("{} {} ({status})", link.id, link.title),
                },
                if link.id.is_empty() {
                    Token::Ink
                } else {
                    Token::Focus
                },
            ),
            open: (!link.id.is_empty()).then(|| TicketRef {
                id: link.id.clone(),
                repo: link.repo.clone(),
            }),
        };
        let assignees = match doc.assignees.as_slice() {
            [] => "nobody".to_owned(),
            all => all.join(", "),
        };
        let above = entry
            .above
            .iter()
            .filter(|above| {
                // a row names its repo as registered, and the document as `owner/name`
                let is_parent = |parent: &TicketLink| {
                    let TicketRef { id, repo } = &above.target;
                    parent.id == *id
                        && (parent.repo == *repo
                            || (*repo == entry.target.repo && parent.repo == doc.repo))
                };
                !doc.parent.as_ref().is_some_and(is_parent)
            })
            .map(|above| FactLine {
                span: Span::new(
                    format!("{}: {} {}", above.label, above.target.id, above.title),
                    Token::Focus,
                ),
                open: Some(above.target.clone()),
            });
        let parent = doc
            .parent
            .iter()
            .flat_map(|parent| [head("Parent"), linked(parent)]);
        let children = (!doc.children.is_empty())
            .then(|| head("Children"))
            .into_iter()
            .chain(doc.children.iter().map(linked));

        [pair("status", &doc.status), pair("assignee", &assignees)]
            .into_iter()
            .chain(
                doc.fields
                    .iter()
                    .map(|field| pair(&field.name, &field.value)),
            )
            .chain(above)
            .chain(parent)
            .chain(children)
            .collect()
    }

    /// The main column: the description, then each comment, as markdown blocks of their own.
    /// The text is untrusted: the renderer must parse no raw HTML and load no image.
    #[must_use]
    pub fn body(&self, now_ms: i64) -> Vec<Block> {
        let Read::Shown(doc) = &self.read else {
            return Vec::new();
        };
        // trimmed only to find an empty one: a leading indent is a code block
        let description = match doc.description.trim() {
            "" => "No description.".to_owned(),
            _ => clean(&doc.description),
        };
        let shown = u64::try_from(doc.comments.len()).unwrap_or(u64::MAX);
        let earlier = doc.comment_count.saturating_sub(shown);
        let heading = match (doc.comment_count, earlier) {
            (0, _) => "No comments.".to_owned(),
            (count, 0) => format!("Comments ({count})"),
            (count, earlier) => {
                format!("Comments ({count}), {earlier} earlier ones open in the browser")
            }
        };
        let comments = doc.comments.iter().map(|comment| Block {
            head: Some(clean(&format!(
                "{} · {}",
                comment.author,
                age(&comment.at, now_ms)
            ))),
            markdown: clean(&comment.body),
        });

        [
            Block {
                head: None,
                markdown: description,
            },
            Block {
                head: Some(heading),
                markdown: String::new(),
            },
        ]
        .into_iter()
        .chain(comments)
        .collect()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FactLine {
    pub span: Span,
    pub open: Option<TicketRef>,
}

impl FactLine {
    fn new(text: impl AsRef<str>, token: Token) -> Self {
        Self {
            span: Span::new(text.as_ref(), token),
            open: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Block {
    pub head: Option<String>,
    pub markdown: String,
}

/// Tracker text without control characters, its line breaks and tabs kept.
fn clean(text: &str) -> String {
    text.chars()
        .filter(|ch| !ch.is_control() || matches!(ch, '\n' | '\t'))
        .collect()
}

#[cfg(test)]
mod tests {
    use ob_proto::gui::TicketComment;
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    #[test]
    fn tracker_text_keeps_its_lines_and_drops_control_characters() {
        assert_eq!(clean("a\u{1b}[2J\r\n\tb"), "a[2J\n\tb");
    }

    #[rstest]
    #[case::numbered("app#7", "/view/ticket?id=7&repo=app")]
    #[case::keyed("ENG-1", "/view/ticket?id=ENG-1")]
    #[case::project("/orgs/acme/projects/2", "/view/ticket?id=/orgs/acme/projects/2")]
    #[case::odd("a b&c#1", "/view/ticket?id=1&repo=a%20b%26c")]
    fn a_key_names_its_read(#[case] key: &str, #[case] path: &str) {
        assert_eq!(TicketRef::of_key(key).path(), path);
    }

    fn row() -> WorkRow {
        serde_json::from_value(serde_json::json!({
            "repo": "app", "id": "7", "title": "Reader", "url": "", "status": "ready",
            "labels": [], "blockedBy": [], "updatedAt": "",
            "epic": "app#3", "initiative": "/orgs/acme/projects/2", "initiativeTitle": "Roadmap"
        }))
        .unwrap()
    }

    fn doc() -> TicketDoc {
        TicketDoc {
            repo: "acme/app".to_owned(),
            status: "OPEN".to_owned(),
            comment_count: 2,
            comments: vec![TicketComment {
                author: "ada".to_owned(),
                at: String::new(),
                body: "<hi>".to_owned(),
            }],
            parent: Some(TicketLink {
                id: "3".to_owned(),
                repo: "acme/app".to_owned(),
                title: "Epic".to_owned(),
                status: "OPEN".to_owned(),
            }),
            ..TicketDoc::default()
        }
    }

    fn shown() -> TicketReader {
        TicketReader::on_row(&row()).again(1).answered(1, Ok(doc()))
    }

    #[test]
    fn links_open_and_back_walks_out() {
        let reader = shown();
        let links: Vec<TicketRef> = reader
            .facts()
            .into_iter()
            .filter_map(|line| line.open)
            .collect();

        // The epic is the parent, so only the project is added from the row.
        assert_eq!(links.len(), 2);
        assert_eq!(links[0].id, "/orgs/acme/projects/2");

        let first = reader.target().cloned();
        let deeper = reader.follow(links[1].clone(), 2);
        let out = deeper.back(3).unwrap();

        assert_eq!(out.target(), first.as_ref());
        assert_eq!(out.back(4), None);
    }

    #[test]
    fn an_epic_in_another_repo_of_the_same_number_keeps_its_link() {
        let elsewhere = TicketDoc {
            parent: Some(TicketLink {
                id: "3".to_owned(),
                repo: "acme/lib".to_owned(),
                title: "Other".to_owned(),
                status: "OPEN".to_owned(),
            }),
            ..doc()
        };
        let reader = TicketReader::on_row(&row()).again(1);
        let facts = reader.answered(1, Ok(elsewhere)).facts();

        assert!(
            facts
                .iter()
                .any(|line| line.open == Some(TicketRef::of_key("app#3")))
        );
    }

    #[test]
    fn a_late_reply_is_dropped_and_earlier_comments_are_counted() {
        let reader = shown();
        let reader = reader.again(2);
        // the refresh answers first, then the read it replaced
        let reader = reader
            .answered(2, Ok(doc()))
            .answered(1, Err("late".to_owned()));

        let heads: Vec<Option<String>> =
            reader.body(0).into_iter().map(|block| block.head).collect();

        assert_eq!(
            heads[1].as_deref(),
            Some("Comments (2), 1 earlier ones open in the browser")
        );
        assert_eq!(reader.body(0)[2].markdown, "<hi>");
    }
}
