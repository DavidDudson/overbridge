//! The claude.ai artifact links a workspace's transcripts and written files hold.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{Read as _, Seek as _, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex, PoisonError};

use serde_json::Value;

const HOST: &str = "https://claude.ai/";
const PATHS: [&str; 3] = ["code/artifact/", "public/artifacts/", "artifact/"];
/// Shorter ids are placeholders in prose.
const ID_MIN: usize = 8;

/// A link a transcript holds.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Link {
    pub url: String,
    /// The title the publishing call gave the page.
    pub title: Option<String>,
    /// Epoch ms of the line that held it.
    pub at: f64,
}

/// Every artifact link in `text`, in order.
pub(super) fn urls(text: &str) -> impl Iterator<Item = &str> {
    text.match_indices(HOST).filter_map(|(start, _)| {
        let rest = text.get(start..)?;
        let path = rest.get(HOST.len()..)?;
        let prefix = PATHS.iter().find(|prefix| path.starts_with(**prefix))?;
        let id = path
            .get(prefix.len()..)?
            .chars()
            .take_while(|letter| letter.is_ascii_alphanumeric() || *letter == '-')
            .count();
        let end = HOST.len().saturating_add(prefix.len()).saturating_add(id);

        (id >= ID_MIN).then(|| rest.get(..end)).flatten()
    })
}

/// The link a pasted address is, its query, fragment or trailing slash left off.
pub(super) fn pasted(address: &str) -> Option<&str> {
    let url = urls(address).next()?;
    let rest = address.strip_prefix(url)?;

    (rest.is_empty() || rest.starts_with(['?', '#', '/'])).then_some(url)
}

/// A tool that writes a page, as opposed to one that reads or lists.
fn publishes(tool: &str) -> bool {
    tool == "Artifact"
        || tool
            .strip_prefix("mcp__claude-artifacts__")
            .is_some_and(|verb| {
                ["publish", "create", "edit"]
                    .iter()
                    .any(|start| verb.starts_with(start))
            })
}

/// What was read of one transcript: only what was appended since is read again.
#[derive(Default)]
struct Seen {
    offset: u64,
    /// Publishing calls whose result has not come yet, with the title each gave.
    calls: BTreeMap<String, Option<String>>,
    links: Vec<Link>,
}

impl Seen {
    fn line(&mut self, line: &str) {
        let publish = line.contains("rtifact");
        if !(line.contains(HOST) || publish && line.contains("\"tool_use\"")) {
            return;
        }
        let Ok(entry) = serde_json::from_str::<Value>(line) else {
            return;
        };
        let at = entry
            .get("timestamp")
            .and_then(Value::as_str)
            .and_then(ob_time::parse_utc_ms)
            .and_then(|ms| ms.to_string().parse().ok())
            .unwrap_or(0.0);
        let Some(message) = entry.get("message") else {
            return;
        };
        let spoke = message.get("role").and_then(Value::as_str) == Some("assistant");
        let blocks = message.get("content").and_then(Value::as_array);
        for block in blocks.into_iter().flatten() {
            self.block(block, spoke, at);
        }
    }

    fn block(&mut self, block: &Value, spoke: bool, at: f64) {
        let field = |key: &str| block.get(key).and_then(Value::as_str);
        match field("type") {
            Some("text") if spoke => {
                self.found(field("text").unwrap_or_default(), None, at);
            }
            Some("tool_use") if field("name").is_some_and(publishes) => {
                let input = block.get("input");
                let action = input
                    .and_then(|input| input.get("action"))
                    .and_then(Value::as_str);
                if action.is_some_and(|action| action != "publish") {
                    return;
                }
                let title = input
                    .and_then(|input| input.get("title"))
                    .and_then(Value::as_str);
                self.calls
                    .extend(field("id").map(|id| (id.to_owned(), title.map(str::to_owned))));
            }
            Some("tool_result") => {
                let Some(title) = field("tool_use_id").and_then(|id| self.calls.remove(id)) else {
                    return;
                };
                let result = block.get("content").map(Value::to_string);
                // one publish makes one page; a result may quote others
                let first = urls(result.as_deref().unwrap_or_default()).next();
                self.found(first.unwrap_or_default(), title.as_deref(), at);
            }
            _ => {}
        }
    }

    fn found(&mut self, text: &str, title: Option<&str>, at: f64) {
        for url in urls(text) {
            match self.links.iter_mut().find(|link| link.url == url) {
                Some(link) => {
                    link.at = link.at.max(at);
                    link.title = title.map(str::to_owned).or_else(|| link.title.take());
                }
                None => self.links.push(Link {
                    url: url.to_owned(),
                    title: title.map(str::to_owned),
                    at,
                }),
            }
        }
    }

    /// Reads the whole lines appended since the last read.
    fn read(&mut self, path: &Path) -> std::io::Result<()> {
        let mut file = fs::File::open(path)?;
        let length = file.metadata()?.len();
        if length < self.offset {
            *self = Self::default();
        }
        if length == self.offset {
            return Ok(());
        }
        file.seek(SeekFrom::Start(self.offset))?;
        let mut added = Vec::new();
        file.take(length.saturating_sub(self.offset))
            .read_to_end(&mut added)?;
        let whole = added
            .iter()
            .rposition(|byte| *byte == b'\n')
            .map_or(0, |last| last.saturating_add(1));
        added.truncate(whole);
        for line in String::from_utf8_lossy(&added).split('\n') {
            self.line(line);
        }
        self.offset = self
            .offset
            .saturating_add(u64::try_from(whole).unwrap_or(0));

        Ok(())
    }
}

/// The transcripts directly in `folder`.
fn jsonl(folder: &Path) -> impl Iterator<Item = PathBuf> + use<> {
    entries(folder).filter(|path| path.extension().is_some_and(|ext| ext == "jsonl"))
}

