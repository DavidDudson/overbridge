//! `overbridge worklist show`: the ranked work list a Claude reads, from the cache `worklist.json`.
//!
//! The twin of `rank` in `src/pm/worklist.ts`. Anything TypeScript derives more
//! from than this reads is left to it: a registered repo whose committed config this cannot judge.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::path::Path;

use ob_config::{ConfigError, RootLayers, load_root_layers, parse_yaml, resolve_config};
use serde_json::Value;

use crate::env::Env;
use crate::git::Git;
use crate::js_text::cmp_utf16;

const STATUSES: [&str; 4] = ["todo", "in-progress", "blocked", "done"];

/// One cached work row.
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub repo: String,
    pub repos: Option<Vec<String>>,
    pub id: String,
    pub title: String,
    pub status: String,
    pub labels: Vec<String>,
    pub blocked_by: Vec<String>,
    pub parent: Option<String>,
    pub priority: Option<f64>,
    pub kind: Option<String>,
    pub updated_at: String,
}

impl Row {
    fn key(&self) -> String {
        if is_jira_key(&self.id) {
            self.id.clone()
        } else {
            format!("{}#{}", self.repo, self.id)
        }
    }

    fn repos(&self) -> Vec<&str> {
        self.repos.as_ref().map_or_else(
            || vec![self.repo.as_str()],
            |result| result.iter().map(String::as_str).collect(),
        )
    }
}

/// `^[A-Z][A-Z0-9_]*-\d+$`
pub(crate) fn is_jira_key(id: &str) -> bool {
    let Some((head, tail)) = id.rsplit_once('-') else {
        return false;
    };
    let mut chars = head.chars();

    chars.next().is_some_and(|ch| ch.is_ascii_uppercase())
        && chars.all(|ch| ch.is_ascii_uppercase() || ch.is_ascii_digit() || ch == '_')
        && !tail.is_empty()
        && tail.bytes().all(|second| second.is_ascii_digit())
}

fn strings(value: Option<&Value>) -> Option<Vec<String>> {
    value?
        .as_array()?
        .iter()
        .map(|state| state.as_str().map(str::to_owned))
        .collect()
}

/// A field that may be absent: Ok(None) when it is, Ok(Some) when it is present and `f` reads it, Err when it is present and
/// `f` does not.
fn optional<Item>(
    value: Option<&Value>,
    func: impl Fn(&Value) -> Option<Item>,
) -> Result<Option<Item>, Unreadable> {
    value.map_or(Ok(None), |value| func(value).map(Some).ok_or(Unreadable))
}

/// A present field of the wrong type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Unreadable;

/// `isWorkRow`: a row with every field present of its type, else None.
fn row_of(value: &Value) -> Option<Row> {
    let opts = value.as_object()?;
    let text = |key_k: &str| opts.get(key_k)?.as_str().map(str::to_owned);
    let status = text("status").filter(|state| STATUSES.contains(&state.as_str()))?;

    let priority = optional(opts.get("priority"), Value::as_f64).ok()?;

    for key_k in [
        "parent",
        "epic",
        "epicTitle",
        "level",
        "initiative",
        "initiativeTitle",
        "type",
    ] {
        optional(opts.get(key_k), |state| state.as_str().map(str::to_owned)).ok()?;
    }

    Some(Row {
        repo: text("repo")?,
        repos: optional(opts.get("repos"), |result| strings(Some(result))).ok()?,
        id: text("id")?,
        title: text("title")?,
        status,
        labels: strings(opts.get("labels"))?,
        blocked_by: strings(opts.get("blockedBy"))?,
        parent: optional(opts.get("parent"), |state| {
            state.as_str().map(str::to_owned)
        })
        .ok()?,
        priority,
        kind: optional(opts.get("type"), |state| state.as_str().map(str::to_owned)).ok()?,
        updated_at: {
            text("url")?;
            text("updatedAt")?
        },
    })
}

