//! `overbridge worklist show`: the ranked work list a Claude reads, from the cache `worklist.json`.
//!
//! The twin of `rank` in `src/pm/worklist.ts` and `showWorklist` in `src/worklist-run.ts`. Anything TypeScript derives more
//! from than this reads is left to it: a key that is not ASCII (JavaScript compares UTF-16 units), a registered repo
//! whose committed config this cannot judge, a root `owners` layer.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use ob_config::{ConfigError, RootLayers, load_root_layers, parse_yaml, resolve_config};
use serde_json::Value;

use crate::env::Env;
use crate::git::Git;

const STATUSES: [&str; 4] = ["todo", "in-progress", "blocked", "done"];

/// One cached work row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub repo: String,
    pub repos: Option<Vec<String>>,
    pub id: String,
    pub title: String,
    pub status: String,
    pub labels: Vec<String>,
    pub blocked_by: Vec<String>,
    pub parent: Option<String>,
    pub priority: Option<i64>,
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
            |r| r.iter().map(String::as_str).collect(),
        )
    }
}

/// `^[A-Z][A-Z0-9_]*-\d+$`
fn is_jira_key(id: &str) -> bool {
    let Some((head, tail)) = id.rsplit_once('-') else {
        return false;
    };
    let mut chars = head.chars();

    chars.next().is_some_and(|c| c.is_ascii_uppercase())
        && chars.all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
        && !tail.is_empty()
        && tail.bytes().all(|b| b.is_ascii_digit())
}

fn strings(v: Option<&Value>) -> Option<Vec<String>> {
    v?.as_array()?
        .iter()
        .map(|s| s.as_str().map(str::to_owned))
        .collect()
}

/// A field that may be absent: Ok(None) when it is, Ok(Some) when it is present and `f` reads it, Err when it is present and
/// `f` does not.
fn optional<T>(
    v: Option<&Value>,
    f: impl Fn(&Value) -> Option<T>,
) -> Result<Option<T>, Unreadable> {
    v.map_or(Ok(None), |v| f(v).map(Some).ok_or(Unreadable))
}

/// A present field of the wrong type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Unreadable;

/// `isWorkRow`: a row with every field present of its type, else None.
fn row_of(v: &Value) -> Option<Row> {
    let o = v.as_object()?;
    let text = |k: &str| o.get(k)?.as_str().map(str::to_owned);
    let status = text("status").filter(|s| STATUSES.contains(&s.as_str()))?;

    let priority = optional(o.get("priority"), Value::as_i64).ok()?;

    for k in ["parent", "epic", "epicTitle", "type"] {
        optional(o.get(k), |s| s.as_str().map(str::to_owned)).ok()?;
    }

    Some(Row {
        repo: text("repo")?,
        repos: optional(o.get("repos"), |r| strings(Some(r))).ok()?,
        id: text("id")?,
        title: text("title")?,
        status,
        labels: strings(o.get("labels"))?,
        blocked_by: strings(o.get("blockedBy"))?,
        parent: optional(o.get("parent"), |s| s.as_str().map(str::to_owned)).ok()?,
        priority,
        kind: optional(o.get("type"), |s| s.as_str().map(str::to_owned)).ok()?,
        updated_at: {
            text("url")?;
            text("updatedAt")?
        },
    })
}

