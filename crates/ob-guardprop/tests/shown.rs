//! A decision a person confirmed in a frontend (`apply-shown`, `reject-shown`) is bound to the diff they read.

use std::error::Error;
use std::fs;
use std::path::Path;

use ob_guardprop::{Env, PatchCache, open, run, shown_digest};
use pretty_assertions::assert_eq;

type Res<Item> = Result<Item, Box<dyn Error>>;

const ID: &str = "aaabbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const BEFORE: &str = "guard:\n  read-paths:\n    - /srv/docs\n";
const AFTER: &str = "guard:\n  read-paths:\n    - /srv/docs\n    - /srv/more\n";
const PATCH: &str = "--- a/config.yml\n+++ b/config.yml\n@@ -1,3 +1,4 @@\n guard:\n   read-paths:\n     - /srv/docs\n+    - /srv/more\n";

const fn never(_question: &str) -> bool {
    false
}

fn fixed_id() -> String {
    ID.to_owned()
}

fn world(dir: &Path) -> Res<()> {
    let proposals = dir.join("meta").join("proposals");

    fs::create_dir_all(&proposals)?;
    fs::write(dir.join("config.yml"), BEFORE)?;
    let stored = serde_json::json!({
        "v": 1, "id": ID, "ws": "beta", "why": "allow docs reads", "status": "drafted",
        "createdAt": 1_799_999_400_000_i64, "patch": PATCH, "draftedBy": "admin1",
    });
    fs::write(proposals.join(format!("{ID}.json")), stored.to_string())?;

    Ok(())
}

fn call(dir: &Path, under_agent: bool, words: &[&str]) -> Res<(i32, String)> {
    let (meta, config) = (dir.join("meta"), dir.join("config.yml"));
    let env = Env {
        vocabulary: ob_provider_all::PROVIDERS.vocabulary(),
        meta: &meta,
        config_file: &config,
        now_ms: 1_800_000_000_000,
        ws: None,
        admin: false,
        under_agent,
        interactive: false,
        confirm: never,
        new_id: fixed_id,
    };
    let argv: Vec<String> = words.iter().map(|word| (*word).to_owned()).collect();
    let reply = run(&argv, &env).ok_or("a served word replies")?;

    Ok((reply.code, format!("{}{}", reply.stdout, reply.stderr)))
}

fn digest(dir: &Path) -> Res<String> {
    let (meta, config) = (dir.join("meta"), dir.join("config.yml"));
    let env = Env {
        vocabulary: ob_provider_all::PROVIDERS.vocabulary(),
        meta: &meta,
        config_file: &config,
        now_ms: 0,
        ws: None,
        admin: false,
        under_agent: false,
        interactive: false,
        confirm: never,
        new_id: fixed_id,
    };

    Ok(shown_digest(&env, "aaab")?)
}

#[test]
fn the_diff_a_person_read_is_applied_and_nothing_else() -> Res<()> {
    let dir = tempfile::tempdir()?;
    world(dir.path())?;
    let stale = "0".repeat(64);

    let (code, text) = call(dir.path(), false, &["apply-shown", "aaab", &stale])?;
    assert_eq!(
        (code, text.trim()),
        (1, "the proposal changed since it was shown: look again")
    );
    assert_eq!(fs::read_to_string(dir.path().join("config.yml"))?, BEFORE);

    let (code, _text) = call(
        dir.path(),
        false,
        &["apply-shown", "aaab", &digest(dir.path())?],
    )?;
    assert_eq!(code, 0);
    assert_eq!(fs::read_to_string(dir.path().join("config.yml"))?, AFTER);

    Ok(())
}

#[test]
fn an_agent_cannot_decide_even_with_the_digest() -> Res<()> {
    let dir = tempfile::tempdir()?;
    world(dir.path())?;

    let (code, _text) = call(
        dir.path(),
        true,
        &["apply-shown", "aaab", &digest(dir.path())?],
    )?;

    assert_eq!(code, 77);
    assert_eq!(fs::read_to_string(dir.path().join("config.yml"))?, BEFORE);

    Ok(())
}

