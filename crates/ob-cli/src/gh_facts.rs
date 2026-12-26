//! Who `gh` is signed in as and their role in a repo, kept per account in `values.json` so commands stop re-reading them.

use std::path::Path;

use crate::worklist_values::Values;

const TTL_MS: i64 = 3_600_000;

/// What `ship prepare` asks `gh` for the role.
pub const ROLE: [&str; 6] = [
    "repo",
    "view",
    "--json",
    "viewerPermission",
    "--jq",
    ".viewerPermission",
];

type Vars<'vars> = &'vars dyn Fn(&str) -> Option<String>;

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

/// The signed-in user's role in the repo checked out in `dir`, as `gh` resolves it there. `fetch` runs in
/// `dir` and only when the kept role is old.
pub fn role(
    values: &Values,
    vars: Vars<'_>,
    now: i64,
    dir: &Path,
    fetch: impl FnOnce(&[&str]) -> Option<String>,
) -> Option<String> {
    let key = format!("gh:role:{}:{}", values.account_stamp(vars), dir.display());

    values.cached(&key, TTL_MS, now, || {
        fetch(&ROLE).filter(|line| !line.is_empty())
    })
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn a_role_is_read_once_an_hour_and_an_empty_reply_is_not_kept() {
        let dir = tempfile::tempdir().unwrap();
        let values = Values::new(dir.path());
        let reads = Cell::new(0);
        let read = |now: i64, reply: &str| {
            role(&values, &|_| None, now, Path::new("/ws/app"), |_| {
                reads.set(reads.get() + 1);
                Some(reply.to_owned())
            })
        };
        let admin = Some("ADMIN".to_owned());

        assert_eq!(read(1_000, ""), None);
        assert_eq!(read(2_000, "ADMIN"), admin);
        assert_eq!(read(3_000, ""), admin);
        assert_eq!(reads.get(), 2);
        assert_eq!(read(4_000_000, ""), admin);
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
