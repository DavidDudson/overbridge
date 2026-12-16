//! gh-stack catalogs, as `displayStacks` in `src/stack.ts` reads them.

use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

/// One stack: its PR number, trunk and layers, bottom first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stack {
    pub number: Option<u64>,
    pub trunk: String,
    pub layers: Vec<Layer>,
}

/// One branch of a stack and its PR.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Layer {
    pub branch: String,
    pub pr: Option<u64>,
}

impl Stack {
    /// The JSON `status --json` shows: `number` and a layer's `pr` only when set.
    #[must_use]
    pub fn to_json(&self) -> Value {
        let mut obj = Map::new();

        if let Some(name) = self.number {
            obj.insert("number".to_owned(), name.into());
        }
        obj.insert("trunk".to_owned(), self.trunk.clone().into());
        let layers = self
            .layers
            .iter()
            .map(|line| {
                let mut module = Map::new();
                module.insert("branch".to_owned(), line.branch.clone().into());
                if let Some(pr) = line.pr {
                    module.insert("pr".to_owned(), pr.into());
                }
                Value::Object(module)
            })
            .collect();
        obj.insert("layers".to_owned(), Value::Array(layers));

        Value::Object(obj)
    }

    /// The stack with `branch` as a layer.
    #[must_use]
    pub fn has(&self, branch: &str) -> bool {
        self.layers.iter().any(|line| line.branch == branch)
    }
}

/// The stack of `stacks` holding `branch`.
#[must_use]
pub fn containing<'a>(stacks: &'a [Stack], branch: &str) -> Option<&'a Stack> {
    if branch.is_empty() {
        return None;
    }

    stacks.iter().find(|string| string.has(branch))
}

/// Every stack in the catalogs of bare repo `bare`, a stack listed twice once. None when TypeScript must judge:
/// a catalog or folder that cannot be read, or one whose shape is not the one gh-stack writes.
#[must_use]
pub fn read_stacks(bare: &Path) -> Option<Vec<Stack>> {
    let mut all = Vec::new();

    for path in catalog_paths(bare)? {
        match std::fs::read_to_string(&path) {
            Ok(text) => all.extend(parse_catalog(&text)?),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => return None,
        }
    }
    let key = |string: &Stack| {
        string
            .layers
            .iter()
            .map(|line| line.branch.as_str())
            .collect::<Vec<_>>()
            .join("\0")
    };
    let mut seen = Vec::new();

    Some(
        all.into_iter()
            .filter(|string| {
                let key_k = key(string);
                let fresh = !seen.contains(&key_k);
                seen.push(key_k);
                fresh
            })
            .collect(),
    )
}

/// Each live worktree's catalog, then the shared one.
fn catalog_paths(bare: &Path) -> Option<Vec<PathBuf>> {
    let admin = bare.join("worktrees");
    let mut names: Vec<String> = match std::fs::read_dir(&admin) {
        Ok(rd) => rd
            .map(|err| err.ok().and_then(|err| err.file_name().into_string().ok()))
            .collect::<Option<_>>()?,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(_) => return None,
    };
    names.sort();
    let mut paths: Vec<PathBuf> = names
        .iter()
        .filter(|work| {
            let dir = admin.join(work);

            // only a folder known to be gone drops a worktree; an unreadable gitdir keeps it
            std::fs::read_to_string(dir.join("gitdir"))
                .map_or(true, |group| dir.join(group.trim()).exists())
        })
        .map(|work| admin.join(work).join("gh-stack"))
        .collect();
    paths.push(bare.join("gh-stack"));

    Some(paths)
}

fn parse_catalog(text: &str) -> Option<Vec<Stack>> {
    let file: Value = serde_json::from_str(text).ok()?;
    let stacks = match file.get("stacks") {
        None | Some(Value::Null) => return Some(Vec::new()),
        Some(Value::Array(arg)) => arg,
        Some(_) => return None,
    };

    stacks.iter().map(parse_stack).collect()
}

fn parse_stack(string: &Value) -> Option<Stack> {
    let number = match string.get("number") {
        None | Some(Value::Null) => None,
        Some(value) => match value.as_u64() {
            Some(0) => None,
            Some(name) => Some(name),
            None => return None,
        },
    };
    let trunk = match string.get("trunk").and_then(|item| item.get("branch")) {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(byte)) => byte.clone(),
        Some(_) => return None,
    };
    let layers = match string.get("branches") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(arg)) => arg.iter().map(parse_layer).collect::<Option<_>>()?,
        Some(_) => return None,
    };

    Some(Stack {
        number,
        trunk,
        layers,
    })
}

fn parse_layer(byte: &Value) -> Option<Layer> {
    let branch = byte.get("branch")?.as_str()?.to_owned();
    let pr = match byte.get("pullRequest").and_then(|part| part.get("number")) {
        None | Some(Value::Null) => None,
        Some(value) => Some(value.as_u64()?),
    };

    Some(Layer { branch, pr })
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    const CATALOG: &str = r#"{"stacks":[{"number":724,"trunk":{"branch":"main"},"branches":[{"branch":"a","pullRequest":{"number":724}},{"branch":"b"}]}]}"#;

    #[test]
    fn a_catalog_reads_into_stacks_with_optional_prs() {
        let stacks = parse_catalog(CATALOG);

        assert_eq!(
            stacks,
            Some(vec![Stack {
                number: Some(724),
                trunk: "main".to_owned(),
                layers: vec![
                    Layer {
                        branch: "a".to_owned(),
                        pr: Some(724)
                    },
                    Layer {
                        branch: "b".to_owned(),
                        pr: None
                    }
                ],
            }])
        );
    }

    #[test]
    fn json_omits_what_is_unset() {
        let stack = parse_catalog(CATALOG).and_then(|mut string| string.pop());

        assert_eq!(
            stack.map(|string| string.to_json().to_string()),
            Some(r#"{"number":724,"trunk":"main","layers":[{"branch":"a","pr":724},{"branch":"b"}]}"#.to_owned())
        );
    }

    #[test]
    fn an_odd_shape_is_left_to_typescript() {
        assert_eq!(parse_catalog("not json"), None);
        assert_eq!(parse_catalog(r#"{"stacks":{}}"#), None);
        assert_eq!(
            parse_catalog(r#"{"stacks":[{"branches":[{"branch":3}]}]}"#),
            None
        );
    }

    fn bare_with(worktree_catalog: bool, gitdir: Option<&str>) -> tempfile::TempDir {
        let bare = tempfile::tempdir().unwrap();
        let wt = bare.path().join("worktrees").join("w1");
        std::fs::create_dir_all(&wt).unwrap();
        if worktree_catalog {
            std::fs::write(wt.join("gh-stack"), CATALOG).unwrap();
        }
        if let Some(group) = gitdir {
            std::fs::write(wt.join("gitdir"), group).unwrap();
        }

        bare
    }

    #[test]
    fn a_stack_listed_in_two_catalogs_appears_once() {
        let bare = bare_with(true, None);
        std::fs::write(bare.path().join("gh-stack"), CATALOG).unwrap();

        assert_eq!(read_stacks(bare.path()).map(|string| string.len()), Some(1));
    }

    #[test]
    fn a_worktree_whose_folder_is_gone_claims_nothing() {
        let bare = bare_with(true, Some("/nonexistent/worktree/.git\n"));

        assert_eq!(read_stacks(bare.path()), Some(vec![]));
    }
}
