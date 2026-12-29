//! `overbridge skills lint`: the mechanical checks on skill files.
//!
//! `lint` is pure: skill file texts in, `file:line: message` problems out, ordered by file (bytes) then line.
//! Checks: a relative markdown link or backticked sibling `name.md` exists; a `Step N` names a step some file
//! of that skill defines; a persona skill has its folder name, `disable-model-invocation: true`, its sections
//! in order, a valid guard, an Output line naming it and a row in `mob-review/panel.md`. No file holds a hidden
//! character, or an unallowed download piped into an interpreter or approval-bypass switch (`content`). A
//! `SKILL.md` body stays within `MAX_BODY_BYTES`.
//!
//! No folder given is a usage error. A local folder may name only the built-in personas in the given folders.

mod commands;
mod content;
mod refs;
mod rules;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use regex::Regex;
use serde_json::Value;

use crate::review::is_persona_name;

/// One problem: `file:line: message`.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Problem {
    file: String,
    line: usize,
    message: String,
}

impl Problem {
    fn at(file: &str, line: usize, message: impl Into<String>) -> Self {
        Self {
            file: file.to_owned(),
            line,
            message: message.into(),
        }
    }

    /// `file:line: message`.
    fn show(&self) -> String {
        format!("{}:{}: {}", self.file, self.line, self.message)
    }
}

/// Every skill file's text by path relative to the lint root (with `/`), in the order they were added.
#[derive(Debug, Default)]
struct Files {
    list: Vec<(String, String)>,
    index: HashMap<String, usize>,
}

impl Files {
    /// Add a file; a path added twice keeps its place and takes the new text.
    fn insert(&mut self, path: String, text: String) {
        if let Some(&idx) = self.index.get(&path) {
            if let Some(slot) = self.list.get_mut(idx) {
                slot.1 = text;
            }

            return;
        }
        self.index.insert(path.clone(), self.list.len());
        self.list.push((path, text));
    }

    fn has(&self, path: &str) -> bool {
        self.index.contains_key(path)
    }

    fn get(&self, path: &str) -> Option<&str> {
        self.index
            .get(path)
            .and_then(|&idx| self.list.get(idx))
            .map(|(_, ticket)| ticket.as_str())
    }

    fn iter(&self) -> impl Iterator<Item = (&str, &str)> {
        self.list
            .iter()
            .map(|(pred, ticket)| (pred.as_str(), ticket.as_str()))
    }

    /// The number of files.
    const fn len(&self) -> usize {
        self.list.len()
    }
}

/// What `lint` reads besides the files.
#[derive(Clone, Copy)]
struct Input<'a> {
    files: &'a Files,
    /// Whether a non-markdown path (a script, an image) exists, for links to it.
    exists: &'a dyn Fn(&str) -> bool,
    /// Persona folders that exist outside the linted files: a reference to one is not dangling.
    known_personas: &'a HashSet<String>,
}

const NOT_SIBLINGS: [&str; 7] = [
    "SKILL.md",
    "CLAUDE.md",
    "AGENTS.md",
    "README.md",
    "HANDOFF.md",
    "MEMORY.md",
    "SOUL.md",
];

/// The most bytes a `SKILL.md` may hold after its frontmatter: a skill body loads whole on every run.
const MAX_BODY_BYTES: usize = 25_000;

const PERSONA_SECTIONS: [&str; 6] = [
    "Guard",
    "Scope",
    "What you review",
    "Out of lane",
    "Severity",
    "Output",
];

const GUARD_KEYS: [&str; 10] = [
    "guard-paths",
    "guard-files",
    "guard-lines",
    "guard-tests",
    "guard-exclude",
    "guard-min-lines",
    "guard-item",
    "judge-hunks",
    "panel-model",
    "extends",
];

/// A pattern that is a literal of this file; one that failed to compile (a test would show it) matches nothing.
struct Pat(Option<Regex>);

fn re(pattern: &str) -> Pat {
    Pat(Regex::new(pattern).ok())
}

impl Pat {
    fn is_match(&self, text: &str) -> bool {
        self.0.as_ref().is_some_and(|result| result.is_match(text))
    }

