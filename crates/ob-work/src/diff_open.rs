//! `overbridge diff open <file> --editor|--web`: open a file in the editor (`zed://file<abs>`) or at HEAD on GitHub, as `openFile` of `src/open-file.ts` does.
//!
//! A usage error and a flag it does not know are worded as TypeScript words them, on stderr with exit status 1.

use std::path::Path;
use std::process::{Command, Stdio};

use ob_cli::Env;

use crate::diff::absolute;
use crate::gh::owner_repo;
use crate::git::run as git_out;
use crate::node_args::parse;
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

/// `path.relative(from, to)` of two absolute, normalised paths.
fn relative(from: &str, to: &str) -> String {
    let (from, to): (Vec<&str>, Vec<&str>) = (
        from.split('/').filter(|part| !part.is_empty()).collect(),
        to.split('/').filter(|part| !part.is_empty()).collect(),
    );
    let shared = from
        .iter()
        .zip(&to)
        .take_while(|(left, right)| left == right)
        .count();
    let ups = from.len().saturating_sub(shared);

    std::iter::repeat_n("..", ups)
        .chain(to.iter().skip(shared).copied())
        .collect::<Vec<_>>()
        .join("/")
}

/// The web link of `abs`; None outside a GitHub checkout.
fn web_link_of(abs: &str) -> Option<String> {
    let dir = Path::new(abs).parent()?;
    let read = |args: &[&str]| git_out(dir, args).filter(|text| !text.is_empty());
    let (Some(top), Some(sha), Some(slug)) = (
        read(&["rev-parse", "--show-toplevel"]),
        read(&["rev-parse", "HEAD"]),
        read(&["remote", "get-url", "origin"]).and_then(|url| owner_repo(&url)),
    ) else {
        return None;
    };

    Some(web_link(&slug, &sha, &relative(&top, abs)))
}

const USAGE: &str = "usage: overbridge diff open <file> --editor|--web";

fn refuse(io: &mut Io<'_>, message: &str) -> Exit {
    drop(writeln!(io.err, "overbridge: {message}"));

    Exit::Code(1)
}

/// Run `diff open` with `args` (the words after it).
pub(crate) fn run(env: &Env, opener: &dyn Opener, args: &[&str], io: &mut Io<'_>) -> Exit {
    let found = match parse(args, &["editor", "web"], &[]) {
        Ok(found) => found,
        Err(failure) => return refuse(io, &failure.0),
    };
    let (Some(path), true) = (
        found.positionals.first(),
        found.has("editor") != found.has("web"),
    ) else {
        return refuse(io, USAGE);
    };
    let Some(abs) = absolute(env, path) else {
        return refuse(io, "the working folder is not text");
    };

    if found.has("editor") {
        opener.open(&editor_link(&abs));

        return Exit::Code(0);
    }

    web_link_of(&abs).map_or_else(
        || refuse(io, &format!("{abs} is not in a GitHub checkout")),
        |url| {
            opener.open(&url);

            Exit::Code(0)
        },
    )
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
    #[case(&["--editor", "--web", "a"], "overbridge: usage: overbridge diff open <file> --editor|--web\n")]
    #[case(&["a"], "overbridge: usage: overbridge diff open <file> --editor|--web\n")]
    #[case(&["--editor"], "overbridge: usage: overbridge diff open <file> --editor|--web\n")]
    #[case(&["--editor", "--nope", "a"], "overbridge: Unknown option '--nope'. To specify a positional argument starting with a '-', place it at the end of the command after '--', as in '-- \"--nope\"\n")]
    fn a_bad_command_line_is_refused_as_typescript_refuses_it(
        #[case] args: &[&str],
        #[case] want: &str,
    ) {
        assert_eq!(go(args), (Exit::Code(1), Vec::new(), want.to_owned()));
    }

    #[rstest]
    #[case(&["--editor", "a", "b"], "zed://file/r/w/app/a")]
    #[case(&["--editor", "../a"], "zed://file/r/w/a")]
    #[case(&["--editor", "./b//c/"], "zed://file/r/w/app/b/c")]
    fn the_first_path_is_taken_and_normalised(#[case] args: &[&str], #[case] want: &str) {
        assert_eq!(
            go(args),
            (Exit::Code(0), vec![want.to_owned()], String::new())
        );
    }

    #[rstest]
    #[case("/r", "/r/a/b", "a/b")]
    #[case("/r/x", "/r/a", "../a")]
    #[case("/r", "/r", "")]
    fn relative_is_node_relative(#[case] from: &str, #[case] to: &str, #[case] want: &str) {
        assert_eq!(relative(from, to), want);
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
