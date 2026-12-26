//! Who `gh` is signed in as and a repo's settings, kept per account in `values.json` so commands stop re-reading them.

use serde_json::Value;

use crate::worklist_values::Values;

const TTL_MS: i64 = 3_600_000;

type Vars<'vars> = &'vars dyn Fn(&str) -> Option<String>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Repo {
    pub owner: String,
    pub default_branch: String,
    /// The signed-in user's role, empty when GitHub gave none.
    pub permission: String,
}

fn user_key(values: &Values, vars: Vars<'_>) -> String {
    format!("gh:user:{}", values.account_stamp(vars))
}

/// The login. `fetch` gets the `gh` arguments and returns what it printed; it runs only when the kept login is old.
pub fn login(
    values: &Values,
    vars: Vars<'_>,
    now: i64,
    fetch: impl FnOnce(&[&str]) -> Option<String>,
) -> Option<String> {
    values
        .cached(&user_key(values, vars), TTL_MS, now, || {
            fetch(&["api", "user", "--jq", ".login"]).filter(|line| !line.is_empty())
        })
        .filter(|line| !line.is_empty())
}

/// The kept login while young, for a caller that fetches without `gh`.
#[must_use]
pub fn kept_login(values: &Values, vars: Vars<'_>, now: i64) -> Option<String> {
    values
        .young(&user_key(values, vars), TTL_MS, now)
        .filter(|line| !line.is_empty())
}

pub fn keep_login(values: &Values, vars: Vars<'_>, now: i64, login: &str) {
    values.store(&user_key(values, vars), login, now);
}

/// `slug`'s settings, read with one `gh repo view` when the kept ones are old.
pub fn repo(
    values: &Values,
    vars: Vars<'_>,
    now: i64,
    slug: &str,
    fetch: impl FnOnce(&[&str]) -> Option<String>,
) -> Option<Repo> {
    let key = format!(
        "gh:repo:{}:{}",
        values.account_stamp(vars),
        slug.to_ascii_lowercase()
    );
    let kept = values.cached(&key, TTL_MS, now, || {
        fetch(&[
            "repo",
            "view",
            slug,
            "--json",
            "owner,defaultBranchRef,viewerPermission",
        ])
        .filter(|text| parse(text).is_some())
    })?;

    parse(&kept)
}

fn parse(text: &str) -> Option<Repo> {
    let value: Value = serde_json::from_str(text).ok()?;
    let at = |pointer: &str| {
        value
            .pointer(pointer)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned()
    };
    let owner = Some(at("/owner/login")).filter(|owner| !owner.is_empty())?;

    Some(Repo {
        owner,
        default_branch: at("/defaultBranchRef/name"),
        permission: at("/viewerPermission"),
    })
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use pretty_assertions::assert_eq;

    use super::*;

    const REPLY: &str =
        r#"{"owner":{"login":"me"},"defaultBranchRef":{"name":"main"},"viewerPermission":"ADMIN"}"#;

    #[test]
    fn a_repo_is_read_once_an_hour_and_an_unreadable_reply_is_not_kept() {
        let dir = tempfile::tempdir().unwrap();
        let values = Values::new(dir.path());
        let reads = Cell::new(0);
        let read = |now: i64, reply: &str| {
            repo(&values, &|_| None, now, "Me/App", |_| {
                reads.set(reads.get() + 1);
                Some(reply.to_owned())
            })
        };
        let want = Some(Repo {
            owner: "me".to_owned(),
            default_branch: "main".to_owned(),
            permission: "ADMIN".to_owned(),
        });

        assert_eq!(read(1_000, "nonsense"), None);
        assert_eq!(read(2_000, REPLY), want);
        assert_eq!(read(3_000, "nonsense"), want);
        assert_eq!(reads.get(), 2);
        assert_eq!(read(4_000_000, "nonsense"), want);
        assert_eq!(reads.get(), 3);
    }

    #[test]
    fn a_kept_login_serves_every_reader_until_it_is_old() {
        let dir = tempfile::tempdir().unwrap();
        let values = Values::new(dir.path());

        keep_login(&values, &|_| None, 1_000, "me");

        assert_eq!(kept_login(&values, &|_| None, 2_000), Some("me".to_owned()));
        assert_eq!(
            login(&values, &|_| None, 2_000, |_| None),
            Some("me".to_owned())
        );
        assert_eq!(kept_login(&values, &|_| None, 4_000_000), None);
    }
}