/// Whether `text` holds what `JSON.parse` accepts and `serde_json` does not: a surrogate escape (`\ud800` to `\udfff`, which may
/// be unpaired) or a number with a three-digit exponent (read as Infinity or 0).
fn only_javascript_reads(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    let surrogate = lower.match_indices("\\ud").any(|(at, _)| {
        bytes
            .get(at.saturating_add(3))
            .is_some_and(|digit| matches!(digit, b'8'..=b'9' | b'a'..=b'f'))
    });
    let exponent = bytes.iter().enumerate().any(|(at, byte)| {
        let digits = bytes
            .get(at.saturating_add(1)..)
            .unwrap_or_default()
            .iter()
            .skip_while(|sign| matches!(sign, b'+' | b'-'))
            .take_while(|digit| digit.is_ascii_digit())
            .count();
        let after_digit = at
            .checked_sub(1)
            .and_then(|prev| bytes.get(prev))
            .is_some_and(u8::is_ascii_digit);

        *byte == b'e' && after_digit && digits >= 3
    });

    surrogate || exponent
}

/// The cache: its valid rows and its notes; empty for a missing or unusable file. None when a row is not one this
/// reads the same way as TypeScript.
pub(crate) fn read_cache(path: &Path) -> Option<(Vec<Row>, Vec<String>)> {
    let Ok(text) = std::fs::read_to_string(path) else {
        return Some((Vec::new(), Vec::new()));
    };
    let Ok(Value::Object(opts)) = serde_json::from_str::<Value>(&text) else {
        // JSON.parse reads a lone surrogate escape and an out-of-range number (Infinity) that serde_json refuses; the
        // file is then a cache TypeScript ranks and this cannot hold
        return if only_javascript_reads(&text) {
            None
        } else {
            Some((Vec::new(), Vec::new()))
        };
    };
    let (Some(Value::Array(rows)), Some(Value::Array(notes))) =
        (opts.get("rows"), opts.get("notes"))
    else {
        return Some((Vec::new(), Vec::new()));
    };
    let notes = notes
        .iter()
        .filter_map(|count| count.as_str().map(str::to_owned))
        .collect();
    let mut kept = Vec::new();

    for result in rows {
        kept.extend(row_of(result));
    }

    Some((kept, notes))
}

/// A priority class: name and place in `priority-classes` (0 first).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Class {
    pub name: String,
    pub rank: usize,
}

fn classes_of(config: &Value) -> &[Value] {
    config
        .pointer("/checkQueue/classes")
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

fn default_class(config: &Value) -> String {
    let classes = classes_of(config);

    classes
        .iter()
        .find(|ch| ch.get("default").and_then(Value::as_bool) == Some(true))
        .or_else(|| classes.first())
        .and_then(|ch| ch.get("name")?.as_str())
        .unwrap_or("")
        .to_owned()
}

fn class_info(config: &Value, name: &str) -> Class {
    let classes = classes_of(config);
    let named = |count: &str| {
        classes
            .iter()
            .position(|ch| ch.get("name").and_then(Value::as_str) == Some(count))
    };
    let at = named(name).unwrap_or_else(|| named(&default_class(config)).unwrap_or(0));

    Class {
        name: classes
            .get(at)
            .and_then(|ch| ch.get("name")?.as_str())
            .unwrap_or(name)
            .to_owned(),
        rank: at,
    }
}

/// Whether a rule pattern matches; None when the pattern does not compile here (TypeScript judges it).
pub(crate) fn matches(pattern: Option<&str>, values: &[&str]) -> Option<bool> {
    let Some(pred) = pattern else {
        return Some(true);
    };
    let re = regress::Regex::new(pred).ok()?;

    Some(values.iter().any(|value| re.find(value).is_some()))
}

/// The class of a row under one repo's config.
fn queue_class(config: &Value, row: &Row) -> Option<Class> {
    let rules = config
        .pointer("/checkQueue/priorityRules")
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice);
    let labels: Vec<&str> = row.labels.iter().map(String::as_str).collect();
    let item = [row.id.as_str()];
    let kind: Vec<&str> = row.kind.as_deref().into_iter().collect();

    for rule in rules {
        let pat = |key_k: &str| rule.get(key_k).and_then(Value::as_str);

        // a work row has no branch until it is started, so a branch rule never matches
        let hit = if pat("branch").is_some() {
            false
        } else {
            matches(pat("item"), &item)?
                && matches(pat("type"), &kind)?
                && matches(pat("label"), &labels)?
        };

        if hit {
            return Some(class_info(config, pat("priority")?));
        }
    }

    let fallback = config
        .pointer("/checkQueue/priority")
        .and_then(Value::as_str)
        .map_or_else(|| default_class(config), str::to_owned);

    Some(class_info(config, &fallback))
}