    fn strip(&self, text: &str) -> String {
        self.0.as_ref().map_or_else(
            || text.to_owned(),
            |found| found.replace_all(text, "").into_owned(),
        )
    }

    fn end(&self, text: &str) -> Option<usize> {
        self.0.as_ref()?.find(text).map(|found| found.end())
    }

    fn captures<'t>(&self, text: &'t str) -> Option<regex::Captures<'t>> {
        self.0.as_ref()?.captures(text)
    }

    fn all<'t>(&self, text: &'t str) -> Vec<regex::Captures<'t>> {
        self.0
            .as_ref()
            .map_or_else(Vec::new, |result| result.captures_iter(text).collect())
    }

    /// The byte offset of each match.
    fn starts(&self, text: &str) -> Vec<usize> {
        self.0.as_ref().map_or_else(Vec::new, |result| {
            result.find_iter(text).map(|msg| msg.start()).collect()
        })
    }
}

/// The 1-based line of byte `index`; with no index, the last character is cut off first.
fn line_of(text: &str, index: Option<usize>) -> usize {
    let cut = index.unwrap_or_else(|| {
        let mut end = text.len().saturating_sub(1);

        while !text.is_char_boundary(end) {
            end = end.saturating_sub(1);
        }

        end
    });

    text.get(..cut)
        .map_or(1, |head| head.matches('\n').count().saturating_add(1))
}

/// The lines of text outside fenced code blocks, with their 1-based numbers.
fn prose_lines(text: &str) -> Vec<(usize, &str)> {
    let mut fenced = false;
    let mut out = Vec::new();

    for (idx, line) in text.split('\n').enumerate() {
        if line.trim_start().starts_with("```") {
            fenced = !fenced;
        } else if !fenced {
            out.push((idx.saturating_add(1), line));
        }
    }

    out
}

/// `path.posix.normalize`.
fn normalize(path: &str) -> String {
    if path.is_empty() {
        return ".".to_owned();
    }
    let absolute = path.starts_with('/');
    let mut parts: Vec<&str> = Vec::new();

    for seg in path.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                if parts.last().is_some_and(|pred| *pred != "..") {
                    parts.pop();
                } else if !absolute {
                    parts.push("..");
                }
            }
            other => parts.push(other),
        }
    }
    let mut out = parts.join("/");

    if out.is_empty() && !absolute {
        out.push('.');
    }

    if path.ends_with('/') && !out.is_empty() && out != "/" {
        out.push('/');
    }

    if absolute { format!("/{out}") } else { out }
}

fn dirname(path: &str) -> &str {
    match path.rfind('/') {
        Some(0) => "/",
        Some(idx) => path.get(..idx).unwrap_or("."),
        None => ".",
    }
}

fn resolves(input: &Input<'_>, from: &str, target: &str) -> bool {
    let path = normalize(&format!("{}/{target}", dirname(from)));

    input.files.has(&path) || (input.exists)(&path)
}

/// A name in capitals (`CONTRIBUTING.md`) that no skill holds is a doc of the repo the skill runs in.
fn is_repo_doc(name: &str) -> bool {
    NOT_SIBLINGS.contains(&name) || re(r"^[A-Z][A-Z_]*\.md$").is_match(name)
}

fn link_problems(input: &Input<'_>, file: &str, text: &str) -> Vec<Problem> {
    let link = re(r"\[[^\]]*\]\(([^)\s]+)\)");
    let scheme = re(r"(?i)^[a-z][a-z0-9+.-]*:");
    let sibling = re(r"`([A-Za-z0-9_-]+\.md)`");
    let mut out = Vec::new();

    for (number, line) in prose_lines(text) {
        for msg in link.all(line) {
            let target = msg
                .get(1)
                .map_or("", |ticket| ticket.as_str())
                .split('#')
                .next()
                .unwrap_or_default();

            if target.is_empty() || scheme.is_match(target) {
                continue;
            }

            if !resolves(input, file, target) {
                out.push(Problem::at(
                    file,
                    number,
                    format!("link target {target} does not exist"),
                ));
            }
        }

        for msg in sibling.all(line) {
            let name = msg.get(1).map_or("", |ticket| ticket.as_str());
            let suffix = format!("/{name}");

            if !is_repo_doc(name) && !input.files.iter().any(|(pred, _)| pred.ends_with(&suffix)) {
                out.push(Problem::at(
                    file,
                    number,
                    format!("`{name}` is not a skill file"),
                ));
            }
        }
    }

    out
}

