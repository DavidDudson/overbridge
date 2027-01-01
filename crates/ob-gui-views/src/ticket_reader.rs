//! The full-screen ticket reader: where it is, what it draws and how tracker text is made safe to draw.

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

/// A level above a ticket that only the work list knows, such as a GitHub issue's project.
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

    /// Open a link, reading it from the start.
    #[must_use]
    pub fn follow(mut self, target: TicketRef) -> Self {
        self.trail.push(Entry::bare(target));
        self.read = Read::Loading;
        self
    }

    /// The ticket before this one; none when the first is shown, so the reader closes.
    #[must_use]
    pub fn back(mut self) -> Option<Self> {
        self.trail.pop()?;
        self.read = Read::Loading;
        (!self.trail.is_empty()).then_some(self)
    }

    /// Read the shown ticket again.
    #[must_use]
    pub fn again(mut self) -> Self {
        self.read = Read::Loading;
        self
    }

    /// What a read of `target` answered. A reply to a ticket no longer shown is dropped.
    #[must_use]
    pub fn answered(mut self, target: &TicketRef, reply: Result<TicketDoc, String>) -> Self {
        if self.target() == Some(target) {
            self.read = match reply {
                Ok(doc) => Read::Shown(Box::new(doc)),
                Err(why) => Read::Failed(clean(&why)),
            };
        }
        self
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
                format!("{} {} ({})", link.id, link.title, link.status),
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
                doc.parent
                    .as_ref()
                    .is_none_or(|parent| parent.id != above.target.id)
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

    /// The main column: the description, then each comment, as safe markdown blocks of their own.
    #[must_use]
    pub fn body(&self, now_ms: i64) -> Vec<Block> {
        let Read::Shown(doc) = &self.read else {
            return Vec::new();
        };
        let description = match doc.description.trim() {
            "" => "No description.".to_owned(),
            text => safe_markdown(text),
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
            markdown: safe_markdown(&comment.body),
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

fn clean(text: &str) -> String {
    text.chars().filter(|ch| !ch.is_control()).collect()
}

/// A code fence's mark and length, when `line` opens or closes one.
fn fence(line: &str) -> Option<(char, usize, &str)> {
    let rest = line.trim_start_matches(' ');
    if line.len().saturating_sub(rest.len()) > 3 {
        return None;
    }
    let mark = rest.chars().next().filter(|ch| matches!(ch, '`' | '~'))?;
    let info = rest.trim_start_matches(mark);
    let length = rest.len().saturating_sub(info.len());

    (length >= 3 && !(mark == '`' && info.contains('`'))).then_some((mark, length, info))
}

/// One line outside a fence: no raw HTML and no images. Text in a code span is left as written.
fn safe_line(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    let mut escaped = false;

    while let Some(ch) = rest.chars().next() {
        let after = rest.get(ch.len_utf8()..).unwrap_or_default();
        if ch == '`' && !escaped {
            let ticks = rest
                .len()
                .saturating_sub(rest.trim_start_matches('`').len());
            let (open, tail) = rest.split_at(ticks);
            let end = closing(tail, ticks);
            let (code, next) = tail.split_at(end.unwrap_or_default());
            out.push_str(open);
            out.push_str(code);
            rest = next;
            continue;
        }
        match ch {
            '<' if !escaped => out.push_str("\\<"),
            '!' if !escaped && after.starts_with('[') => {}
            _ => out.push(ch),
        }
        escaped = ch == '\\' && !escaped;
        rest = after;
    }
    out
}

/// Where the code span that `ticks` backticks opened ends in `text`, past its closing run.
fn closing(text: &str, ticks: usize) -> Option<usize> {
    let mut from = 0;
    while let Some(found) = text.get(from..)?.find('`') {
        let start = from.saturating_add(found);
        let run = text.get(start..)?;
        let length = run.len().saturating_sub(run.trim_start_matches('`').len());
        from = start.saturating_add(length);
        if length == ticks {
            return Some(from);
        }
    }
    None
}

/// Tracker markdown with nothing that loads or runs: raw HTML shows as text and an image as its link.
#[must_use]
pub fn safe_markdown(text: &str) -> String {
    let mut open: Option<(char, usize)> = None;

    text.lines()
        .map(|line| {
            let line: String = line
                .chars()
                .filter(|ch| !ch.is_control() || *ch == '\t')
                .collect();
            match (open, fence(&line)) {
                (None, Some((mark, length, _))) => {
                    open = Some((mark, length));
                    line
                }
                (Some((mark, length)), Some((other, run, info)))
                    if mark == other && run >= length && info.trim().is_empty() =>
                {
                    open = None;
                    line
                }
                (Some(_), _) => line,
                (None, None) => safe_line(&line),
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use ob_proto::gui::TicketComment;
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    #[rstest]
    #[case::html("<img src=x>", "\\<img src=x>")]
    #[case::already_escaped("\\<b>", "\\<b>")]
    #[case::escaped_backslash("\\\\<b>", "\\\\\\<b>")]
    #[case::image("![a](http://t.test/p.png)", "[a](http://t.test/p.png)")]
    #[case::bang("wow! [x](y)", "wow! [x](y)")]
    #[case::code_span("`<a>` <a>", "`<a>` \\<a>")]
    #[case::double_ticks("`` ` <a> `` <a>", "`` ` <a> `` \\<a>")]
    #[case::unclosed_tick("` <a>", "` \\<a>")]
    #[case::escaped_tick("\\`<a>`", "\\`\\<a>`")]
    #[case::fenced("```\n<a> ![b](c)\n```\n<a>", "```\n<a> ![b](c)\n```\n\\<a>")]
    #[case::shorter_close("~~~~\n~~~\n<a>", "~~~~\n~~~\n<a>")]
    #[case::not_a_fence("``` a`b\n<a>", "``` a`b\n\\<a>")]
    #[case::controls("a\u{1b}[2Jb", "a[2Jb")]
    fn tracker_text_loads_and_runs_nothing(#[case] text: &str, #[case] expected: &str) {
        assert_eq!(safe_markdown(text), expected);
    }

    #[rstest]
    #[case::github("app#7", "/view/ticket?id=7&repo=app")]
    #[case::jira("ENG-1", "/view/ticket?id=ENG-1")]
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
        let reader = TicketReader::on_row(&row());
        let target = reader.target().unwrap().clone();
        reader.answered(&target, Ok(doc()))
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
        let deeper = reader.follow(links[1].clone());
        let out = deeper.back().unwrap();

        assert_eq!(out.target(), first.as_ref());
        assert_eq!(out.back(), None);
    }

    #[test]
    fn a_late_reply_is_dropped_and_earlier_comments_are_counted() {
        let late = TicketRef::of_key("app#9");
        let reader = shown().answered(&late, Err("late".to_owned()));

        let heads: Vec<Option<String>> =
            reader.body(0).into_iter().map(|block| block.head).collect();

        assert_eq!(
            heads[1].as_deref(),
            Some("Comments (2), 1 earlier ones open in the browser")
        );
        assert_eq!(reader.body(0)[2].markdown, "\\<hi>");
    }
}