/// Each repo's resolved config, for the repos the rows can start in. A repo whose config does not load is absent, as
/// in TypeScript; None when a config is one TypeScript must judge.
fn load_queues(
    env: &Env,
    git: &dyn Git,
    names: &HashSet<String>,
) -> Option<HashMap<String, Value>> {
    let text = match std::fs::read_to_string(env.root.join("repos.toml")) {
        Ok(ticket) => ticket,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Some(HashMap::new()),
        Err(_) => return None,
    };
    let data: toml::Table = toml::from_str(&text).ok()?;
    let Some(toml::Value::Table(repos)) = data.get("repos") else {
        return Some(HashMap::new());
    };
    let layers = load_root_layers(&env.root.join("config.yml")).ok()?;

    let mut out = HashMap::new();

    for (name, spec) in repos {
        let spec = spec.as_table()?;

        if spec.get("url")?.as_str().is_none_or(str::is_empty) {
            return None;
        }

        if !names.contains(name) {
            continue;
        }

        let bare = env.root.join(".bare").join(format!("{name}.git"));
        let branch = match spec.get("default_branch") {
            Some(toml::Value::String(second)) if !second.is_empty() => Some(second.clone()),
            _ => git.symbolic_head(&bare),
        };
        let Some(branch) = branch else { continue };

        let owner = crate::repos::owner_of(env, &layers, name)?;

        if let Some(config) = committed(
            git,
            &Head {
                bare: &bare,
                branch: &branch,
                name,
            },
            &layers,
            owner.as_deref(),
        )
        .ok()?
        {
            out.insert(name.clone(), config);
        }
    }

    Some(out)
}

/// TypeScript must judge this config.
struct Deferred;

/// A repo's bare clone, the branch whose committed config is read and the repo's name.
struct Head<'a> {
    bare: &'a Path,
    branch: &'a str,
    name: &'a str,
}

/// `committedConfig`: Ok(None) is a config that does not load (no class).
fn committed(
    git: &dyn Git,
    head: &Head<'_>,
    layers: &RootLayers,
    owner: Option<&str>,
) -> Result<Option<Value>, Deferred> {
    let Head { bare, branch, name } = *head;
    let file = format!("{name}:overbridge.yml");
    let raw = match git.show(bare, &format!("origin/{branch}:overbridge.yml")) {
        Some(text) => match parse_yaml(&text, &file) {
            Ok(value) => Some(value),
            Err(ConfigError::Defer(_)) => return Err(Deferred),
            Err(_) => return Ok(None),
        },
        None => None,
    };

    match resolve_config(raw.as_ref(), Some(name), &file, layers, owner) {
        Ok(config) => Ok(Some(config)),
        Err(ConfigError::Defer(_)) => Err(Deferred),
        Err(_) => Ok(None),
    }
}

struct Scored {
    row: Row,
    key: String,
    ready: bool,
    prio: f64,
    class_rank: usize,
    unblocks: usize,
    parent_busy: bool,
    reasons: Vec<String>,
}

struct Ranked {
    rank: usize,
    ready: bool,
    row: Row,
    key: String,
    reasons: Vec<String>,
}

fn priority_of(labels: &[String]) -> f64 {
    let mut best = 9.0;

    for raw in labels {
        let line = raw.to_lowercase();
        let count = match line.as_str() {
            "p0" => Some(0.0),
            "p1" => Some(1.0),
            "p2" => Some(2.0),
            "p3" => Some(3.0),
            _ => {
                let rest = line
                    .strip_prefix("priority")
                    .map(|result| result.trim_start_matches([':', '/', ' ', '-']));

                match rest {
                    Some("critical") => Some(0.0),
                    Some("high") => Some(1.0),
                    Some("medium") => Some(2.0),
                    Some("low") => Some(3.0),
                    _ => None,
                }
            }
        };

        if let Some(count) = count {
            best = f64::min(best, count);
        }
    }

    best
}

