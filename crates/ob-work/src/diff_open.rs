//! `overbridge diff open <file> --editor|--web`: open a file in the editor (`zed://file<abs>`) or at HEAD on GitHub, as `openFile` of `src/open-file.ts` does.
//!
//! A usage error, a flag it does not read and a path it would normalise stay with TypeScript, which words them.

use std::path::Path;
use std::process::{Command, Stdio};

use ob_cli::Env;

use crate::diff::absolute;
use crate::gh::owner_repo;
use crate::git::run as git_out;
use crate::{Exit, Io};

/// What opens a link: the desktop's opener, or a recorder in a test.
pub(crate) trait Opener {
    fn open(&self, url: &str);
}

/// `xdg-open` (`open` on macOS), detached; no opener installed is fine.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Desktop;

impl Opener for Desktop {
    fn open(&self, url: &str) {
        let opener = if cfg!(target_os = "macos") {
            "open"
        } else {
            "xdg-open"
        };

        Command::new(opener)
            .arg(url)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_or_default(drop);
    }
}

/// `encodeURIComponent`: everything but letters, digits and `-_.!~*'()` as upper-case `%XX` per UTF-8 byte.
fn encode(part: &str) -> String {
    part.bytes().fold(String::new(), |mut text, byte| {
        if byte.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&byte) {
            text.push(char::from(byte));
        } else {
            text.push('%');
            text.extend(
                [byte >> 4, byte & 15]
                    .into_iter()
                    .filter_map(|nibble| char::from_digit(u32::from(nibble), 16))
                    .map(|digit| digit.to_ascii_uppercase()),
            );
        }

        text
    })
}

fn encode_path(path: &str) -> String {
    path.split('/').map(encode).collect::<Vec<_>>().join("/")
}

/// The editor link of an absolute path.
pub(crate) fn editor_link(abs: &str) -> String {
    format!("zed://file{}", encode_path(abs))
}

/// The file at `sha` on GitHub; `rel` is from the repo root.
pub(crate) fn web_link(slug: &str, sha: &str, rel: &str) -> String {
    format!("https://github.com/{slug}/blob/{sha}/{}", encode_path(rel))
}

/// The web link of `abs`; None outside a GitHub checkout.
fn web_link_of(abs: &str) -> Option<Result<String, ()>> {
    let dir = Path::new(abs).parent()?;
    let read = |args: &[&str]| git_out(dir, args).filter(|text| !text.is_empty());
    let (Some(top), Some(sha), Some(slug)) = (
        read(&["rev-parse", "--show-toplevel"]),
        read(&["rev-parse", "HEAD"]),
        read(&["remote", "get-url", "origin"]).and_then(|url| owner_repo(&url)),
    ) else {
        return Some(Err(()));
    };
    // a root and a path that do not nest (a symlink) are TypeScript's `relative` to word
    let rel = Path::new(abs).strip_prefix(&top).ok()?.to_str()?;

    Some(Ok(web_link(&slug, &sha, rel)))
}

/// Run `diff open` with `args` (the words after it).
pub(crate) fn run(env: &Env, opener: &dyn Opener, args: &[&str], io: &mut Io<'_>) -> Exit {
    let (mut editor, mut web, mut paths) = (false, false, Vec::new());

    for arg in args {
        match *arg {
            "--editor" => editor = true,
            "--web" => web = true,
            flag if flag.starts_with('-') => return Exit::Fallback,
            path => paths.push(path),
        }
    }
    let ([path], true) = (paths.as_slice(), editor != web) else {
        return Exit::Fallback;
    };
    let Some(abs) = absolute(env, path) else {
        return Exit::Fallback;
    };

    if editor {
        opener.open(&editor_link(&abs));

        return Exit::Code(0);
    }

    match web_link_of(&abs) {
        None => Exit::Fallback,
        Some(Ok(url)) => {
            opener.open(&url);

            Exit::Code(0)
        }
        Some(Err(())) => {
            drop(writeln!(
                io.err,
                "overbridge: {abs} is not in a GitHub checkout"
            ));

            Exit::Code(1)
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    #[rstest]
    #[case("/home/u/a b/c.ts", "zed://file/home/u/a%20b/c.ts")]
    #[case("/w/é/x#1?.ts", "zed://file/w/%C3%A9/x%231%3F.ts")]
    #[case("/w/(a)!~*'.ts", "zed://file/w/(a)!~*'.ts")]
    fn the_editor_link_is_zed_plus_the_encoded_path(#[case] abs: &str, #[case] want: &str) {
        assert_eq!(editor_link(abs), want);
    }

    #[test]
    fn the_web_link_points_at_the_sha() {
        assert_eq!(
            web_link("o/r", "abc", "src/a (1).ts"),
            "https://github.com/o/r/blob/abc/src/a%20(1).ts"
        );
    }

    struct Record(RefCell<Vec<String>>);

    impl Opener for &Record {
        fn open(&self, url: &str) {
            self.0.borrow_mut().push(url.to_owned());
        }
    }

    fn env() -> Env {
        Env {
            root: "/r".into(),
            cwd: "/r/w/app".into(),
            name: Some("w".to_owned()),
        }
    }

    fn go(args: &[&str]) -> (Exit, Vec<String>, String) {
        let record = Record(RefCell::default());
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let exit = run(
            &env(),
            &&record,
            args,
            &mut Io {
                now_ms: 0,
                out: &mut out,
                err: &mut err,
            },
        );

        (
            exit,
            record.0.take(),
            String::from_utf8_lossy(&err).into_owned(),
        )
    }

    #[test]
    fn the_editor_opens_a_path_taken_from_the_working_folder() {
        assert_eq!(
            go(&["x/y.rs", "--editor"]),
            (
                Exit::Code(0),
                vec!["zed://file/r/w/app/x/y.rs".to_owned()],
                String::new()
            )
        );
    }

    #[rstest]
    #[case(&["--editor", "--web", "a"])]
    #[case(&["a"])]
    #[case(&["--editor"])]
    #[case(&["--editor", "a", "b"])]
    #[case(&["--editor", "--nope", "a"])]
    #[case(&["--editor", "../a"])]
    fn words_it_does_not_read_are_typescripts(#[case] args: &[&str]) {
        assert_eq!(go(args), (Exit::Fallback, Vec::new(), String::new()));
    }

    #[test]
    fn a_file_outside_a_github_checkout_is_refused() {
        assert_eq!(
            go(&["--web", "/nowhere-at-all/a.rs"]),
            (
                Exit::Code(1),
                Vec::new(),
                "overbridge: /nowhere-at-all/a.rs is not in a GitHub checkout\n".to_owned()
            )
        );
    }
}
