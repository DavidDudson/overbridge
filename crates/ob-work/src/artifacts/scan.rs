//! What a workspace wrote for the user besides code: plans, handoffs, review reports, PR bodies, check
//! results, scratch notes.
//!
//! A scan finds files the agent already writes (plan mode's folder, the handoff folder, the workspace's
//! `TMPDIR`), storing nothing. Content with no file of its own is registered into `<meta>/artifacts/<ws>/`.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use ob_proto::check_output::{self, CheckOutput};
use ob_proto::gui::ArtifactProblem;
use serde_json::Value;
use sha1::{Digest as _, Sha1};

use super::links;
use super::manifests;
use super::review::Report;
use super::text::{after_marks, prefix16, strip_control, trim};

/// The orchestrator's own artifacts.
pub(super) const ORCHESTRATOR: &str = "@root";
/// How many recent check runs show as artifacts.
const CHECK_LIMIT: usize = 10;
/// How far back a check run counts.
const CHECK_WINDOW_MS: f64 = 7.0 * 24.0 * 3600.0 * 1000.0;
/// Plan mode's folder under the folder the agent starts in.
const PLANS_DIR: &str = ".overbridge-plans";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Plan,
    TestPlan,
    Handoff,
    Review,
    PrBody,
    Check,
    Scratch,
    Evidence,
    Design,
    Link,
}

impl Kind {
    /// In listing order.
    pub(super) const ALL: [Self; 10] = [
        Self::Plan,
        Self::TestPlan,
        Self::Handoff,
        Self::Review,
        Self::PrBody,
        Self::Check,
        Self::Scratch,
        Self::Evidence,
        Self::Design,
        Self::Link,
    ];
    /// The kinds `artifacts add` may register.
    pub(super) const REGISTERABLE: [Self; 5] = [
        Self::PrBody,
        Self::TestPlan,
        Self::Plan,
        Self::Scratch,
        Self::Link,
    ];

    pub(super) const fn name(self) -> &'static str {
        match self {
            Self::Plan => "plan",
            Self::TestPlan => "test-plan",
            Self::Handoff => "handoff",
            Self::Review => "review",
            Self::PrBody => "pr-body",
            Self::Check => "check",
            Self::Scratch => "scratch",
            Self::Evidence => "evidence",
            Self::Design => "design",
            Self::Link => "link",
        }
    }

    pub(super) fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.name() == name)
    }
}

#[derive(Debug, Clone)]
pub(super) struct Artifact {
    pub id: String,
    pub ws: String,
    pub kind: Kind,
    pub title: String,
    /// Epoch ms of the file's last write, or of the check run's end.
    pub at: f64,
    pub source: &'static str,
    pub path: Option<PathBuf>,
    pub body: Option<String>,
    /// The places a failed check named.
    pub problems: Vec<ArtifactProblem>,
    /// The claude.ai page a link opens.
    pub url: Option<String>,
}

/// Where a scan looks.
pub(super) struct Dirs<'a> {
    pub root: &'a Path,
    /// The agent's home for transcripts: `CLAUDE_CONFIG_DIR`, else `~/.claude`.
    pub claude: Option<PathBuf>,
    pub now_ms: f64,
}

fn children(dir: &Path) -> Vec<PathBuf> {
    entries(dir)
        .into_iter()
        .map(|name| dir.join(name))
        .filter(|path| path.is_dir())
        .collect()
}