fn entries(folder: &Path) -> impl Iterator<Item = PathBuf> + use<> {
    fs::read_dir(folder)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .map(|entry| entry.path())
}

/// The links of every transcript in `folder`, a Claude project folder, and of its sessions'
/// subagents, the newest first.
pub(super) fn of_transcripts(folder: &Path) -> Vec<Link> {
    static READ: LazyLock<Mutex<BTreeMap<PathBuf, Seen>>> = LazyLock::new(Mutex::default);
    let files: BTreeSet<PathBuf> = jsonl(folder)
        .chain(entries(folder).flat_map(|session| jsonl(&session.join("subagents"))))
        .collect();
    let mut read = READ.lock().unwrap_or_else(PoisonError::into_inner);

    let mut links: Vec<Link> = files
        .into_iter()
        .flat_map(|path| {
            let seen = read.entry(path.clone()).or_default();
            // a transcript that cannot be read keeps what was found in it
            let _unread = seen.read(&path);
            seen.links.clone()
        })
        .collect();
    links.sort_by(|first, second| second.at.total_cmp(&first.at));

    links
}

#[cfg(test)]
mod tests {
    use std::io::Write as _;

    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    #[rstest]
    #[case::code("see https://claude.ai/code/artifact/73f323a1-37eb.", &["https://claude.ai/code/artifact/73f323a1-37eb"])]
    #[case::short_and_public(
        "(https://claude.ai/artifact/abcdefgh) https://claude.ai/public/artifacts/12345678?x=1",
        &["https://claude.ai/artifact/abcdefgh", "https://claude.ai/public/artifacts/12345678"]
    )]
    #[case::placeholder("https://claude.ai/artifact/... https://claude.ai/d/1", &[])]
    #[case::elsewhere("https://claude.ai.evil.test/artifact/abcdefgh", &[])]
    fn only_artifact_links_are_found(#[case] text: &str, #[case] found: &[&str]) {
        assert_eq!(urls(text).collect::<Vec<_>>(), found);
    }

    #[rstest]
    #[case::bare("https://claude.ai/artifact/abcdefgh", true)]
    #[case::shared("https://claude.ai/artifact/abcdefgh?via=share", true)]
    #[case::slash("https://claude.ai/artifact/abcdefgh/", true)]
    #[case::other_id("https://claude.ai/artifact/abcdefgh_x", false)]
    #[case::prose("see https://claude.ai/artifact/abcdefgh", false)]
    fn a_pasted_address_gives_its_link(#[case] address: &str, #[case] taken: bool) {
        let link = taken.then_some("https://claude.ai/artifact/abcdefgh");
        assert_eq!(pasted(address), link);
    }

    #[test]
    fn subagents_are_read_newest_first_and_a_listing_call_publishes_nothing() -> std::io::Result<()>
    {
        let folder = tempfile::tempdir()?;
        let subagents = folder.path().join("s/subagents");
        fs::create_dir_all(&subagents)?;
        let said = |id: &str| serde_json::json!({"type": "text", "text": format!("https://claude.ai/artifact/{id}")});
        let list = serde_json::json!({"type": "tool_use", "id": "t1", "name": "Artifact", "input": {"action": "list"}});
        let listed = serde_json::json!({"type": "tool_result", "tool_use_id": "t1", "content": "https://claude.ai/artifact/listedone"});
        fs::write(
            folder.path().join("s.jsonl"),
            line("assistant", &said("olderone"))
                + &line("assistant", &list)
                + &line("user", &listed),
        )?;
        fs::write(
            subagents.join("a.jsonl"),
            line("assistant", &said("newerone")).replace("00:01.000", "00:02.000"),
        )?;

        let urls: Vec<String> = of_transcripts(folder.path())
            .into_iter()
            .map(|link| link.url)
            .collect();
        assert_eq!(
            urls,
            [
                "https://claude.ai/artifact/newerone",
                "https://claude.ai/artifact/olderone"
            ]
        );

        Ok(())
    }

    fn line(role: &str, block: &Value) -> String {
        serde_json::json!({
            "timestamp": "1970-01-01T00:00:01.000Z",
            "message": {"role": role, "content": [block]},
        })
        .to_string()
            + "\n"
    }

    #[test]
    fn a_transcript_gives_what_was_published_or_said_and_is_read_on_from_where_it_was()
    -> std::io::Result<()> {
        let folder = tempfile::tempdir()?;
        let path = folder.path().join("s.jsonl");
        let mut file = fs::File::create(&path)?;
        let call = serde_json::json!({"type": "tool_use", "id": "t1", "name": "Artifact", "input": {"title": "Pricing"}});
        let read = serde_json::json!({"type": "tool_result", "tool_use_id": "other", "content": "https://claude.ai/artifact/readread"});
        file.write_all(line("assistant", &call).as_bytes())?;
        file.write_all(line("user", &read).as_bytes())?;
        assert_eq!(of_transcripts(folder.path()), []);

        let done = serde_json::json!({"type": "tool_result", "tool_use_id": "t1", "content": "at https://claude.ai/artifact/published"});
        let said =
            serde_json::json!({"type": "text", "text": "https://claude.ai/artifact/mentioned"});
        file.write_all(line("user", &done).as_bytes())?;
        file.write_all(line("assistant", &said).as_bytes())?;
        let link = |url: &str, title: Option<&str>| Link {
            url: format!("https://claude.ai/artifact/{url}"),
            title: title.map(str::to_owned),
            at: 1000.0,
        };
        assert_eq!(
            of_transcripts(folder.path()),
            [link("published", Some("Pricing")), link("mentioned", None)]
        );

        Ok(())
    }
}