fn rank(rows: &[Row], class_of: &dyn Fn(&Row) -> Option<Class>) -> Vec<Ranked> {
    let by_key: HashMap<String, &Row> = rows.iter().map(|result| (result.key(), result)).collect();
    let open: Vec<&Row> = rows
        .iter()
        .filter(|result| result.status != "done")
        .collect();
    let mut fan_out: HashMap<&str, usize> = HashMap::new();

    for result in &open {
        for second in &result.blocked_by {
            let slot = fan_out.entry(second.as_str()).or_default();
            *slot = slot.saturating_add(1);
        }
    }

    let mut scored: Vec<Scored> = open
        .iter()
        .map(|result| {
            let key = result.key();
            let ready = result.status == "todo"
                && result
                    .blocked_by
                    .iter()
                    .all(|second| by_key.get(second).is_some_and(|elem| elem.status == "done"));
            let prio = result
                .priority
                .unwrap_or_else(|| priority_of(&result.labels));
            let class = class_of(result);
            let unblocks = fan_out.get(key.as_str()).copied().unwrap_or(0);
            let parent_busy = result.parent.as_ref().is_some_and(|pred| {
                by_key
                    .get(pred)
                    .is_some_and(|elem| elem.status == "in-progress")
            });
            let first = if ready {
                "ready"
            } else if result.status == "in-progress" {
                "in progress"
            } else {
                "waiting on blockers"
            };
            let mut reasons = vec![first.to_owned()];

            if prio < 9.0 {
                reasons.push(format!("priority p{}", crate::js_text::number(prio)));
            }

            if let Some(ch) = &class {
                reasons.push(format!("class {}", ch.name));
            }

            if unblocks > 0 {
                reasons.push(format!("unblocks {unblocks}"));
            }

            if parent_busy {
                reasons.push("parent in progress".to_owned());
            }

            Scored {
                row: (*result).clone(),
                key,
                ready,
                prio,
                class_rank: class.map_or(usize::MAX, |ch| ch.rank),
                unblocks,
                parent_busy,
                reasons,
            }
        })
        .collect();

    scored.sort_by(|arg, second| {
        // rows are finite (JSON has no NaN or Infinity), so a total order is a partial one here
        second
            .ready
            .cmp(&arg.ready)
            .then(
                arg.prio
                    .partial_cmp(&second.prio)
                    .unwrap_or(Ordering::Equal),
            )
            .then(arg.class_rank.cmp(&second.class_rank))
            .then(second.unblocks.cmp(&arg.unblocks))
            .then(second.parent_busy.cmp(&arg.parent_busy))
            .then_with(|| cmp_utf16(&arg.row.updated_at, &second.row.updated_at))
            .then_with(|| cmp_utf16(&arg.key, &second.key))
    });

    scored
        .into_iter()
        .enumerate()
        .map(|(idx, state)| Ranked {
            rank: idx.saturating_add(1),
            ready: state.ready,
            row: state.row,
            key: state.key,
            reasons: state.reasons,
        })
        .collect()
}

/// Why `show` printed nothing: the cache file is not one this port reads.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Unserved(std::path::PathBuf);

impl std::fmt::Display for Unserved {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            out,
            "worklist: this command cannot read the cache {}. Delete it. Then run `overbridge worklist refresh`",
            self.0.display()
        )
    }
}

/// The note `show` ends with when a repo's check-queue rules cannot be read: the list is ranked without classes, as the
/// TypeScript `loadClassOf` did.
const QUEUES_NOTE: &str =
    "note: could not read check-queue rules or repos.toml. Rows are ranked without classes";