impl Dirs<'_> {
    fn meta(&self) -> PathBuf {
        self.root.join(".overbridge")
    }

    fn registered(&self, ws: &str) -> PathBuf {
        self.meta().join("artifacts").join(ws)
    }

    fn tmp(&self, ws: &str) -> PathBuf {
        self.meta().join("tmp").join(ws)
    }

    fn handoffs(&self, ws: &str) -> PathBuf {
        self.root.join(ws).join(".overbridge").join("handoffs")
    }

    /// The folders a skill writes `receipts.json` and `plan.json` in: the workspace's `TMPDIR`, its
    /// folders, and the agent's scratchpads under it (`claude-<uid>/s/<session>/scratchpad`).
    pub(super) fn scratch_dirs(&self, ws: &str) -> Vec<PathBuf> {
        let tmp = self.tmp(ws);
        let runs = children(&tmp);
        let pads: Vec<PathBuf> = self
            .session_dirs(ws)
            .into_iter()
            .map(|session| session.join("scratchpad"))
            .filter(|path| path.is_dir())
            .collect();

        std::iter::once(tmp).chain(runs).chain(pads).collect()
    }

    /// The Claude project folders holding the transcripts of agents started in `ws`.
    fn transcript_folders(&self, ws: &str) -> Vec<PathBuf> {
        let Some(base) = &self.claude else {
            return Vec::new();
        };
        let started = self
            .plan_dirs(ws)
            .into_iter()
            .filter_map(|plans| plans.parent().map(Path::to_path_buf));
        let home = (ws != ORCHESTRATOR).then(|| self.root.join(ws));
        let folders: BTreeSet<PathBuf> = started
            .chain(home)
            .map(|dir| {
                let name = ob_fs::claude_project_folder(&dir.to_string_lossy());
                base.join("projects").join(name)
            })
            .collect();

        folders.into_iter().collect()
    }

    /// Each run's `s` folder and the session folders in it, where a later scratchpad appears.
    fn session_dirs(&self, ws: &str) -> Vec<PathBuf> {
        children(&self.tmp(ws))
            .into_iter()
            .map(|run| run.join("s"))
            .filter(|path| path.is_dir())
            .flat_map(|all| std::iter::once(all.clone()).chain(children(&all)))
            .collect()
    }

    /// The folders a manifest's files may sit in: the workspace's and its scratch folder.
    pub(super) fn owned(&self, ws: &str) -> [PathBuf; 2] {
        [self.root.join(ws), self.tmp(ws)]
    }

    /// Every folder a scan of `ws` reads, existing or not.
    pub(super) fn folders(&self, ws: &str) -> Vec<PathBuf> {
        let mut dirs = vec![self.handoffs(ws), self.registered(ws)];
        dirs.extend(self.plan_dirs(ws));
        dirs.extend(self.scratch_dirs(ws));
        dirs.extend(self.session_dirs(ws));
        dirs.extend(self.transcript_folders(ws));
        // a review report's outcomes are read from here
        dirs.push(self.meta().join("findings"));

        dirs
    }

    fn state(&self) -> Option<Value> {
        let text = fs::read_to_string(self.meta().join("state.json")).ok()?;

        serde_json::from_str(&text).ok()
    }

    fn has_transcript(&self, folder: &Path) -> bool {
        let Some(base) = &self.claude else {
            return false;
        };
        let name = ob_fs::claude_project_folder(&folder.to_string_lossy());

        fs::read_dir(base.join("projects").join(name)).is_ok_and(|mut found| {
            found.any(|entry| {
                entry.is_ok_and(|file| file.file_name().to_string_lossy().ends_with(".jsonl"))
            })
        })
    }

    /// Folders holding plan-mode plans for `ws`.
    fn plan_dirs(&self, ws: &str) -> Vec<PathBuf> {
        if ws == ORCHESTRATOR {
            return vec![self.meta().join("orchestration").join("plans")];
        }
        let record = self
            .state()
            .and_then(|state| state.get("workspaces")?.get(ws).cloned());
        let repos: Vec<String> = record
            .as_ref()
            .and_then(|found| found.get("repos")?.as_object())
            .map_or_default(|map| map.keys().cloned().collect());
        let home = self.root.join(ws);
        let start = repos.first().map_or_else(
            || home.clone(),
            |first| {
                let repo = home.join(first);
                if !self.has_transcript(&repo) && self.has_transcript(&home) {
                    home.clone()
                } else {
                    repo
                }
            },
        );
        let mut dirs = vec![start.join(PLANS_DIR)];

        for repo in &repos {
            let dir = home.join(repo).join(PLANS_DIR);
            if !dirs.contains(&dir) {
                dirs.push(dir);
            }
        }

        dirs
    }

    /// Every live workspace in state, after the orchestrator.
    pub(super) fn workspaces(&self) -> Vec<String> {
        let live = self
            .state()
            .and_then(|state| state.get("workspaces")?.as_object().cloned())
            .map_or_default(|map| {
                map.into_iter()
                    .filter(|(_, record)| record.get("iceboxed").is_none())
                    .map(|(name, _)| name)
                    .collect::<Vec<_>>()
            });

        std::iter::once(ORCHESTRATOR.to_owned())
            .chain(live)
            .collect()
    }

    /// `ws`'s check records of the last week, as the history store reads them.
    fn checks(&self, ws: &str) -> Vec<Value> {
        let safe: String = ws
            .chars()
            .map(|letter| {
                if letter.is_ascii_alphanumeric() || matches!(letter, '_' | '@' | '.' | '-') {
                    letter
                } else {
                    '_'
                }
            })
            .collect();
        let Ok(text) =
            fs::read_to_string(self.meta().join("history").join(format!("{safe}.jsonl")))
        else {
            return Vec::new();
        };
        let since = self.now_ms - CHECK_WINDOW_MS;

        text.split('\n')
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .filter(|record| record.get("kind").and_then(Value::as_str) == Some("check"))
            .filter(|record| {
                record
                    .get("at")
                    .and_then(Value::as_f64)
                    .is_some_and(|at| at >= since)
            })
            .collect()
    }
}