/// The cache: its valid rows and its notes; empty for a missing or unusable file. None when a row is not one this
/// reads the same way as TypeScript.
fn read_cache(path: &Path) -> Option<(Vec<Row>, Vec<String>)> {
    let Ok(text) = std::fs::read_to_string(path) else {
        return Some((Vec::new(), Vec::new()));
    };
    let Ok(Value::Object(o)) = serde_json::from_str::<Value>(&text) else {
        return Some((Vec::new(), Vec::new()));
    };
    let (Some(Value::Array(rows)), Some(Value::Array(notes))) = (o.get("rows"), o.get("notes"))
    else {
        return Some((Vec::new(), Vec::new()));
    };
    let notes = notes
        .iter()
        .filter_map(|n| n.as_str().map(str::to_owned))
        .collect();
    let mut kept = Vec::new();

    for r in rows {
        // a priority that is not an i64 (a float) is a valid row this cannot hold; leave the cache to TypeScript
        if r.get("priority")
            .is_some_and(|p| p.is_number() && !p.is_i64())
        {
            return None;
        }

        kept.extend(row_of(r));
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
        .find(|c| c.get("default").and_then(Value::as_bool) == Some(true))
        .or_else(|| classes.first())
        .and_then(|c| c.get("name")?.as_str())
        .unwrap_or("")
        .to_owned()
}

fn class_info(config: &Value, name: &str) -> Class {
    let classes = classes_of(config);
    let named = |n: &str| {
        classes
            .iter()
            .position(|c| c.get("name").and_then(Value::as_str) == Some(n))
    };
    let at = named(name).unwrap_or_else(|| named(&default_class(config)).unwrap_or(0));

    Class {
        name: classes
            .get(at)
            .and_then(|c| c.get("name")?.as_str())
            .unwrap_or(name)
            .to_owned(),
        rank: at,
    }
}

/// Whether a rule pattern matches; None when the pattern does not compile here (TypeScript judges it).
fn matches(pattern: Option<&str>, values: &[&str]) -> Option<bool> {
    let Some(p) = pattern else {
        return Some(true);
    };
    let re = regress::Regex::new(p).ok()?;

    Some(values.iter().any(|v| re.find(v).is_some()))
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
        let pat = |k: &str| rule.get(k).and_then(Value::as_str);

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
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Some(HashMap::new()),
        Err(_) => return None,
    };
    let data: toml::Table = toml::from_str(&text).ok()?;
    let Some(toml::Value::Table(repos)) = data.get("repos") else {
        return Some(HashMap::new());
    };
    let layers = load_root_layers(&env.root.join("config.yml")).ok()?;

    // an owner layer applies by the repo's remote, which this does not read
    if layers
        .to_json()
        .get("owners")
        .and_then(Value::as_object)
        .is_none_or(|o| !o.is_empty())
    {
        return None;
    }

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
            Some(toml::Value::String(b)) if !b.is_empty() => Some(b.clone()),
            _ => git.symbolic_head(&bare),
        };
        let Some(branch) = branch else { continue };

        if let Some(config) = committed(git, &bare, &branch, name, &layers).ok()? {
            out.insert(name.clone(), config);
        }
    }

    Some(out)
}

/// TypeScript must judge this config.
struct Deferred;

/// `committedConfig`: Ok(None) is a config that does not load (no class).
fn committed(
    git: &dyn Git,
    bare: &Path,
    branch: &str,
    name: &str,
    layers: &RootLayers,
) -> Result<Option<Value>, Deferred> {
    let file = format!("{name}:overbridge.yml");
    let raw = match git.show(bare, &format!("origin/{branch}:overbridge.yml")) {
        Some(text) => match parse_yaml(&text, &file) {
            Ok(v) => Some(v),
            Err(ConfigError::Defer(_)) => return Err(Deferred),
            Err(_) => return Ok(None),
        },
        None => None,
    };

    match resolve_config(raw.as_ref(), Some(name), &file, layers, None) {
        Ok(config) => Ok(Some(config)),
        Err(ConfigError::Defer(_)) => Err(Deferred),
        Err(_) => Ok(None),
    }
}