/// The skill folder of a file: `.../skills/<name>`, the last such pair in the path.
fn skill_dir_of(path: &str) -> Option<String> {
    re(r"^(.*/skills/[^/]+)/")
        .captures(path)
        .and_then(|ch| ch.get(1))
        .map(|msg| msg.as_str().to_owned())
}

fn steps_by_dir(input: &Input<'_>) -> HashMap<String, HashSet<(String, u64)>> {
    let heading = re(r"(?im)^#{1,6}\s+(?:(Step|Phase)\s+)?([0-9]+)\b");
    let mut out: HashMap<String, HashSet<(String, u64)>> = HashMap::new();

    for (path, text) in input.files.iter() {
        let Some(dir) = skill_dir_of(path) else {
            continue;
        };
        let steps = out.entry(dir).or_default();

        for msg in heading.all(text) {
            if let Some(number) = msg.get(2).and_then(|data| data.as_str().parse().ok()) {
                let kind = msg.get(1).map_or("Step", |found| found.as_str());

                steps.insert((kind.to_ascii_lowercase(), number));
            }
        }
    }

    out
}

fn last_segment(dir: &str) -> &str {
    dir.rsplit('/').next().unwrap_or(dir)
}

fn step_problems(
    input: &Input<'_>,
    steps: &HashMap<String, HashSet<(String, u64)>>,
    file: &str,
    text: &str,
) -> Vec<Problem> {
    let Some(dir) = skill_dir_of(file) else {
        return Vec::new();
    };
    let Some(defined) = steps.get(&dir) else {
        return Vec::new();
    };
    let own = last_segment(&dir);
    let others: HashSet<String> = input
        .files
        .iter()
        .filter_map(|(pred, _)| skill_dir_of(pred))
        .map(|data| last_segment(&data).to_owned())
        .filter(|name| name != own)
        .collect();
    let step = re(r"\b(Step|Phase)\s+([0-9]+)\b");
    let of_in = re(r"^\s+(?:of|in)\b");
    let mut out = Vec::new();

    for (number, line) in prose_lines(text) {
        for msg in step.all(line) {
            let (Some(whole), Some(digits)) = (msg.get(0), msg.get(2)) else {
                continue;
            };

            if line
                .get(whole.end()..)
                .is_some_and(|ticket| of_in.is_match(ticket))
            {
                continue;
            }
            let before = line.get(..whole.start()).unwrap_or_default();

            // "mob-review Step 7" names a step of another skill
            if others.iter().any(|name| before.contains(name.as_str())) {
                continue;
            }
            let Ok(num) = digits.as_str().parse::<u64>() else {
                continue;
            };

            let kind = msg.get(1).map_or("Step", |found| found.as_str());

            if !defined.contains(&(kind.to_ascii_lowercase(), num)) {
                out.push(Problem::at(
                    file,
                    number,
                    format!("{kind} {num} is not defined in this skill (no \"## {kind} {num}\" or \"## {num}.\" heading)"),
                ));
            }
        }
    }

    out
}

/// The `persona-*` folder a skill file belongs to.
fn persona_name(file: &str) -> Option<String> {
    re(r"^(?:.*/)?skills/(persona-[A-Za-z0-9_-]+)/SKILL\.md$")
        .captures(file)
        .and_then(|ch| ch.get(1))
        .map(|msg| msg.as_str().to_owned())
}

/// Persona skills that panel.md lists, with their line.
fn panel_rows(panel: &str) -> Vec<(String, usize)> {
    let row = re(r"^\|\s*`(persona-[A-Za-z0-9_-]+)`\s*\|");

    panel
        .split('\n')
        .enumerate()
        .filter_map(|(idx, line)| {
            row.captures(line)
                .and_then(|ch| ch.get(1))
                .map(|msg| (msg.as_str().to_owned(), idx.saturating_add(1)))
        })
        .collect()
}