pub(super) fn id_of(key: &str) -> String {
    let digest = Sha1::digest(key.as_bytes());

    ob_fs::hex(digest.iter().take(4))
}

/// The first heading, else the first non-blank line (cut to 80 columns), else `fallback`.
pub(super) fn title_of(contents: &str, fallback: &str) -> String {
    let lines: Vec<String> = contents
        .split('\n')
        .map(|line| trim(&strip_control(line)).to_owned())
        .filter(|line| !line.is_empty())
        .collect();
    let is_heading = |line: &str| after_marks(line).is_some_and(|body| !body.is_empty());
    let chosen = lines
        .iter()
        .find(|line| is_heading(line))
        .or_else(|| {
            lines
                .iter()
                .find(|line| !line.starts_with("```") && line.as_str() != "---")
        })
        .cloned()
        .unwrap_or_default();
    let unmarked = after_marks(&chosen).map_or_else(|| chosen.clone(), str::to_owned);
    let plain: String = unmarked
        .chars()
        .filter(|letter| !matches!(letter, '*' | '_' | '`'))
        .collect();

    prefix16(if plain.is_empty() { fallback } else { &plain }, 80).to_owned()
}

/// A scratch file's kind from its name: a test plan, a handoff, a PR body, else scratch.
fn kind_of_name(name: &str) -> Kind {
    let lower = name.to_lowercase();
    let separated = |first: &str, seconds: &[&str]| {
        lower.match_indices(first).any(|(at, _)| {
            let rest = lower
                .get(at.saturating_add(first.len())..)
                .unwrap_or_default();
            let rest = rest.strip_prefix(['-', '_', ' ']).unwrap_or(rest);
            seconds.iter().any(|second| rest.starts_with(second))
        })
    };

    if separated("test", &["plan"]) {
        Kind::TestPlan
    } else if lower.contains("handoff") {
        Kind::Handoff
    } else if separated("pr", &["body", "description"]) {
        Kind::PrBody
    } else {
        Kind::Scratch
    }
}

/// The kind a registered file's name carries (`<ms>~<kind>-<slug>.md`); the longest kind name first so `test-plan` beats `plan`.
fn kind_of_registered(file: &str) -> Kind {
    let digits = file.chars().take_while(char::is_ascii_digit).count();
    let rest = match file.get(digits..).and_then(|after| after.strip_prefix('~')) {
        Some(after) if digits > 0 => after,
        _ => file,
    };
    let mut kinds = Kind::ALL;
    kinds.sort_by_key(|kind| std::cmp::Reverse(kind.name().len()));

    kinds
        .into_iter()
        .find(|kind| rest.starts_with(&format!("{}-", kind.name())))
        .unwrap_or(Kind::Scratch)
}

pub(super) fn mtime_ms(meta: &fs::Metadata) -> f64 {
    meta.modified()
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map_or(0.0, |span| {
            // seconds fit a u32 until 2106
            f64::from(u32::try_from(span.as_secs()).unwrap_or(u32::MAX))
                .mul_add(1e3, f64::from(span.subsec_nanos()) / 1e6)
        })
}

