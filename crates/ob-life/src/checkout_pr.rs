//! What `checkout` asks GitHub: which PR a selector names, the stack it sits in, and `gh stack`'s pull of every layer
//! (`parsePrRef`, `prInfo` and `prForBranch` of `src/git.ts`, `remoteStack` and `hasGhStack` of `src/stack.ts`).

use std::path::Path;
use std::process::Command;
use std::time::Duration;

use ob_spawn::{Captured, capture};
use ob_stacks::{Layer, Stack};
use serde_json::Value;

use crate::failure::Failure;

/// How long a `gh` call may run: `RUN_TIMEOUT_MS` of `src/util.ts`.
const GH_LIMIT: Duration = Duration::from_mins(15);

/// The query that names the stack a PR is in.
const STACK_QUERY: &str = "query($owner: String!, $name: String!, $number: Int!) {
  repository(owner: $owner, name: $name) {
    pullRequest(number: $number) {
      stack { number baseRefName entries(first: 100) { nodes { position pullRequest { number headRefName } } } }
    }
  }
}";

/// What `gh pr view` says of the PR a selector names.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct PrInfo {
    pub(crate) number: u64,
    pub(crate) url: String,
    pub(crate) head: String,
    pub(crate) cross_repository: bool,
}

/// Whether `text` is one or more ASCII digits.
fn is_number(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit())
}

/// Whether JavaScript's `.` stops at `letter`.
const fn ends_line(letter: char) -> bool {
    matches!(letter, '\n' | '\r' | '\u{2028}' | '\u{2029}')
}

/// `parsePrRef`: the number of `#12` or `pr:12`, or a PR URL as it is; none for a branch name.
pub(crate) fn parse_pr_ref(reference: &str) -> Option<String> {
    let number = reference.strip_prefix('#').or_else(|| {
        let (head, tail) = reference.split_at_checked(3)?;

        head.eq_ignore_ascii_case("pr:").then_some(tail)
    });

    if let Some(digits) = number.filter(|digits| is_number(digits)) {
        return Some(digits.to_owned());
    }
    let rest = reference
        .strip_prefix("https://")
        .or_else(|| reference.strip_prefix("http://"))?;
    let is_pull = rest.match_indices("/pull/").any(|(at, _found)| {
        let before = rest.get(..at).unwrap_or_default();
        let after = rest.get(at..).and_then(|tail| tail.strip_prefix("/pull/"));

        !before.is_empty()
            && !before.contains(ends_line)
            && after
                .and_then(|text| text.bytes().next())
                .is_some_and(|byte| byte.is_ascii_digit())
    });

    is_pull.then(|| reference.to_owned())
}

/// `gh` (and its `stack` extension) run in one worktree, with the `PATH` the command was given.
pub(crate) struct Gh<'gh> {
    pub(crate) var: &'gh dyn Fn(&str) -> Option<String>,
    pub(crate) dir: &'gh Path,
}