struct Scored {
    row: Row,
    key: String,
    ready: bool,
    prio: i64,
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

fn priority_of(labels: &[String]) -> i64 {
    let mut best = 9;

    for raw in labels {
        let l = raw.to_lowercase();
        let n = match l.as_str() {
            "p0" => Some(0),
            "p1" => Some(1),
            "p2" => Some(2),
            "p3" => Some(3),
            _ => {
                let rest = l
                    .strip_prefix("priority")
                    .map(|r| r.trim_start_matches([':', '/', ' ', '-']));

                match rest {
                    Some("critical") => Some(0),
                    Some("high") => Some(1),
                    Some("medium") => Some(2),
                    Some("low") => Some(3),
                    _ => None,
                }
            }
        };

        if let Some(n) = n {
            best = best.min(n);
        }
    }

    best
}

fn rank(rows: &[Row], class_of: &dyn Fn(&Row) -> Option<Class>) -> Vec<Ranked> {
    let by_key: HashMap<String, &Row> = rows.iter().map(|r| (r.key(), r)).collect();
    let open: Vec<&Row> = rows.iter().filter(|r| r.status != "done").collect();
    let mut fan_out: HashMap<&str, usize> = HashMap::new();

    for r in &open {
        for b in &r.blocked_by {
            *fan_out.entry(b.as_str()).or_default() += 1;
        }
    }

    let mut scored: Vec<Scored> = open
        .iter()
        .map(|r| {
            let key = r.key();
            let ready = r.status == "todo"
                && r.blocked_by
                    .iter()
                    .all(|b| by_key.get(b).is_some_and(|x| x.status == "done"));
            let prio = r.priority.unwrap_or_else(|| priority_of(&r.labels));
            let class = class_of(r);
            let unblocks = fan_out.get(key.as_str()).copied().unwrap_or(0);
            let parent_busy = r
                .parent
                .as_ref()
                .is_some_and(|p| by_key.get(p).is_some_and(|x| x.status == "in-progress"));
            let first = if ready {
                "ready"
            } else if r.status == "in-progress" {
                "in progress"
            } else {
                "waiting on blockers"
            };
            let mut reasons = vec![first.to_owned()];

            if prio < 9 {
                reasons.push(format!("priority p{prio}"));
            }

            if let Some(c) = &class {
                reasons.push(format!("class {}", c.name));
            }

            if unblocks > 0 {
                reasons.push(format!("unblocks {unblocks}"));
            }

            if parent_busy {
                reasons.push("parent in progress".to_owned());
            }

            Scored {
                row: (*r).clone(),
                key,
                ready,
                prio,
                class_rank: class.map_or(usize::MAX, |c| c.rank),
                unblocks,
                parent_busy,
                reasons,
            }
        })
        .collect();

    scored.sort_by(|a, b| {
        b.ready
            .cmp(&a.ready)
            .then(a.prio.cmp(&b.prio))
            .then(a.class_rank.cmp(&b.class_rank))
            .then(b.unblocks.cmp(&a.unblocks))
            .then(b.parent_busy.cmp(&a.parent_busy))
            .then_with(|| a.row.updated_at.cmp(&b.row.updated_at))
            .then_with(|| a.key.cmp(&b.key))
    });

    scored
        .into_iter()
        .enumerate()
        .map(|(i, s)| Ranked {
            rank: i + 1,
            ready: s.ready,
            row: s.row,
            key: s.key,
            reasons: s.reasons,
        })
        .collect()
}

/// `overbridge worklist show`: the text TypeScript prints, or None to leave it to TypeScript.
pub fn show(env: &Env, git: &dyn Git, args: &[&str]) -> Option<String> {
    if !args.is_empty() {
        return None;
    }

    let (rows, notes) = read_cache(&env.meta().join("worklist.json"))?;
    let ascii = rows.iter().all(|r| {
        r.key().is_ascii() && r.updated_at.is_ascii() && r.blocked_by.iter().all(|b| b.is_ascii())
    });

    if !ascii {
        return None;
    }

    let names: HashSet<String> = rows
        .iter()
        .flat_map(|r| r.repos().into_iter().map(str::to_owned))
        .collect();
    let queues = if rows.is_empty() {
        HashMap::new()
    } else {
        load_queues(env, git, &names)?
    };
    // by row, not by key: two rows can share one (the same item on two boards) and differ in label or kind
    let mut classes: HashMap<*const Row, Option<Class>> = HashMap::new();

    for row in &rows {
        let mut found: Vec<Class> = Vec::new();

        for repo in row.repos() {
            if let Some(cfg) = queues.get(repo) {
                found.push(queue_class(cfg, row)?);
            }
        }

        classes.insert(row, found.into_iter().min_by_key(|c| c.rank));
    }

    let ranked = rank(&rows, &|r| {
        classes.get(&std::ptr::from_ref(r)).cloned().flatten()
    });

    let mut out = String::new();

    if ranked.is_empty() {
        out.push_str("nothing assigned to you\n");
    }

    for r in &ranked {
        let status = if r.ready {
            "ready"
        } else {
            r.row.status.as_str()
        };
        let fields = [
            r.rank.to_string(),
            status.to_owned(),
            r.key.clone(),
            r.row.title.clone(),
            r.reasons.join(", "),
        ];

        out.push_str(&fields.join("\t"));
        out.push('\n');
    }

    for n in &notes {
        out.push_str("note: ");
        out.push_str(n);
        out.push('\n');
    }

    Some(out)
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
            show(&env, &Fake(config), &[]),
            Some(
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
            show(&env, &Fake(config), &[]),
            Some(
                "1\tready\tapp#1\tplain\tready, class normal\n2\tready\tapp#1\tslow one\tready, class low\n"
                    .to_owned()
            )
        );
    }

    #[test]
    fn an_empty_or_missing_cache_says_so() {
        let (_d, env) = root("not json");

        assert_eq!(
            show(&env, &Fake(""), &[]),
            Some("nothing assigned to you\n".to_owned())
        );
    }

    #[test]
    fn a_pattern_regress_cannot_compile_is_left_to_typescript() {
        let (_d, env) = root(ROWS);
        let config = "version: 1\ncheck-queue:\n  priority-rules:\n    - priority: low\n      label: \"(\"\n";

        assert_eq!(show(&env, &Fake(config), &[]), None);
    }
}