fn entries(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir).map_or_default(|found| {
        found
            .filter_map(Result::ok)
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect()
    });
    names.sort();

    names
}

fn files_in(
    ws: &str,
    dir: &Path,
    kind: &dyn Fn(&str) -> Kind,
    source: &'static str,
) -> Vec<Artifact> {
    entries(dir)
        .into_iter()
        .filter(|name| {
            matches!(
                Path::new(name).extension().and_then(|ext| ext.to_str()),
                Some("md" | "txt")
            )
        })
        .filter_map(|name| {
            let path = dir.join(&name);
            let meta = fs::metadata(&path).ok().filter(fs::Metadata::is_file)?;
            let contents = fs::read_to_string(&path).unwrap_or_default();

            Some(Artifact {
                id: id_of(&path.to_string_lossy()),
                ws: ws.to_owned(),
                kind: kind(&name),
                title: title_of(&contents, &name),
                at: mtime_ms(&meta),
                source,
                path: Some(path),
                body: None,
                problems: Vec::new(),
                url: None,
            })
        })
        .collect()
}

/// A link artifact: one page, shown once however often it was written down.
fn link(ws: &str, url: &str, title: Option<&str>, at: f64, source: &'static str) -> Artifact {
    let short: String = url
        .rsplit('/')
        .next()
        .unwrap_or_default()
        .chars()
        .take(8)
        .collect();
    let title = title.map(|title| trim(&strip_control(title)).to_owned());

    Artifact {
        id: id_of(url),
        ws: ws.to_owned(),
        kind: Kind::Link,
        title: title
            .filter(|title| !title.is_empty())
            .unwrap_or_else(|| format!("Claude artifact {short}")),
        at,
        source,
        path: None,
        body: Some(url.to_owned()),
        problems: Vec::new(),
        url: Some(url.to_owned()),
    }
}

/// Takes the registered links out of `files` and adds those found in the written files and the
/// transcripts: each page once, a pasted link before a written one, before a transcript's.
fn linked(dirs: &Dirs<'_>, ws: &str, files: Vec<Artifact>) -> Vec<Artifact> {
    let (pasted, mut files): (Vec<_>, Vec<_>) =
        files.into_iter().partition(|file| file.kind == Kind::Link);
    let pasted = pasted.into_iter().rev().filter_map(|file| {
        let text = artifact_text(dirs, &file);
        let url = links::urls(&text).next()?;
        // the heading a title was given as, else the file's first line, which is the address
        let title = (!file.title.contains("https://")).then_some(file.title.as_str());
        Some(link(ws, url, title, file.at, "pasted"))
    });
    let written: Vec<Artifact> = files
        .iter()
        .rev()
        .filter(|file| file.path.is_some())
        .flat_map(|file| {
            let text = artifact_text(dirs, file);
            links::urls(&text)
                .map(|url| link(ws, url, None, file.at, file.source))
                .collect::<Vec<_>>()
        })
        .collect();
    let said: Vec<links::Link> = dirs
        .transcript_folders(ws)
        .iter()
        .flat_map(|folder| links::of_transcripts(folder))
        .collect();
    let spoken = |found: &links::Link| {
        link(
            ws,
            &found.url,
            found.title.as_deref(),
            found.at,
            "transcript",
        )
    };
    let titled = said.iter().filter(|found| found.title.is_some());
    let mut seen = BTreeSet::new();
    let found: Vec<Artifact> = pasted
        .chain(titled.map(spoken))
        .chain(written)
        .chain(said.iter().map(spoken))
        .filter(|one| seen.insert(one.id.clone()))
        .collect();
    files.extend(found);

    files
}

fn json_string(value: Option<&Value>) -> String {
    match value {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Number(count)) => js_number(count.as_f64().unwrap_or(0.0)),
        _ => String::new(),
    }
}

/// A number as JavaScript prints it: whole values with no fraction.
pub(super) fn js_number(value: f64) -> String {
    if value.fract() == 0.0 && value.abs() < 1e21 {
        format!("{value:.0}")
    } else {
        value.to_string()
    }
}

