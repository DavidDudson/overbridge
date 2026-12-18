//! Every case in `golden/cases.txt` over a fresh fixture root, compared with what the TypeScript CLI printed and left in `state.json`.

mod common;

use common::{Res, drive, golden_dir, world};
use ob_mux::exec::{Exec, Outcome};
use ob_mux::tmux::{Client, Options};
use pretty_assertions::assert_eq;

/// `@ROOT@`, `<sha>` and `<at>` for what varies between runs, as `record.sh` writes them.
fn redact(text: &str, root: &str) -> Res<String> {
    let rooted = text.replace(root, "@ROOT@");
    let shas = regex::Regex::new("[0-9a-f]{40}")?.replace_all(&rooted, "<sha>");

    Ok(regex::Regex::new("20[0-9]{2}-[0-9]{2}-[0-9]{2}T[0-9:.]+Z")?
        .replace_all(&shas, "<at>")
        .into_owned())
}

/// A multiplexer with no session, as the recordings ran: every tmux call fails.
struct NoTmux;

impl Exec for NoTmux {
    fn run(&self, _cmd: &[String]) -> Outcome {
        Outcome::failure("")
    }
}

/// Words as a shell reads them for these cases: plain words and single-quoted ones.
fn words(line: &str) -> Vec<String> {
    let (mut found, mut current, mut quoted, mut any) = (Vec::new(), String::new(), false, false);

    for letter in line.chars() {
        match letter {
            '\'' => {
                quoted = !quoted;
                any = true;
            }
            ' ' if !quoted => {
                if any {
                    found.push(std::mem::take(&mut current));
                    any = false;
                }
            }
            other => {
                current.push(other);
                any = true;
            }
        }
    }
    if any {
        found.push(current);
    }

    found
}

#[test]
fn every_case_prints_and_writes_what_typescript_did() -> Res<()> {
    let cases = std::fs::read_to_string(golden_dir().join("cases.txt"))?;
    let mut ran = 0_u32;

    for line in cases
        .lines()
        .filter(|line| !line.starts_with('#') && !line.trim().is_empty())
    {
        let mut parts = line.splitn(3, '|').map(str::trim);
        let (name, bound, args) = (
            parts.next().ok_or("case name")?,
            parts.next().ok_or("bound workspace")?,
            parts.next().ok_or("arguments")?,
        );
        let variant = name.split('-').next().ok_or("case prefix")?;
        let world = world(variant)?;
        let mux = Client::new(NoTmux, Options::default());
        let got = drive(
            &world,
            (bound != "-").then_some(bound),
            &words(args),
            &mux,
            &[],
        )?;
        let state = std::fs::read_to_string(world.root.join(".overbridge/state.json"))?;
        let root = world.root.to_str().ok_or("root is not UTF-8")?;
        let text = redact(
            &format!(
                "exit {}\n{}\n{}--- state\n{state}",
                got.code,
                got.err,
                if got.out.is_empty() {
                    String::new()
                } else {
                    format!("--- out\n{}\n", got.out)
                }
            ),
            root,
        )?;
        let want = std::fs::read_to_string(golden_dir().join(format!("{name}.txt")))?;

        assert_eq!(text.trim_end(), want.trim_end(), "case {name}");
        ran += 1;
    }

    assert!(ran >= 29, "ran {ran} cases");

    Ok(())
}
