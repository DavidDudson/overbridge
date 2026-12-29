use std::cell::RefCell;
use std::io::Write as _;
use std::os::unix::process::ExitStatusExt as _;
use std::process::ExitStatus;

use pretty_assertions::assert_eq;
use rstest::rstest;

use super::*;

/// Records each sandboxed run and writes the files its last argument names, as the programs would.
#[derive(Default)]
struct Fake {
    runs: RefCell<Vec<Vec<String>>>,
    missing: Option<&'static str>,
}

impl Machine for Fake {
    fn find(&self, name: &str) -> Option<PathBuf> {
        (self.missing != Some(name)).then(|| Path::new("/sys/bin").join(name))
    }

    fn browser(&self) -> String {
        "chromium".to_owned()
    }

    fn run(&self, _: &Path, args: &[String], _: Duration) -> std::io::Result<Output> {
        self.runs.borrow_mut().push(args.to_vec());
        let shot = args
            .iter()
            .find_map(|arg| arg.strip_prefix("--screenshot="));
        let target = shot.or_else(|| args.last().map(String::as_str));

        if let Some(target) = target {
            std::fs::File::create(target.replace("%03d", "001"))?.write_all(b"png")?;
        }

        Ok(Output {
            status: ExitStatus::from_raw(0),
            stdout: Vec::new(),
            stderr: Vec::new(),
        })
    }
}

/// A workspaces root holding workspace `w1` with a page and a video, and a file outside it.
struct World {
    _dir: tempfile::TempDir,
    root: PathBuf,
}

impl World {
    fn new() -> std::io::Result<Self> {
        let dir = tempfile::tempdir()?;
        let root = std::fs::canonicalize(dir.path())?;
        let world = Self { _dir: dir, root };

        std::fs::create_dir_all(world.root.join("w1"))?;
        std::fs::create_dir_all(world.root.join(".overbridge/tmp/w1/pad"))?;
        for file in [
            "w1/page.html",
            "w1/demo.mp4",
            ".overbridge/tmp/w1/pad/note.html",
            "secret.html",
        ] {
            std::fs::write(world.root.join(file), "x")?;
        }
        std::os::unix::fs::symlink(world.root.join("secret.html"), world.root.join("w1/link"))?;

        Ok(world)
    }

    fn scratch(&self) -> PathBuf {
        self.root.join(".overbridge/tmp/w1/scratch")
    }

    fn run(&self, machine: &Fake, kind: Kind, args: &[&str]) -> (Exit, String) {
        let env = Env {
            root: self.root.clone(),
            cwd: self.root.join("w1"),
            name: Some("w1".to_owned()),
        };
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let exit = run(
            &env,
            machine,
            kind,
            args,
            &mut Io {
                now_ms: 0,
                out: &mut out,
                err: &mut err,
            },
        );
        out.extend(err);
        let text = String::from_utf8_lossy(&out)
            .replace(&self.scratch().display().to_string(), "<scratch>");

        (exit, text)
    }
}

/// The folders `bwrap` may write.
fn writable(world: &World, argv: &[String]) -> Vec<String> {
    argv.windows(2)
        .filter(|pair| pair.first().is_some_and(|flag| flag == "--bind"))
        .filter_map(|pair| pair.get(1))
        .map(|dir| dir.replace(&world.scratch().display().to_string(), "<scratch>"))
        .collect()
}

#[rstest]
#[case::render(Kind::Render, &["page.html"], "<scratch>/media/page.png\n")]
#[case::scratchpad(Kind::Render, &["../.overbridge/tmp/w1/pad/note.html"], "<scratch>/media/note.png\n")]
#[case::named(Kind::Render, &["page.html", "--out", "home.png"], "<scratch>/media/home.png\n")]
#[case::at(Kind::Frames, &["demo.mp4", "--at", "1,2.5"], "<scratch>/media/demo-001.png\n<scratch>/media/demo-002.png\n")]
#[case::every(Kind::Frames, &["demo.mp4", "--every", "2"], "<scratch>/media/demo-001.png\n")]
fn writes_into_scratch_with_no_network(
    #[case] kind: Kind,
    #[case] args: &[&str],
    #[case] printed: &str,
) -> std::io::Result<()> {
    let (world, machine) = (World::new()?, Fake::default());

    assert_eq!(
        world.run(&machine, kind, args),
        (Exit::Code(0), printed.to_owned())
    );
    for argv in machine.runs.borrow().iter() {
        assert!(argv.contains(&"--unshare-all".to_owned()));
        assert!(!argv.contains(&"--share-net".to_owned()));
        assert_eq!(writable(&world, argv), ["<scratch>/media"]);
    }

    Ok(())
}

#[test]
fn a_symlinked_temp_folder_is_refused() -> std::io::Result<()> {
    let (world, machine) = (World::new()?, Fake::default());
    let temp = world.root.join(".overbridge/tmp/w1");

    std::fs::remove_dir_all(&temp)?;
    std::os::unix::fs::symlink(world.root.join("w1"), &temp)?;
    let (exit, _) = world.run(&machine, Kind::Render, &["page.html"]);

    assert_eq!(exit, Exit::Code(1));
    assert!(machine.runs.borrow().is_empty());

    Ok(())
}

#[test]
fn a_crop_becomes_the_ffmpeg_filter() -> std::io::Result<()> {
    let (world, machine) = (World::new()?, Fake::default());

    world.run(
        &machine,
        Kind::Frames,
        &["demo.mp4", "--at", "0", "--crop", "40x30+5+6"],
    );

    assert!(
        machine
            .runs
            .borrow()
            .iter()
            .all(|argv| argv.contains(&"crop=40:30:5:6".to_owned()))
    );

    Ok(())
}

#[rstest]
#[case::outside(Kind::Render, &["../secret.html"], None, "render: ../secret.html is outside this workspace and its scratch folder")]
#[case::symlink_out(Kind::Render, &["link"], None, "render: link is outside this workspace and its scratch folder")]
#[case::url(Kind::Render, &["https://example.com"], None, "render: no file https://example.com")]
#[case::out_path(Kind::Render, &["page.html", "--out", "../x"], None, "render: --out is a plain file name, not '../x'")]
#[case::no_bwrap(Kind::Render, &["page.html"], Some("bwrap"), "render: needs bubblewrap (bwrap) on PATH to cut off the network; Linux only")]
#[case::no_ffmpeg(Kind::Frames, &["demo.mp4", "--at", "1"], Some("ffmpeg"), "frames: ffmpeg is not on PATH")]
#[case::no_time(Kind::Frames, &["demo.mp4"], None, "frames: pass one of --at or --every")]
#[case::bad_time(Kind::Frames, &["demo.mp4", "--at", "-1"], None, "frames: --at is up to 100 times in seconds, as in 1,2.5")]
#[case::zero_step(Kind::Frames, &["demo.mp4", "--every", "0"], None, "frames: --every is a number of seconds above 0")]
fn refuses_without_running_anything(
    #[case] kind: Kind,
    #[case] args: &[&str],
    #[case] missing: Option<&'static str>,
    #[case] why: &str,
) -> std::io::Result<()> {
    let world = World::new()?;
    let machine = Fake {
        missing,
        ..Fake::default()
    };

    assert_eq!(
        world.run(&machine, kind, args),
        (Exit::Code(1), format!("overbridge: {why}\n"))
    );
    assert!(machine.runs.borrow().is_empty());

    Ok(())
}