impl Gh<'_> {
    /// `run`: what `gh` printed, or none when it could not run.
    pub(crate) fn run(&self, args: &[&str]) -> std::io::Result<Captured> {
        let mut gh = Command::new("gh");
        gh.args(args).current_dir(self.dir);

        if let Some(path) = (self.var)("PATH") {
            gh.env("PATH", path);
        }

        capture(&mut gh, GH_LIMIT)
    }

    /// `must`: `gh`'s trimmed stdout, or the failure worded as TypeScript words it.
    fn must(&self, args: &[&str]) -> Result<String, Failure> {
        let failed =
            |detail: &str| Failure::say(format!("`gh {}` failed:\n{detail}", args.join(" ")));

        match self.run(args) {
            Ok(done) if done.success => Ok(done.stdout),
            Ok(done) => Err(failed(if done.stderr.is_empty() {
                &done.stdout
            } else {
                &done.stderr
            })),
            Err(why) => Err(failed(&why.to_string())),
        }
    }

    /// `prInfo`: the PR `selector` names.
    pub(crate) fn pr_info(&self, selector: &str) -> Result<PrInfo, Failure> {
        let text = self.must(&[
            "pr",
            "view",
            selector,
            "--json",
            "number,url,headRefName,isCrossRepository",
        ])?;
        let reply: Value = serde_json::from_str(&text)
            .map_err(|fault| Failure::say(format!("gh pr view: {fault}")))?;
        let word = |key: &str| reply.get(key).and_then(Value::as_str).map(str::to_owned);

        Ok(PrInfo {
            number: reply
                .get("number")
                .and_then(Value::as_u64)
                .ok_or_else(|| Failure::say("gh pr view: no PR number"))?,
            url: word("url").unwrap_or_default(),
            head: word("headRefName").unwrap_or_default(),
            cross_repository: reply
                .get("isCrossRepository")
                .and_then(Value::as_bool)
                .unwrap_or(false),
        })
    }

    /// `prForBranch`: the number of the open PR for `branch`.
    pub(crate) fn pr_for_branch(&self, branch: &str) -> Option<u64> {
        let done = self
            .run(&["pr", "view", branch, "--json", "number"])
            .ok()
            .filter(|done| done.success)?;

        serde_json::from_str::<Value>(&done.stdout)
            .ok()?
            .get("number")
            .and_then(Value::as_u64)
    }

    /// `remoteStack`: the GitHub stack PR `number` belongs to. An error reads as not stacked.
    pub(crate) fn remote_stack(&self, number: u64) -> Option<Stack> {
        // `gh api` fills `{owner}` and `{repo}` in from the worktree's remote
        let [owner, name] = [("owner", "owner"), ("name", "repo")]
            .map(|(field, placeholder)| format!("{field}={{{placeholder}}}"));
        let number_arg = format!("number={number}");
        let query = format!("query={STACK_QUERY}");
        let done = self
            .run(&[
                "api",
                "graphql",
                "-F",
                &owner,
                "-F",
                &name,
                "-F",
                &number_arg,
                "-f",
                &query,
            ])
            .ok()
            .filter(|done| done.success)?;
        let reply: Value = serde_json::from_str(&done.stdout).ok()?;
        let stack = reply
            .pointer("/data/repository/pullRequest/stack")
            .filter(|found| !found.is_null())?;
        let mut nodes: Vec<&Value> = stack
            .pointer("/entries/nodes")?
            .as_array()?
            .iter()
            .collect();
        nodes.sort_by_key(|node| node.get("position").and_then(Value::as_i64));
        let layers = nodes
            .iter()
            .map(|node| {
                Some(Layer {
                    branch: node
                        .pointer("/pullRequest/headRefName")?
                        .as_str()?
                        .to_owned(),
                    pr: node.pointer("/pullRequest/number").and_then(Value::as_u64),
                })
            })
            .collect::<Option<Vec<_>>>()?;

        Some(Stack {
            number: stack.get("number").and_then(Value::as_u64),
            trunk: stack.get("baseRefName")?.as_str()?.to_owned(),
            layers,
        })
    }

    /// `hasGhStack`: whether the `gh stack` extension is installed.
    pub(crate) fn has_stack(&self) -> bool {
        self.run(&["stack", "--version"])
            .is_ok_and(|done| done.success)
    }

    /// `gh stack init <branches>`: a local stack of one layer per branch, adopting those that exist.
    pub(crate) fn stack_init(&self, branches: &[String]) -> Result<(), Failure> {
        let mut args = vec!["stack", "init"];

        args.extend(branches.iter().map(String::as_str));

        self.must(&args).map(drop)
    }

    /// `gh stack checkout <url>`, which pulls every layer of the stack `url` is in.
    pub(crate) fn stack_checkout(&self, url: &str) -> Result<(), Failure> {
        self.must(&["stack", "checkout", url]).map(drop)
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    #[rstest]
    #[case("#12", Some("12"))]
    #[case("pr:7", Some("7"))]
    #[case("PR:7", Some("7"))]
    #[case("#", None)]
    #[case("#1a", None)]
    #[case("#12\n", None)]
    #[case("pr:", None)]
    #[case("feat/12-x", None)]
    #[case("https://github.com/o/r/pull/5", Some("https://github.com/o/r/pull/5"))]
    #[case("http://h/pull/5/files", Some("http://h/pull/5/files"))]
    #[case("https://github.com/o/r/pull/x", None)]
    #[case("https:///pull/5", None)]
    #[case("ftp://h/pull/5", None)]
    fn selectors_are_read_as_typescript_reads_them(
        #[case] reference: &str,
        #[case] want: Option<&str>,
    ) {
        assert_eq!(parse_pr_ref(reference).as_deref(), want);
    }
}