/// `overbridge worklist show`: the text TypeScript printed. It reads no flag, as in TypeScript, so the caller drops
/// whatever follows `show`.
///
/// # Errors
///
/// [`Unserved`] when the cache is not one this port reads. Unreadable queue rules are not an error: the list is ranked
/// without classes and says so.
pub(crate) fn show(env: &Env, git: &dyn Git) -> Result<String, Unserved> {
    let path = env.meta().join("worklist.json");
    let (rows, notes) = read_cache(&path).ok_or_else(|| Unserved(path.clone()))?;
    let names: HashSet<String> = rows
        .iter()
        .flat_map(|result| result.repos().into_iter().map(str::to_owned))
        .collect();
    let queues = if rows.is_empty() {
        Some(HashMap::new())
    } else {
        load_queues(env, git, &names)
    };
    let classes = queues.and_then(|found| best_classes(&rows, &found));
    let degraded = classes.is_none() && !rows.is_empty();
    let classes = classes.unwrap_or_default();
    let ranked = rank(&rows, &|result| {
        classes.get(&std::ptr::from_ref(result)).cloned().flatten()
    });
    let mut text = render_ranked(&ranked, &notes);

    if degraded {
        text.push_str(QUEUES_NOTE);
        text.push('\n');
    }

    Ok(text)
}

/// The priority class of each row, in the order of `rows`, from its repos' committed check-queue rules. All none when the rules
/// cannot be read here, so a list ranks without classes as the pane always did.
#[must_use]
pub fn classes(env: &Env, git: &dyn Git, rows: &[Row]) -> Vec<Option<Class>> {
    let none = || vec![None; rows.len()];
    let names: HashSet<String> = rows
        .iter()
        .flat_map(|result| result.repos().into_iter().map(str::to_owned))
        .collect();
    let Some(queues) = load_queues(env, git, &names) else {
        return none();
    };
    let Some(best) = best_classes(rows, &queues) else {
        return none();
    };

    rows.iter()
        .map(|row| best.get(&std::ptr::from_ref(row)).cloned().flatten())
        .collect()
}

/// The best class of each row over its repos' queues, by row address.
///
/// By row, not by key: two rows can share one (the same item on two boards) and differ in label or kind.
fn best_classes(
    rows: &[Row],
    queues: &HashMap<String, Value>,
) -> Option<HashMap<*const Row, Option<Class>>> {
    let mut classes: HashMap<*const Row, Option<Class>> = HashMap::new();

    for row in rows {
        let mut found: Vec<Class> = Vec::new();

        for repo in row.repos() {
            if let Some(cfg) = queues.get(repo) {
                found.push(queue_class(cfg, row)?);
            }
        }

        classes.insert(row, found.into_iter().min_by_key(|ch| ch.rank));
    }

    Some(classes)
}