/// The `key: value` lines of a file's leading `---` block, in order; a value keeps its quotes.
fn frontmatter(text: &str) -> Vec<(String, String)> {
    let lines: Vec<&str> = text.split('\n').collect();

    if lines.first().is_none_or(|left| left.trim() != "---") {
        return Vec::new();
    }
    let end = lines
        .iter()
        .skip(1)
        .position(|left| *left == "---")
        .map_or(lines.len(), |idx| idx.saturating_add(1));
    let mut out: Vec<(String, String)> = Vec::new();

    for line in lines.get(1..end).unwrap_or_default() {
        let Some((key, rest)) = line.split_once(':') else {
            continue;
        };

        if key.is_empty()
            || !key
                .bytes()
                .all(|second| second.is_ascii_alphanumeric() || second == b'_' || second == b'-')
        {
            continue;
        }
        let value = rest.trim_start();

        if value.contains(['\n', '\r', '\u{2028}', '\u{2029}']) {
            continue;
        }
        let value = value.trim().to_owned();

        match out.iter_mut().find(|(kind, _)| kind == key) {
            Some(slot) => slot.1 = value,
            None => out.push((key.to_owned(), value)),
        }
    }

    out
}

fn get<'a>(front: &'a [(String, String)], key: &str) -> Option<&'a str> {
    front
        .iter()
        .find(|(kind, _)| kind == key)
        .map(|(_, val)| val.as_str())
}

/// What a persona's frontmatter says about when it runs, as far as the lint needs: the persona it extends and the messages for values that are not what their key takes.
struct Guard {
    extends: Option<String>,
    errors: Vec<String>,
}

/// The JSON value of `key`, or a message when it is not JSON.
fn json_of(front: &[(String, String)], key: &str, errors: &mut Vec<String>) -> Option<Value> {
    let raw = get(front, key)?;

    if let Ok(val) = serde_json::from_str(raw) {
        return Some(val);
    }
    errors.push(format!("{key}: not valid JSON"));

    None
}

/// `key` must be a JSON list of strings when present.
fn check_list(front: &[(String, String)], key: &str, errors: &mut Vec<String>) {
    match json_of(front, key, errors) {
        None => {}
        Some(Value::Array(items)) if items.iter().all(Value::is_string) => {}
        Some(_) => errors.push(format!("{key}: expected a JSON list of strings")),
    }
}

fn parse_guard(front: &[(String, String)]) -> Guard {
    let mut errors = Vec::new();

    check_list(front, "guard-paths", &mut errors);
    check_list(front, "guard-files", &mut errors);
    check_list(front, "guard-exclude", &mut errors);
    json_of(front, "guard-item", &mut errors);
    json_of(front, "judge-hunks", &mut errors);
    let mut extends = None;

    if let Some(base) = get(front, "extends") {
        let head = base.strip_prefix(['"', '\'']).unwrap_or(base);
        let unquoted = head.strip_suffix(['"', '\'']).unwrap_or(head);
        let name = unquoted.strip_prefix("persona-").unwrap_or(unquoted);

        if is_persona_name(name) {
            extends = Some(name.to_owned());
        } else {
            errors.push("extends: expected a persona name".to_owned());
        }
    }

    match get(front, "panel-model") {
        Some("default" | "sonnet") | None => {}
        Some(_) => errors.push("panel-model: expected default or sonnet".to_owned()),
    }

    if let Some(val) = json_of(front, "guard-lines", &mut errors)
        && val
            .as_str()
            .is_none_or(|pattern| regress::Regex::new(pattern).is_err())
    {
        errors.push(
            "guard-lines: expected a JSON string holding a valid regular expression".to_owned(),
        );
    }

    if let Some(val) = json_of(front, "guard-tests", &mut errors)
        && !matches!(val.as_str(), Some("include" | "exclude" | "only"))
    {
        errors.push("guard-tests: expected \"include\", \"exclude\" or \"only\"".to_owned());
    }

    if let Some(val) = json_of(front, "guard-min-lines", &mut errors)
        && !val
            .as_f64()
            .is_some_and(|number| number.fract() == 0.0 && number > 0.0)
    {
        errors.push("guard-min-lines: expected a whole number above 0".to_owned());
    }

    Guard { extends, errors }
}

