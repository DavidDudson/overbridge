use pretty_assertions::assert_eq;

use super::{initial_selection, repo_names};

#[test]
fn repos_come_sorted_and_a_missing_file_has_none() {
    let made = tempfile::tempdir();
    let dir = made
        .as_ref()
        .map_or_default(|held| held.path().to_path_buf());

    assert_eq!(repo_names(&dir), Vec::<String>::new());

    std::fs::write(
        dir.join("repos.toml"),
        "[repos.zeta]\nurl = \"u\"\n[repos.alpha]\nurl = \"v\"\ndefault_branch = \"dev\"\n",
    )
    .unwrap_or_default();

    assert_eq!(
        repo_names(&dir),
        vec!["alpha".to_owned(), "zeta".to_owned()]
    );
}

#[test]
fn a_pane_starts_on_the_open_repo_and_reads_no_file() {
    let repos: Vec<String> = ["a", "b", "c"].map(str::to_owned).to_vec();
    let table: [(&[String], Option<&str>, usize); 4] = [
        (&repos, None, 0),
        (&repos, Some("c"), 2),
        (&repos, Some("gone"), 0),
        (&[], Some("a"), 0),
    ];

    for (list, open, want) in table {
        assert_eq!(initial_selection(list, open), want, "{open:?}");
    }
}