#[test]
fn a_frontend_lists_an_open_proposal_with_the_digest_that_applies_it() -> Res<()> {
    let dir = tempfile::tempdir()?;
    world(dir.path())?;
    let (meta, config) = (dir.path().join("meta"), dir.path().join("config.yml"));

    let cache = PatchCache::default();

    let listed = open(
        &meta,
        &config,
        &cache,
        ob_provider_all::PROVIDERS.vocabulary(),
    );
    assert_eq!(
        open(
            &meta,
            &config,
            &cache,
            ob_provider_all::PROVIDERS.vocabulary()
        ),
        listed
    );
    let [found] = listed.as_slice() else {
        return Err("one open proposal".into());
    };

    assert_eq!(
        (found.why.as_str(), found.blocked.as_deref()),
        ("allow docs reads", None)
    );
    assert!(found.diff.contains("+    - /srv/more"), "{}", found.diff);
    let (code, _text) = call(dir.path(), false, &["apply-shown", ID, &found.digest])?;
    assert_eq!(code, 0);
    assert_eq!(
        open(
            &meta,
            &config,
            &cache,
            ob_provider_all::PROVIDERS.vocabulary()
        ),
        []
    );

    Ok(())
}

#[test]
fn a_shown_rejection_settles_the_proposal_and_leaves_the_config() -> Res<()> {
    let dir = tempfile::tempdir()?;
    world(dir.path())?;

    let (code, text) = call(
        dir.path(),
        false,
        &["reject-shown", "aaab", &digest(dir.path())?],
    )?;

    assert_eq!((code, text.trim()), (0, "rejected aaabbbbb"));
    assert_eq!(fs::read_to_string(dir.path().join("config.yml"))?, BEFORE);
    let (_code, again) = call(
        dir.path(),
        false,
        &["reject-shown", "aaab", &digest(dir.path())?],
    )?;
    assert_eq!(again.trim(), "proposal aaabbbbb is already rejected");

    Ok(())
}

#[test]
fn a_read_only_config_takes_no_draft() -> Res<()> {
    let dir = tempfile::tempdir()?;
    world(dir.path())?;
    let config = dir.path().join("config.yml");
    let mut perms = fs::metadata(&config)?.permissions();
    perms.set_readonly(true);
    fs::set_permissions(&config, perms)?;

    let (code, text) = call(dir.path(), false, &["draft", "aaab", "--diff", PATCH])?;

    assert_eq!(code, 1, "{text}");
    assert!(text.contains("read-only, so nothing was saved"), "{text}");
    assert!(text.contains("+    - /srv/more"), "{text}");

    Ok(())
}

#[test]
fn a_read_only_config_asks_for_the_change_at_its_source() -> Res<()> {
    let dir = tempfile::tempdir()?;
    world(dir.path())?;
    let config = dir.path().join("config.yml");
    let mut perms = fs::metadata(&config)?.permissions();
    perms.set_readonly(true);
    fs::set_permissions(&config, perms)?;
    let seen = digest(dir.path())?;
    let applied: &[&str] = &["apply-shown", "aaab", &seen];
    let shown: &[&str] = &["show", "aaab"];

    for (words, want) in [(applied, 1), (shown, 0)] {
        let (code, text) = call(dir.path(), false, words)?;

        assert_eq!(code, want, "{words:?}: {text}");
        assert!(text.contains("source that generates the file"), "{text}");
        assert!(text.contains("+    - /srv/more"), "{text}");
        assert!(text.contains("guard reject aaabbbbb"), "{text}");
        assert!(!text.contains("guard apply"), "{text}");
    }
    assert_eq!(fs::read_to_string(&config)?, BEFORE);

    Ok(())
}
