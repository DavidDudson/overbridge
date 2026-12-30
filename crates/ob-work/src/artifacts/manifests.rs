//! Evidence and designs: what a `receipts.json` or a plan page's `plan.json` in a scratch folder names.

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::Value;

use super::scan::{Artifact, Dirs, Kind, id_of, mtime_ms};
use super::text::{strip_control, trim};

/// Files shown as they are; every other file gets a body that names it.
const TEXT: [&str; 2] = ["md", "txt"];

/// A manifest and where its relative paths start.
struct Manifest<'a> {
    ws: &'a str,
    dir: &'a Path,
    path: PathBuf,
    owned: [PathBuf; 2],
}

/// One thing a manifest names.
struct Entry<'a> {
    kind: Kind,
    source: &'static str,
    key: String,
    title: String,
    file: Option<PathBuf>,
    /// Markdown under the title, for what has no text file of its own.
    notes: &'a str,
}

impl Manifest<'_> {
    /// `name` as a real file of this workspace; an agent wrote it, so nothing outside is read.
    fn file(&self, name: Option<&Value>) -> Option<PathBuf> {
        let file = fs::canonicalize(self.dir.join(name?.as_str()?)).ok()?;
        let owned = self
            .owned
            .iter()
            .filter_map(|root| fs::canonicalize(root).ok())
            .any(|root| file.starts_with(root));

        (owned && file.is_file()).then_some(file)
    }

    fn artifact(&self, entry: Entry<'_>) -> Artifact {
        let Entry {
            kind,
            source,
            key,
            title,
            file,
            notes,
        } = entry;
        let text = file.as_deref().is_some_and(|file| {
            file.extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| TEXT.contains(&ext))
        });
        let body = (!text).then(|| {
            let named = file
                .as_deref()
                .map(|file| format!("\n\nFile: `{}`", file.display()));

            format!("# {title}{}{notes}", named.unwrap_or_default())
        });
        let at =
            fs::metadata(file.as_deref().unwrap_or(&self.path)).map_or(0.0, |meta| mtime_ms(&meta));

        Artifact {
            id: id_of(&format!("{} {key}", self.path.display())),
            ws: self.ws.to_owned(),
            kind,
            title,
            at,
            source,
            path: file,
            body,
            problems: Vec::new(),
            url: None,
        }
    }

    fn evidence(&self, receipt: &Value) -> Vec<Artifact> {
        let id = line(receipt.get("id"));
        let name = line(receipt.get("title"));
        let notes = metrics(receipt);
        let sides: Vec<(&str, PathBuf)> = ["before", "after", "chart"]
            .into_iter()
            .filter_map(|side| Some((side, self.file(receipt.get(side))?)))
            .collect();
        let entry = |side: &str, file: Option<PathBuf>| {
            let suffix = if side.is_empty() {
                String::new()
            } else {
                format!(" · {side}")
            };

            self.artifact(Entry {
                kind: Kind::Evidence,
                source: "receipts",
                key: format!("{id} {side}"),
                title: format!("{id} · {name}{suffix}"),
                file,
                notes: &notes,
            })
        };

        if sides.is_empty() {
            return (!notes.is_empty())
                .then(|| entry("", None))
                .into_iter()
                .collect();
        }

        sides
            .into_iter()
            .map(|(side, file)| entry(side, Some(file)))
            .collect()
    }

    fn design(&self, at: usize, design: &Value) -> Artifact {
        let link = design
            .get("url")
            .and_then(Value::as_str)
            .filter(|url| url.starts_with("https://"))
            .map(|url| format!("\n\n[Open the design]({url})"));

        self.artifact(Entry {
            kind: Kind::Design,
            source: "plan page",
            key: format!("design {at}"),
            title: line(design.get("title")),
            file: self.file(design.get("image")),
            notes: &link.unwrap_or_default(),
        })
    }
}

/// A manifest's string as one line.
fn line(value: Option<&Value>) -> String {
    let text = value.and_then(Value::as_str).unwrap_or_default();

    trim(&strip_control(&text.replace('\n', " "))).to_owned()
}

/// A benchmark's runs, as the manifest holds them.
fn metrics(receipt: &Value) -> String {
    let rows: Vec<String> = receipt
        .get("metrics")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|metric| {
            let runs = |side: &str| metric.get(side).map_or_default(Value::to_string);

            format!(
                "| {} ({}) | {} | {} |",
                line(metric.get("name")),
                line(metric.get("unit")),
                runs("before"),
                runs("after")
            )
        })
        .collect();

    if rows.is_empty() {
        String::new()
    } else {
        format!(
            "\n\n| metric | before | after |\n|---|---|---|\n{}",
            rows.join("\n")
        )
    }
}

fn list_in(path: &Path, key: &str) -> Vec<Value> {
    fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .and_then(|mut value| value.get_mut(key)?.as_array_mut().map(std::mem::take))
        .unwrap_or_default()
}

/// The evidence and designs of `ws`.
pub(super) fn scan(dirs: &Dirs<'_>, ws: &str) -> Vec<Artifact> {
    dirs.scratch_dirs(ws)
        .iter()
        .flat_map(|dir| {
            let manifest = |name: &str| Manifest {
                ws,
                dir,
                path: dir.join(name),
                owned: dirs.owned(ws),
            };
            let receipts = manifest("receipts.json");
            // a review's run folder has a `plan.json` too, with no designs
            let plan = manifest("plan.json");
            let evidence = list_in(&receipts.path, "receipts");
            let designs = (0..)
                .zip(list_in(&plan.path, "designs"))
                .map(|(at, design)| plan.design(at, &design));

            evidence
                .iter()
                .flat_map(|receipt| receipts.evidence(receipt))
                .chain(designs)
                .collect::<Vec<_>>()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn a_session_folder_is_watched_before_it_has_a_scratchpad() {
        let root = tempfile::tempdir().unwrap();
        let session = root.path().join(".overbridge/tmp/w1/claude-1/s/9");
        fs::create_dir_all(&session).unwrap();
        let dirs = Dirs {
            root: root.path(),
            claude: None,
            now_ms: 0.0,
        };

        let folders = dirs.folders("w1");

        assert!(folders.contains(&session));
        assert!(folders.contains(&root.path().join(".overbridge/tmp/w1/claude-1/s")));
    }

    #[test]
    fn a_scratchpads_manifests_list_their_files_and_nothing_outside_the_workspace() {
        let root = tempfile::tempdir().unwrap();
        let pad = root
            .path()
            .join(".overbridge/tmp/w1/claude-1/s/9/scratchpad");
        fs::create_dir_all(&pad).unwrap();
        fs::write(root.path().join("secret.txt"), "no").unwrap();
        fs::write(pad.join("after.png"), "png").unwrap();
        fs::write(
            pad.join("receipts.json"),
            r#"{"receipts":[{"id":"A","title":"Panel","before":"../../../../../../../secret.txt","after":"after.png"}]}"#,
        )
        .unwrap();
        fs::write(
            pad.join("plan.json"),
            r#"{"designs":[{"title":"Menu","url":"https://example.test/d"}]}"#,
        )
        .unwrap();
        let dirs = Dirs {
            root: root.path(),
            claude: None,
            now_ms: 0.0,
        };

        let found: Vec<_> = scan(&dirs, "w1")
            .into_iter()
            .map(|artifact| (artifact.kind, artifact.title))
            .collect();

        assert_eq!(
            found,
            [
                (Kind::Evidence, "A · Panel · after".to_owned()),
                (Kind::Design, "Menu".to_owned()),
            ]
        );
    }
}