fn parse_aggregate(raw: &str) -> Option<Value> {
    let value: Value = serde_json::from_str(raw).ok()?;

    value.get("findings")?.as_array()?;
    Some(value)
}

/// How many findings an aggregate holds.
fn finding_count(aggregate: &Value) -> usize {
    aggregate
        .get("findings")
        .and_then(Value::as_array)
        .map_or(0, |found| {
            found.iter().filter(|one| one.is_object()).count()
        })
}

/// When a file was last written; none for a missing one.
fn written(path: &Path) -> Option<f64> {
    fs::metadata(path)
        .map(|meta| mtime_ms(&meta))
        .ok()
        .filter(|at| *at != 0.0)
}

/// `decisions` is the findings store, so a report that gains an outcome is newer and read again.
fn review_in(ws: &str, dir: &Path, decisions: &Path) -> Option<Artifact> {
    let path = dir.join("aggregate.json");
    let at = written(&path)?.max(written(decisions).unwrap_or(0.0));
    let found = parse_aggregate(&fs::read_to_string(&path).unwrap_or_default())
        .map(|aggregate| finding_count(&aggregate));
    let count = found.map_or_else(String::new, |count| {
        format!(" · {count} finding{}", if count == 1 { "" } else { "s" })
    });

    Some(Artifact {
        id: id_of(&path.to_string_lossy()),
        ws: ws.to_owned(),
        kind: Kind::Review,
        title: format!("mob-review report{count}"),
        at,
        source: "mob-review",
        path: Some(path),
        body: None,
        problems: Vec::new(),
        url: None,
    })
}

/// `Number.prototype.toFixed(1)` of `milliseconds / 1000`, rounding a tie up as JavaScript does.
fn seconds(milliseconds: f64) -> String {
    let tenths = ((milliseconds + 50.0) / 100.0).floor();

    format!("{}.{}", (tenths / 10.0).floor(), tenths.rem_euclid(10.0))
}

/// `Date.prototype.toISOString` of an epoch in milliseconds; empty for a time no date can print.
fn iso(milliseconds: f64) -> String {
    let whole = format!("{:.0}", milliseconds.floor()).parse().unwrap_or(0);

    ob_time::iso_ms(whole).unwrap_or_default()
}

fn render_check(record: &Value) -> String {
    let text = |key: &str| json_string(record.get(key));
    let number = |key: &str| record.get(key).and_then(Value::as_f64).unwrap_or(0.0);
    let command = text("command");
    let status = if record.get("killed").and_then(Value::as_bool) == Some(true) {
        "stopped".to_owned()
    } else if number("exit") == 0.0 {
        "passed".to_owned()
    } else {
        format!("failed (exit {})", js_number(number("exit")))
    };
    let full = record
        .get("full")
        .and_then(Value::as_str)
        .unwrap_or(&command)
        .to_owned();

    [
        format!("# {command} · {status}"),
        String::new(),
        format!("- repo: {}", text("repo")),
        format!("- command: `{full}`"),
        format!(
            "- ran: {}s, queued {}s",
            seconds(number("runMs")),
            seconds(number("queuedMs"))
        ),
        format!("- ended: {}", iso(number("at"))),
    ]
    .join("\n")
}

/// What the run of `record` kept, when it failed.
fn output_of(meta: &Path, ws: &str, record: &Value) -> Option<CheckOutput> {
    let at = record.get("at").and_then(Value::as_u64)?;
    record
        .get("exit")
        .and_then(Value::as_i64)
        .filter(|exit| *exit != 0)?;
    let text = fs::read_to_string(check_output::file(meta, ws, at)).ok()?;

    serde_json::from_str(&text).ok()
}

/// The last lines as a fenced block; a fence of their own cannot close it.
fn last_output(lines: &[String]) -> String {
    if lines.is_empty() {
        return String::new();
    }
    let text = lines.join("\n").replace("````", "'''");

    format!("\n\n## Last output\n\n````text\n{text}\n````")
}

