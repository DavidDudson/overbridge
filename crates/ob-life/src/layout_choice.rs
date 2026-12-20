//! `overbridge layout choose <auto|compact|wide|clear>`: the layout every sidebar draws (`sidebar-layout.json` in the meta folder, which
//! `src/sidebar-layout-choice.ts` reads). A choice stays until `clear`, even when it equals the `repos.toml` setting (the view key's toggle removes it then; `layout choose` does not read the setting). `clear` removes the choice, so the `repos.toml` setting applies again.

use std::fs;
use std::path::Path;

use crate::Ctx;
use crate::failure::Failure;

const USAGE: &str = "usage: overbridge layout choose <auto|compact|wide|clear>";
const FILE: &str = "sidebar-layout.json";
const LAYOUTS: [&str; 3] = ["auto", "compact", "wide"];

/// Make `word` the choice in `meta`; what to say.
fn choose(meta: &Path, word: &str) -> Result<String, Failure> {
    let file = meta.join(FILE);

    if word == "clear" {
        return match fs::remove_file(&file) {
            Ok(()) => Ok("sidebar layout: back to the repos.toml setting".to_owned()),
            Err(gone) if gone.kind() == std::io::ErrorKind::NotFound => {
                Ok("sidebar layout: back to the repos.toml setting".to_owned())
            }
            Err(odd) => Err(Failure::say(odd.to_string())),
        };
    }
    if !LAYOUTS.contains(&word) {
        return Err(Failure::say(USAGE));
    }
    fs::create_dir_all(meta).map_err(|odd| Failure::say(odd.to_string()))?;
    ob_fs::write_atomic(&file, format!("\"{word}\"").as_bytes())
        .map_err(|odd| Failure::say(odd.to_string()))?;

    Ok(format!("sidebar layout: {word}"))
}

/// `overbridge layout choose`.
pub(crate) fn run(ctx: &mut Ctx<'_>, words: &[&str]) -> Result<(), Failure> {
    let [word] = words else {
        return Err(Failure::say(USAGE));
    };
    let said = choose(&ctx.env.meta(), word)?;

    drop(writeln!(ctx.out, "{said}"));

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    #[rstest]
    #[case("wide", "\"wide\"")]
    #[case("compact", "\"compact\"")]
    #[case("auto", "\"auto\"")]
    fn a_choice_is_the_json_string_the_sidebar_reads(
        #[case] word: &str,
        #[case] stored: &str,
    ) -> Result<(), Box<dyn std::error::Error>> {
        let meta = tempfile::tempdir()?;

        choose(meta.path(), word).map_err(|odd| odd.to_string())?;

        assert_eq!(fs::read_to_string(meta.path().join(FILE))?, stored);

        Ok(())
    }

    #[test]
    fn clear_removes_the_choice_and_an_odd_word_changes_nothing()
    -> Result<(), Box<dyn std::error::Error>> {
        let meta = tempfile::tempdir()?;

        choose(meta.path(), "wide").map_err(|odd| odd.to_string())?;
        assert!(choose(meta.path(), "huge").is_err());
        assert_eq!(fs::read_to_string(meta.path().join(FILE))?, "\"wide\"");
        choose(meta.path(), "clear").map_err(|odd| odd.to_string())?;
        assert!(!meta.path().join(FILE).exists());
        // clearing what is not there is fine
        assert!(choose(meta.path(), "clear").is_ok());

        Ok(())
    }
}
