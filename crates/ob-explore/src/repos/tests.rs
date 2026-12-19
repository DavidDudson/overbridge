use pretty_assertions::assert_eq;

use super::{read_selected, repo_names, write_selected};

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
fn the_pick_is_remembered_across_starts() {
    let made = tempfile::tempdir();
    let dir = made
        .as_ref()
        .map_or_default(|held| held.path().to_path_buf());

    assert_eq!(read_selected(&dir), None);

    write_selected(&dir, "alpha");

    assert_eq!(read_selected(&dir), Some("alpha".to_owned()));
    assert_eq!(
        std::fs::read_to_string(dir.join("explore.json")).unwrap_or_default(),
        "{\"repo\":\"alpha\"}\n"
    );
}