fn problems_of(output: CheckOutput) -> Vec<ArtifactProblem> {
    let repo = output.repo;

    output
        .problems
        .into_iter()
        .map(|problem| ArtifactProblem {
            repo: repo.clone(),
            path: problem.path,
            line: problem.line,
            message: problem.message,
        })
        .collect()
}

fn checks_of(dirs: &Dirs<'_>, ws: &str) -> Vec<Artifact> {
    let mut records = dirs.checks(ws);
    let at = |record: &Value| record.get("at").and_then(Value::as_f64).unwrap_or(0.0);
    records.sort_by(|left, right| at(right).total_cmp(&at(left)));

    records
        .iter()
        .take(CHECK_LIMIT)
        .map(|record| {
            let output = output_of(&dirs.meta(), ws, record);
            let body = output.as_ref().map_or_else(
                || render_check(record),
                |output| format!("{}{}", render_check(record), last_output(&output.lines)),
            );
            let command = json_string(record.get("command"));
            let full = record
                .get("full")
                .and_then(Value::as_str)
                .map_or_else(|| command.clone(), str::to_owned);
            let key = format!("{} {full}", json_string(record.get("repo")));

            Artifact {
                id: format!(
                    "check-{}-{}",
                    js_number(at(record)),
                    id_of(&key).chars().take(4).collect::<String>()
                ),
                ws: ws.to_owned(),
                kind: Kind::Check,
                title: title_of(&body, &command),
                at: at(record),
                source: "check",
                path: None,
                body: Some(body),
                problems: output.map_or_else(Vec::new, problems_of),
                url: None,
            }
        })
        .collect()
}

fn newest_first(list: &mut [Artifact]) {
    list.sort_by(|left, right| right.at.total_cmp(&left.at));
}

/// Every artifact of `ws`, newest first.
pub(super) fn scan_workspace(dirs: &Dirs<'_>, ws: &str) -> Vec<Artifact> {
    let tmp = dirs.tmp(ws);
    let decisions = crate::review::decisions_file(&dirs.meta(), ws);
    let reviews = entries(&tmp)
        .into_iter()
        .filter(|name| tmp.join(name).join("plan.json").exists())
        .filter_map(|name| review_in(ws, &tmp.join(name), &decisions));
    let mut all: Vec<Artifact> = Vec::new();

    all.extend(files_in(
        ws,
        &dirs.handoffs(ws),
        &|_| Kind::Handoff,
        "handoff",
    ));
    for dir in dirs.plan_dirs(ws) {
        all.extend(files_in(ws, &dir, &|_| Kind::Plan, "plan mode"));
    }
    all.extend(files_in(
        ws,
        &dirs.registered(ws),
        &kind_of_registered,
        "registered",
    ));
    all.extend(files_in(ws, &tmp, &kind_of_name, "tmp"));
    all.extend(reviews);
    all.extend(manifests::scan(dirs, ws));
    all.extend(checks_of(dirs, ws));
    let mut all = linked(dirs, ws, all);
    newest_first(&mut all);

    all
}

/// Artifacts of `ws`, or of every workspace when it is none; newest first.
pub(super) fn scan_artifacts(dirs: &Dirs<'_>, ws: Option<&str>) -> Vec<Artifact> {
    let names = ws.map_or_else(|| dirs.workspaces(), |name| vec![name.to_owned()]);
    let mut all: Vec<Artifact> = names
        .iter()
        .flat_map(|name| scan_workspace(dirs, name))
        .collect();
    newest_first(&mut all);

    all
}

/// The text of an artifact: its file, with a review's JSON turned into its report.
pub(super) fn artifact_text(dirs: &Dirs<'_>, artifact: &Artifact) -> String {
    if let Some(body) = &artifact.body {
        let places: Vec<String> = artifact
            .problems
            .iter()
            .map(|at| format!("- `{}:{}` {}", at.path, at.line, at.message))
            .collect();
        return if places.is_empty() {
            body.clone()
        } else {
            format!("{body}\n\n## Problems\n\n{}", places.join("\n"))
        };
    }
    let text = artifact
        .path
        .as_ref()
        .and_then(|path| fs::read_to_string(path).ok())
        .unwrap_or_default();

    if artifact.kind == Kind::Review
        && let Some(aggregate) = parse_aggregate(&text)
    {
        return render_review(dirs, artifact, &aggregate);
    }

    text
}