/// The tab-separated lines of the ranked rows, then the cache's notes.
fn render_ranked(ranked: &[Ranked], notes: &[String]) -> String {
    let mut out = String::new();

    if ranked.is_empty() {
        out.push_str("nothing assigned to you\n");
    }

    for result in ranked {
        let status = if result.ready {
            "ready"
        } else {
            result.row.status.as_str()
        };
        let fields = [
            result.rank.to_string(),
            status.to_owned(),
            result.key.clone(),
            result.row.title.clone(),
            result.reasons.join(", "),
        ];

        out.push_str(&fields.join("\t"));
        out.push('\n');
    }

    for count in notes {
        out.push_str("note: ");
        out.push_str(count);
        out.push('\n');
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    struct Fake(&'static str);

    impl Git for Fake {
        fn head(&self, _: &Path) -> String {
            String::new()
        }

        fn changed(&self, _: &Path) -> Vec<String> {
            Vec::new()
        }

        fn toplevel(&self, _: &Path) -> Option<std::path::PathBuf> {
            None
        }

        fn show(&self, _: &Path, _: &str) -> Option<String> {
            Some(self.0.to_owned())
        }
    }

    fn root(cache: &str) -> (tempfile::TempDir, Env) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_path_buf();

        std::fs::create_dir_all(root.join(".overbridge")).unwrap();
        std::fs::write(root.join(".overbridge/worklist.json"), cache).unwrap();
        std::fs::write(
            root.join("repos.toml"),
            "[repos.app]\nurl = \"u\"\ndefault_branch = \"main\"\n",
        )
        .unwrap();

        let env = Env {
            cwd: root.clone(),
            root,
            name: None,
        };

        (dir, env)
    }

    const ROWS: &str = r#"{"rows":[
        {"repo":"app","id":"1","title":"slow one","url":"u","status":"todo","labels":["slow"],"blockedBy":[],"updatedAt":"2026-01-01"},
        {"repo":"app","id":"2","title":"plain","url":"u","status":"todo","labels":[],"blockedBy":[],"updatedAt":"2026-01-02"}
    ],"notes":[]}"#;

    #[test]
    fn a_label_rule_moves_a_row_down_a_class() {
        let (_d, env) = root(ROWS);
        let config = "version: 1\ncheck-queue:\n  priority-rules:\n    - priority: low\n      label: ^slow$\n";

        assert_eq!(
            show(&env, &Fake(config)),
            Ok(
                "1\tready\tapp#2\tplain\tready, class normal\n2\tready\tapp#1\tslow one\tready, class low\n"
                    .to_owned()
            )
        );
    }

    #[test]
    fn rows_sharing_a_key_keep_their_own_class() {
        let (_d, env) = root(
            r#"{"rows":[
            {"repo":"app","id":"1","title":"slow one","url":"u","status":"todo","labels":["slow"],"blockedBy":[],"updatedAt":"2026-01-02"},
            {"repo":"app","id":"1","title":"plain","url":"u","status":"todo","labels":[],"blockedBy":[],"updatedAt":"2026-01-01"}
        ],"notes":[]}"#,
        );
        let config = "version: 1\ncheck-queue:\n  priority-rules:\n    - priority: low\n      label: ^slow$\n";

        assert_eq!(
            show(&env, &Fake(config)),
            Ok(
                "1\tready\tapp#1\tplain\tready, class normal\n2\tready\tapp#1\tslow one\tready, class low\n"
                    .to_owned()
            )
        );
    }

    #[test]
    fn an_empty_or_missing_cache_says_so() {
        let (_d, env) = root("not json");

        assert_eq!(
            show(&env, &Fake("")),
            Ok("nothing assigned to you\n".to_owned())
        );
    }

    #[test]
    fn a_pattern_regress_cannot_compile_ranks_without_classes() {
        let (_d, env) = root(ROWS);
        let config = "version: 1\ncheck-queue:\n  priority-rules:\n    - priority: low\n      label: \"(\"\n";

        let text = show(&env, &Fake(config)).unwrap();

        assert!(
            text.starts_with("1\tready\tapp#1\tslow one\tready\n2\tready\tapp#2\tplain\tready\n"),
            "{text}"
        );
        assert!(text.ends_with(&format!("{QUEUES_NOTE}\n")), "{text}");
    }

    #[test]
    fn a_cache_only_javascript_reads_fails_the_command() {
        for text in [
            r#"{"rows":[{"repo":"app","id":"\ud800","title":"t","url":"u","status":"todo","labels":[],"blockedBy":[],"updatedAt":"x"}],"notes":[]}"#,
            r#"{"rows":[{"repo":"app","id":"1","title":"t","url":"u","status":"todo","labels":[],"blockedBy":[],"updatedAt":"x","priority":1e999}],"notes":[]}"#,
        ] {
            let (_dir, env) = root(text);

            assert!(show(&env, &Fake("")).is_err(), "{text}");
        }
    }

    #[test]
    fn a_float_priority_outranks_a_label_and_prints_as_javascript() {
        let (_dir, env) = root(
            r#"{"rows":[
            {"repo":"app","id":"1","title":"label p1","url":"u","status":"todo","labels":["p1"],"blockedBy":[],"updatedAt":"2026-01-01"},
            {"repo":"app","id":"2","title":"half","url":"u","status":"todo","labels":[],"blockedBy":[],"priority":0.5,"updatedAt":"2026-01-02"}
        ],"notes":[]}"#,
        );

        assert_eq!(
            show(&env, &Fake("")),
            Ok(
                "1\tready\tapp#2\thalf\tready, priority p0.5, class normal\n2\tready\tapp#1\tlabel p1\tready, priority p1, class normal\n"
                    .to_owned()
            )
        );
    }
}