fn persona_ref_problems(input: &Input<'_>, file: &str, text: &str, folder: &str) -> Vec<Problem> {
    let reference = re(r"`?(persona-[A-Za-z0-9_-]+)`?");

    reference
        .all(text)
        .into_iter()
        .filter_map(|msg| {
            let (whole, name) = (msg.get(0)?, msg.get(1)?.as_str());
            let sibling = file.replacen(folder, name, 1);

            // `persona-common.md` is a file next to the personas, not a persona
            if text
                .get(whole.end()..)
                .is_some_and(|ticket| ticket.starts_with(".md"))
                || name == folder
                || name.ends_with('-')
                || input.files.has(&sibling)
                || input.known_personas.contains(name)
            {
                return None;
            }

            Some(Problem::at(
                file,
                line_of(text, Some(whole.start())),
                format!("{name} does not exist"),
            ))
        })
        .collect()
}

fn unknown_guard_keys(file: &str, front: &[(String, String)]) -> Vec<Problem> {
    front
        .iter()
        .filter(|(key, _)| key.starts_with("guard-") && !GUARD_KEYS.contains(&key.as_str()))
        .map(|(key, _)| Problem::at(file, 1, format!("unknown guard key {key}")))
        .collect()
}

fn persona_problems(
    input: &Input<'_>,
    file: &str,
    text: &str,
    panel: Option<(&str, &[(String, usize)])>,
) -> Vec<Problem> {
    let Some(folder) = persona_name(file) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let front = frontmatter(text);

    if get(&front, "disable-model-invocation") != Some("true") {
        out.push(Problem::at(
            file,
            1,
            "disable-model-invocation: true is required, so only mob-review starts a persona",
        ));
    }
    let guard = parse_guard(&front);

    out.extend(
        guard
            .errors
            .iter()
            .map(|event| Problem::at(file, 1, event.clone())),
    );

    out.extend(unknown_guard_keys(file, &front));
    out.extend(persona_ref_problems(input, file, text, &folder));

    // an addendum adds rules to another persona's reviewer: it has no guard, sections or output of its own to check
    if let Some(base) = &guard.extends {
        let target = format!("persona-{base}");

        if !input.files.has(&file.replacen(&folder, &target, 1))
            && !input.known_personas.contains(&target)
        {
            out.push(Problem::at(
                file,
                1,
                format!("extends {base}, but {target} does not exist"),
            ));
        }

        return out;
    }

    if !front.iter().any(|(kind, _)| kind.starts_with("guard-")) {
        out.push(Problem::at(
            file,
            1,
            "no guard-* key: a built-in persona needs a machine guard (guard-paths or guard-files)",
        ));
    }
    out.extend(section_problems(file, text, &folder));

    if let Some((panel_file, rows)) = panel
        && !rows.iter().any(|(name, _)| *name == folder)
    {
        out.push(Problem::at(
            file,
            1,
            format!("no row for {folder} in {panel_file}"),
        ));
    }

    out
}

/// The missing or misordered sections of a persona, and an Output line that names another persona.
fn section_problems(file: &str, text: &str, folder: &str) -> Vec<Problem> {
    let mut out = Vec::new();
    let heading = re(r"(?m)^## (.+)$");
    let headings: Vec<(String, usize)> = heading
        .all(text)
        .into_iter()
        .filter_map(|msg| {
            Some((
                msg.get(1)?.as_str().trim().to_owned(),
                line_of(text, Some(msg.get(0)?.start())),
            ))
        })
        .collect();
    let mut at: Option<usize> = None;

    for section in PERSONA_SECTIONS {
        match headings
            .iter()
            .position(|(title, _)| title.starts_with(section))
        {
            None => out.push(Problem::at(
                file,
                1,
                format!("missing section \"## {section}\""),
            )),
            Some(found) if at.is_some_and(|arg| found < arg) => out.push(Problem::at(
                file,
                headings.get(found).map_or(1, |handle| handle.1),
                format!(
                    "section \"{section}\" is out of order (expected {})",
                    PERSONA_SECTIONS.join(", ")
                ),
            )),
            Some(found) => at = Some(found),
        }
    }

    if !text.contains(&format!("\"persona\":\"{folder}\"")) {
        out.push(Problem::at(
            file,
            line_of(text, text.find("## Output")),
            format!("the Output JSON line must name \"persona\":\"{folder}\""),
        ));
    }

    out
}

