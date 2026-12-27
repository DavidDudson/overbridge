use std::path::{Path, PathBuf};

use ob_migrate::MIGRATIONS;
use ob_migrate::changelog::{ENTRIES, parse};
use pretty_assertions::assert_eq;

const PUBLISHED: &str = "https://daviddudson.github.io/overbridge/migrations/";
const SECTIONS: [&str; 4] = ["## Who is affected", "## Steps", "## Check", "## Go back"];

fn content() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../site/content")
}

#[test]
fn every_breaking_entry_links_an_upgrade_guide() {
    let unguided: Vec<_> = ENTRIES
        .iter()
        .filter_map(|(id, source)| Some((id, parse(source).ok()?)))
        .filter(|(_, entry)| entry.extra.breaking)
        .filter(|(_, entry)| {
            !entry.extra.docs.as_deref().is_some_and(|page| {
                page.starts_with("migrations/") && content().join(page).is_file()
            })
        })
        .map(|(id, _)| *id)
        .collect();

    assert_eq!(unguided, Vec::<&str>::new());
}

#[test]
fn every_migration_links_a_published_guide() {
    let missing: Vec<_> = MIGRATIONS
        .iter()
        .filter(|one| {
            !one.guide
                .strip_prefix(PUBLISHED)
                .map(|slug| format!("migrations/{}.md", slug.trim_end_matches('/')))
                .is_some_and(|page| content().join(page).is_file())
        })
        .map(|one| one.id)
        .collect();

    assert_eq!(missing, Vec::<&str>::new());
}

#[test]
fn every_guide_has_all_required_sections() -> std::io::Result<()> {
    let mut incomplete = Vec::new();

    for file in std::fs::read_dir(content().join("migrations"))? {
        let path = file?.path();
        if path.ends_with("_index.md") {
            continue;
        }
        let text = std::fs::read_to_string(&path)?;
        let lines: Vec<_> = text.lines().collect();

        if !SECTIONS.iter().all(|heading| lines.contains(heading)) {
            incomplete.push(path);
        }
    }

    assert_eq!(incomplete, Vec::<PathBuf>::new());

    Ok(())
}