/// When the panel after the one that wrote `report` wrote its own.
fn next_report(report: &Path) -> Option<f64> {
    let after = written(report)?;
    let runs = report.parent()?.parent()?;

    entries(runs)
        .into_iter()
        .filter_map(|name| written(&runs.join(name).join("aggregate.json")))
        .filter(|at| *at > after)
        .min_by(f64::total_cmp)
}

fn render_review(dirs: &Dirs<'_>, artifact: &Artifact, aggregate: &Value) -> String {
    let plan = artifact
        .path
        .as_ref()
        .and_then(|path| fs::read_to_string(path.with_file_name("plan.json")).ok())
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or(Value::Null);
    let decided = artifact
        .path
        .as_ref()
        .and_then(|path| {
            let span = written(path)?..next_report(path).unwrap_or(f64::INFINITY);

            Some(crate::review::decided(&dirs.meta(), &artifact.ws, span))
        })
        .unwrap_or_default();

    Report {
        aggregate,
        plan: &plan,
        decided: &decided,
    }
    .markdown()
}

/// Find one artifact: `<ws>:<id>`, a listed artifact's path, or an id or id prefix that matches exactly one artifact.
pub(super) fn find_artifact<'a>(reference: &str, all: &[&'a Artifact]) -> Option<&'a Artifact> {
    let exact = all.iter().find(|artifact| {
        format!("{}:{}", artifact.ws, artifact.id) == reference
            || artifact
                .path
                .as_ref()
                .is_some_and(|path| path.to_string_lossy() == reference)
    });

    if let Some(found) = exact {
        return Some(found);
    }
    let bare: Vec<&&Artifact> = all
        .iter()
        .filter(|artifact| artifact.id.starts_with(reference))
        .collect();

    match bare.as_slice() {
        [only] => Some(**only),
        _ => None,
    }
}