/// The text after a file's leading `---` block; all of it when there is none.
fn body_of(text: &str) -> &str {
    text.strip_prefix("---\n")
        .and_then(|rest| rest.split_once("\n---\n"))
        .map_or(text, |(_, body)| body)
}

fn size_problem(file: &str, text: &str) -> Option<Problem> {
    let size = body_of(text).len();

    (file.ends_with("/SKILL.md") && size > MAX_BODY_BYTES).then(|| {
        Problem::at(
            file,
            1,
            format!("skill body is {size} bytes, over the limit of {MAX_BODY_BYTES}. Move detail to a file beside it"),
        )
    })
}

/// An ALL-CAPS directive or a written-reasoning prompt in prose.
fn prompt_problems(file: &str, text: &str) -> Vec<Problem> {
    let shouting = re(r"\b(NEVER|MUST|ALWAYS|IMPORTANT|CRITICAL)\b");
    let reasoning = re(
        r"(?i)<thinking>|think (step[- ]by[- ]step|out loud|aloud)|show your (reasoning|work)|explain your reasoning|write out your reasoning",
    );
    let spans = re(r#"`[^`]*`|"[^"]*""#);
    let mut out = Vec::new();

    for (number, line) in prose_lines(text) {
        let bare = spans.strip(line);

        if shouting.is_match(&bare) {
            out.push(Problem::at(
                file,
                number,
                "ALL-CAPS directive. Write the plain imperative",
            ));
        }

        if reasoning.is_match(&bare) {
            out.push(Problem::at(
                file,
                number,
                "asks for written-out reasoning. State the task, not the thinking",
            ));
        }
    }

    out
}

/// Every problem in `input`, ordered by file and line.
fn lint(input: &Input<'_>) -> Vec<Problem> {
    let panel_file = input
        .files
        .iter()
        .map(|(pred, _)| pred)
        .find(|pred| pred.ends_with("skills/mob-review/panel.md"));
    let rows = panel_file
        .and_then(|pred| input.files.get(pred))
        .map(panel_rows);
    let panel = panel_file.zip(rows.as_deref());
    let steps = steps_by_dir(input);
    let retired = re(r"\bci wait\b");
    let known = commands::Commands::load();
    let mut out = rules::problems(input);

    for (file, text) in input.files.iter() {
        out.extend(commands::problems(&known, file, text));
        out.extend(refs::problems(input, file, text));
        out.extend(link_problems(input, file, text));
        out.extend(step_problems(input, &steps, file, text));
        out.extend(persona_problems(input, file, text, panel));
        out.extend(prompt_problems(file, text));
        out.extend(size_problem(file, text));
        out.extend(content::problems(file, text));
        out.extend(retired.starts(text).into_iter().map(|start| {
            Problem::at(
                file,
                line_of(text, Some(start)),
                "`ci wait` does not exist. End the flow at the push and leave CI to the watch",
            )
        }));
    }

    if let Some((file, rows)) = panel {
        for (name, line) in rows {
            let persona = file.replace("mob-review/panel.md", &format!("{name}/SKILL.md"));

            if !input.files.has(&persona) {
                out.push(Problem::at(
                    file,
                    *line,
                    format!("row for {name} but no such persona skill"),
                ));
            }
        }
    }
    out.sort_by(|arg, second| arg.file.cmp(&second.file).then(arg.line.cmp(&second.line)));

    out
}

const USAGE: &str = "usage: overbridge skills lint <plugin dir>...";

/// Every `.md` file under `dir/skills`, by path relative to `dir`, folders in name order.
fn read_skills(dir: &Path) -> std::io::Result<Vec<(String, String)>> {
    fn walk(base: &Path, at: &Path, out: &mut Vec<(String, String)>) -> std::io::Result<()> {
        let mut entries: Vec<_> = std::fs::read_dir(at)?.collect::<Result<_, _>>()?;

        entries.sort_by_key(std::fs::DirEntry::file_name);

        for entry in entries {
            let path = entry.path();

            // a symlink to a folder is not followed
            if entry.file_type()?.is_dir() {
                walk(base, &path, out)?;
            } else if path.extension().is_some_and(|event| event == "md") {
                let rel = path.strip_prefix(base).unwrap_or(&path);

                out.push((
                    rel.to_string_lossy().replace('\\', "/"),
                    std::fs::read_to_string(&path)?,
                ));
            }
        }

        Ok(())
    }
    let mut out = Vec::new();
    let skills = dir.join("skills");

    if skills.exists() {
        walk(dir, &skills, &mut out)?;
    }

    Ok(out)
}

/// `to` as a path from `cwd`: `plugin`, `../other`; empty when they are the same folder.
fn relative(cwd: &Path, to: &Path) -> String {
    let abs = |pred: &Path| normalize(&cwd.join(pred).to_string_lossy());
    let (from, to) = (abs(cwd), abs(to));
    let from: Vec<&str> = from.split('/').filter(|state| !state.is_empty()).collect();
    let to: Vec<&str> = to.split('/').filter(|state| !state.is_empty()).collect();
    let shared = from
        .iter()
        .zip(&to)
        .take_while(|(arg, second)| arg == second)
        .count();
    let mut parts = vec![".."; from.len().saturating_sub(shared)];

    parts.extend(to.iter().skip(shared));

    parts.join("/")
}

/// `overbridge skills lint <dir>...`: each problem as `file:line: message`, then a summary; the exit code is 1 when there is a problem.
pub fn run(
    cwd: &Path,
    args: &[&str],
    out: &mut dyn std::io::Write,
    err: &mut dyn std::io::Write,
) -> i32 {
    let fail = |err: &mut dyn std::io::Write, message: &str| {
        // a closed stderr cannot be reported anywhere
        writeln!(err, "overbridge: {message}").unwrap_or_default();

        1
    };
    let ["lint", dirs @ ..] = args else {
        return fail(err, USAGE);
    };

    if dirs.is_empty() {
        return fail(err, USAGE);
    }
    let mut files = Files::default();
    let mut known = HashSet::new();

    for dir in dirs {
        let path: PathBuf = cwd.join(dir);

        if !path.exists() {
            return fail(err, &format!("no such folder: {dir}"));
        }
        let Ok(found) = read_skills(&path) else {
            return fail(err, &format!("cannot read {dir}"));
        };
        let shown = Some(relative(cwd, &path))
            .filter(|result| !result.is_empty())
            .unwrap_or_else(|| (*dir).to_owned());

        // the built-in personas are the ones in a folder that holds the panel
        if found
            .iter()
            .any(|(pred, _)| pred == "skills/mob-review/panel.md")
        {
            known.extend(found.iter().filter_map(|(pred, _)| {
                pred.strip_prefix("skills/")
                    .and_then(|result| result.split('/').next())
                    .filter(|data| data.starts_with("persona-"))
                    .map(str::to_owned)
            }));
        }

        for (rel, text) in found {
            files.insert(format!("{shown}/{rel}").replace('\\', "/"), text);
        }
    }
    let exists = |pred: &str| cwd.join(pred).exists();
    let problems = lint(&Input {
        files: &files,
        exists: &exists,
        known_personas: &known,
    });
    let mut lines: Vec<String> = problems.iter().map(Problem::show).collect();
    let number = problems.len();

    lines.push(if number == 0 {
        format!("skills lint: {} files clean", files.len())
    } else {
        format!(
            "skills lint: {number} problem{}",
            if number == 1 { "" } else { "s" }
        )
    });
    let text = lines.join("\n") + "\n";

    if out.write_all(text.as_bytes()).is_err() {
        return 1;
    }

    i32::from(!problems.is_empty())
}

impl std::fmt::Debug for Input<'_> {
    fn fmt(&self, func: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        func.debug_struct("Input")
            .field("files", &self.files.len())
            .field("known_personas", &self.known_personas)
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests;