fn slug(text: &str) -> String {
    let mut out = String::new();
    for letter in text.to_lowercase().chars() {
        if letter.is_ascii_lowercase() || letter.is_ascii_digit() {
            out.push(letter);
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    let trimmed = out.trim_matches('-');
    // trimmed before the cut, so the cut may end in a dash
    let cut: String = trimmed.chars().take(40).collect();

    if cut.is_empty() {
        "artifact".to_owned()
    } else {
        cut
    }
}

/// What `register_artifact` writes: its kind, a title for the heading and file name, and the text.
#[derive(Clone, Copy)]
pub(super) struct Registration<'a> {
    pub kind: Kind,
    pub title: &'a str,
    pub text: &'a str,
    pub now_ms: u64,
}

/// Register content as an artifact of `ws` and return its file. A `title` with no heading in the text is added as one.
pub(super) fn register_artifact(
    dirs: &Dirs<'_>,
    ws: &str,
    content: &Registration<'_>,
) -> std::io::Result<PathBuf> {
    use std::io::Write as _;
    use std::os::unix::fs::{DirBuilderExt as _, OpenOptionsExt as _};

    let Registration {
        kind,
        title,
        text,
        now_ms,
    } = *content;

    let dir = dirs.registered(ws);
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&dir)?;
    let has_heading = text
        .char_indices()
        .filter(|(at, letter)| *at == 0 || *letter == '\n')
        .any(|(at, _)| {
            let from = if at == 0 && !text.starts_with('\n') {
                at
            } else {
                at.saturating_add(1)
            };
            text.get(from..)
                .and_then(after_marks)
                .is_some_and(|body| !body.is_empty())
        });
    let body = if has_heading || title.is_empty() {
        text.to_owned()
    } else {
        format!("# {title}\n\n{text}")
    };
    let name = slug(&if title.is_empty() {
        title_of(text, kind.name())
    } else {
        title.to_owned()
    });
    let file = dir.join(format!("{now_ms}~{}-{name}.md", kind.name()));
    let mut out = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&file)?;
    out.write_all(body.as_bytes())?;
    if !body.ends_with('\n') {
        out.write_all(b"\n")?;
    }

    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    #[test]
    fn dates_and_tenths_print_as_javascript_prints_them() {
        assert_eq!(iso(1_700_000_000_123.0), "2023-11-14T22:13:20.123Z");
        assert_eq!(iso(0.0), "1970-01-01T00:00:00.000Z");
        assert_eq!(seconds(250.0), "0.3");
        assert_eq!(seconds(61_940.0), "61.9");
    }

    #[test]
    fn a_report_takes_decisions_made_before_the_next_one_and_is_newer_for_them()
    -> std::io::Result<()> {
        let root = tempfile::tempdir()?;
        let dirs = Dirs {
            root: root.path(),
            claude: None,
            now_ms: 0.0,
        };
        let touch = |path: &Path, text: &str, seconds: u64| -> std::io::Result<()> {
            fs::create_dir_all(path.parent().unwrap_or(path))?;
            fs::write(path, text)?;
            fs::File::options()
                .write(true)
                .open(path)?
                .set_modified(UNIX_EPOCH + std::time::Duration::from_secs(seconds))
        };
        let finding = |id: &str| format!(r#"{{"id":"{id}","severity":"nit","summary":"{id}"}}"#);
        let aggregate = format!(r#"{{"findings":[{},{}]}}"#, finding("a"), finding("b"));
        let tmp = dirs.tmp("w");
        for (run, seconds) in [("r1", 1000), ("r2", 2000)] {
            touch(&tmp.join(run).join("plan.json"), "{}", seconds)?;
            touch(&tmp.join(run).join("aggregate.json"), &aggregate, seconds)?;
        }
        let line = |id: &str, at: u64| {
            format!(r#"{{"kind":"disposition","at":{at},"id":"{id}","outcome":"actioned"}}"#)
        };
        touch(
            &crate::review::decisions_file(&dirs.meta(), "w"),
            &[line("a", 1_500_000), line("b", 2_500_000)].join("\n"),
            3000,
        )?;

        let first = scan_workspace(&dirs, "w")
            .into_iter()
            .find(|artifact| artifact.path.as_deref() == Some(&tmp.join("r1/aggregate.json")));
        let first = first.ok_or_else(|| std::io::Error::other("no report"))?;

        assert!((first.at - 3_000_000.0).abs() < 1.0);
        assert!(artifact_text(&dirs, &first).contains("| **Total** | 2 | 1 | 0 | 1 |"));
        Ok(())
    }

    #[test]
    fn a_failed_check_carries_its_places_and_last_lines() -> std::io::Result<()> {
        let root = tempfile::tempdir()?;
        let dirs = Dirs {
            root: root.path(),
            claude: None,
            now_ms: 2000.0,
        };
        let history = dirs.meta().join("history");
        fs::create_dir_all(&history)?;
        fs::write(
            history.join("w.jsonl"),
            r#"{"kind":"check","at":1000,"repo":"r","command":"tsc","exit":2}"#,
        )?;
        fs::create_dir_all(check_output::folder(&dirs.meta(), "w"))?;
        fs::write(
            check_output::file(&dirs.meta(), "w", 1000),
            r#"{"at":1000,"repo":"r","problems":[{"path":"a.ts","line":3,"message":"bad"}],"lines":["Found 1 error."]}"#,
        )?;

        let found = checks_of(&dirs, "w");
        let check = found
            .first()
            .ok_or_else(|| std::io::Error::other("no check"))?;

        assert_eq!(
            check.problems,
            [ArtifactProblem {
                repo: "r".to_owned(),
                path: "a.ts".to_owned(),
                line: 3,
                message: "bad".to_owned(),
            }]
        );
        let text = artifact_text(&dirs, check);
        assert!(text.contains("Found 1 error."));
        assert!(text.ends_with("## Problems\n\n- `a.ts:3` bad"));
        Ok(())
    }

    #[test]
    fn registered_names_carry_the_longest_matching_kind() {
        assert_eq!(kind_of_registered("17~test-plan-x.md"), Kind::TestPlan);
        assert_eq!(kind_of_registered("17~plan-x.md"), Kind::Plan);
        assert_eq!(kind_of_registered("17~other.md"), Kind::Scratch);
    }
}
