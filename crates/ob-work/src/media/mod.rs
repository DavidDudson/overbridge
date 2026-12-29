//! `overbridge render <page>` and `overbridge frames <video>`: a local page to PNG, and frames or crops from a video.
//!
//! Both run the external program under `bwrap` (see [`sandbox`]): no network, the workspace and its scratch folder
//! read-only, and only `<scratch>/media` writable. Without `bwrap` they refuse. Machine access goes through [`Machine`].

use std::fs::File;
use std::os::fd::AsRawFd as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::Duration;

use ob_cli::Env;

use crate::audited::{Mode700 as _, bound_workspace, fail, resolve};
use crate::{Exit, Io};

mod sandbox;
#[cfg(all(test, target_os = "linux"))]
mod tests;

const RENDER_USAGE: &str =
    "usage: overbridge render <page.html> [--size <width>x<height>] [--out <name>]";
const FRAMES_USAGE: &str = "usage: overbridge frames <video> (--at <seconds,...> | --every <seconds>) [--crop <width>x<height>+<x>+<y>] [--out <name>]";
const DEFAULT_SIZE: (u32, u32) = (1280, 800);
/// Longest side of a window or crop, in pixels.
const MAX_SIDE: u32 = 8192;
/// Most frames one run writes.
const MAX_FRAMES: usize = 100;
const RENDER_LIMIT: Duration = Duration::from_secs(60);
const FRAMES_LIMIT: Duration = Duration::from_secs(120);
/// The variable that overrides the browser binary.
const BROWSER_VAR: &str = "OVERBRIDGE_BROWSER_BIN";

/// The machine the programs run on.
pub(crate) trait Machine {
    /// The real path of `name`, searched on `PATH` unless it holds a `/`.
    fn find(&self, name: &str) -> Option<PathBuf>;
    /// The browser to render with.
    fn browser(&self) -> String;
    /// Runs `program` with the folder `out` open on its fd 0.
    fn run(
        &self,
        program: &Path,
        args: &[String],
        out: &File,
        limit: Duration,
    ) -> std::io::Result<Output>;
}

pub(crate) struct System;

impl Machine for System {
    fn find(&self, name: &str) -> Option<PathBuf> {
        let found = if name.contains('/') {
            PathBuf::from(name)
        } else {
            std::env::split_paths(&std::env::var_os("PATH")?)
                .map(|dir| dir.join(name))
                .find(|path| path.is_file())?
        };

        std::fs::canonicalize(found).ok()
    }

    fn browser(&self) -> String {
        std::env::var(BROWSER_VAR)
            .ok()
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| "chromium".to_owned())
    }

    fn run(
        &self,
        program: &Path,
        args: &[String],
        out: &File,
        limit: Duration,
    ) -> std::io::Result<Output> {
        ob_spawn::output_reading(Command::new(program).args(args), out.try_clone()?, limit)
    }
}

/// Which of the two commands runs.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Kind {
    Render,
    Frames,
}

/// How a command stopped before it was done: the text printed after `overbridge: <command>: `.
#[derive(Debug)]
struct Fail(String);

fn refuse(why: impl Into<String>) -> Fail {
    Fail(why.into())
}

/// The words of a command line: the input and the value of each flag.
#[derive(Debug, Default)]
struct Words<'a> {
    input: Option<&'a str>,
    out: Option<&'a str>,
    size: Option<&'a str>,
    at: Option<&'a str>,
    every: Option<&'a str>,
    crop: Option<&'a str>,
}

fn words<'a>(kind: Kind, args: &[&'a str]) -> Option<Words<'a>> {
    let mut found = Words::default();
    let mut it = args.iter().copied();

    while let Some(word) = it.next() {
        let slot = match (word, kind) {
            ("--out", _) => &mut found.out,
            ("--size", Kind::Render) => &mut found.size,
            ("--at", Kind::Frames) => &mut found.at,
            ("--every", Kind::Frames) => &mut found.every,
            ("--crop", Kind::Frames) => &mut found.crop,
            (flag, _) if flag.starts_with('-') => return None,
            (input, _) => {
                if found.input.replace(input).is_some() {
                    return None;
                }
                continue;
            }
        };

        *slot = Some(it.next()?);
    }

    Some(found)
}

/// `<width>x<height>`, each from 1 to [`MAX_SIDE`].
fn dimensions(text: &str) -> Option<(u32, u32)> {
    let side = |part: &str| {
        part.parse::<u32>()
            .ok()
            .filter(|side| (1..=MAX_SIDE).contains(side))
    };
    let (width, height) = text.split_once('x')?;

    Some((side(width)?, side(height)?))
}

/// The `ffmpeg` crop filter for `<width>x<height>+<x>+<y>`.
fn crop_filter(text: &str) -> Option<String> {
    let (size, offset) = text.split_once('+')?;
    let (width, height) = dimensions(size)?;
    let (left, top) = offset.split_once('+')?;
    let (left, top) = (left.parse::<u32>().ok()?, top.parse::<u32>().ok()?);

    Some(format!("crop={width}:{height}:{left}:{top}"))
}

/// A time in seconds, finite and not negative.
fn seconds(text: &str) -> Option<f64> {
    text.trim()
        .parse::<f64>()
        .ok()
        .filter(|value| value.is_finite() && *value >= 0.0)
}

/// `--out`, or the input's stem: a plain file name with no folder.
fn name_of(out: Option<&str>, input: &Path) -> Result<String, Fail> {
    let plain = |ch: char| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-' | '.');

    if let Some(name) = out {
        let stem = name.strip_suffix(".png").unwrap_or(name);
        let valid = !stem.is_empty() && !stem.starts_with(['.', '-']) && stem.chars().all(plain);

        return valid
            .then(|| stem.to_owned())
            .ok_or_else(|| refuse(format!("--out is a plain file name, not '{name}'")));
    }
    let stem: String = input
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or_default()
        .chars()
        .map(|ch| if plain(ch) { ch } else { '_' })
        .collect();
    let stem = stem.trim_start_matches(['.', '-']);

    Ok(if stem.is_empty() { "media" } else { stem }.to_owned())
}

/// Where a run reads and writes.
struct Place {
    workspace: PathBuf,
    /// The workspace's temp folder, which holds its scratch folder.
    temp: PathBuf,
    media: PathBuf,
}

fn place(env: &Env) -> Result<Place, Fail> {
    let ws = bound_workspace(env).map_err(|failed| refuse(failed.0))?;
    let workspace = std::fs::canonicalize(env.root.join(ws))
        .map_err(|why| refuse(format!("no folder for workspace {ws}: {why}")))?;
    // the agent writes under its temp folder, so a symlink there would move every containment check
    let temp = env.meta().join("tmp").join(ws);

    if std::fs::symlink_metadata(&temp).is_ok_and(|meta| meta.is_symlink()) {
        return Err(refuse(format!("{} is a symlink", temp.display())));
    }
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode_700()
        .create(temp.join("scratch"))
        .map_err(|why| refuse(format!("cannot make the scratch folder: {why}")))?;
    if ob_git::trusted_scratch_root(&env.meta(), ws).is_none() {
        return Err(refuse("the scratch folder is not a plain folder"));
    }
    let temp = std::fs::canonicalize(temp)
        .map_err(|why| refuse(format!("no temp folder for workspace {ws}: {why}")))?;
    // built from the checked `temp`, so it names no symlink that [`Folder::open`] could accept
    let media = temp.join("scratch").join("media");

    if std::fs::symlink_metadata(&media).is_err() {
        std::fs::DirBuilder::new()
            .mode_700()
            .create(&media)
            .map_err(|why| refuse(format!("cannot make {}: {why}", media.display())))?;
    }
    if !std::fs::symlink_metadata(&media).is_ok_and(|meta| meta.is_dir()) {
        return Err(refuse(format!("{} is not a folder", media.display())));
    }

    Ok(Place {
        workspace,
        temp,
        media,
    })
}

impl Place {
    /// The real path of `input`, only when it is a file in the workspace or its temp folder.
    fn input(&self, cwd: &Path, input: &str) -> Result<PathBuf, Fail> {
        let real = std::fs::canonicalize(resolve(cwd, Path::new(input)))
            .ok()
            .filter(|real| real.is_file())
            .ok_or_else(|| refuse(format!("no file {input}")))?;

        if real.starts_with(&self.workspace) || real.starts_with(&self.temp) {
            Ok(real)
        } else {
            Err(refuse(format!(
                "{input} is outside this workspace and its scratch folder"
            )))
        }
    }
}

/// The writable folder, held open: a later swap of its path redirects neither a delete nor the bind.
struct Folder {
    handle: File,
}

impl Folder {
    fn open(path: &Path) -> Result<Self, Fail> {
        let refused = || refuse(format!("{} is not a plain folder", path.display()));
        let handle = File::open(path).map_err(|_why| refused())?;
        let folder = Self { handle };
        let real = std::fs::read_link(folder.fd()).map_err(|_why| refused())?;

        if real == path {
            Ok(folder)
        } else {
            Err(refused())
        }
    }

    fn fd(&self) -> PathBuf {
        PathBuf::from(format!("/proc/self/fd/{}", self.handle.as_raw_fd()))
    }

    /// `file` as this process reaches it.
    fn host(&self, file: &str) -> PathBuf {
        self.fd().join(file)
    }

    /// The first of `name`, `name-2`, ... that no earlier run took.
    fn unused(&self, name: &str, file: impl Fn(&str) -> String) -> Result<String, Fail> {
        std::iter::once(name.to_owned())
            .chain((2..1000).map(|count| format!("{name}-{count}")))
            .find(|name| std::fs::symlink_metadata(self.host(&file(name))).is_err())
            .ok_or_else(|| refuse(format!("every name like {name} is taken; pass --out")))
    }
}

/// `file` as the sandboxed program reaches it.
fn inside(file: &str) -> String {
    format!("{}/{file}", sandbox::OUT)
}

/// One sandboxed program ready to run.
struct Sandboxed<'a> {
    machine: &'a dyn Machine,
    bwrap: PathBuf,
    program: PathBuf,
    place: &'a Place,
}

impl<'a> Sandboxed<'a> {
    fn new(
        machine: &'a dyn Machine,
        env: &Env,
        program: &str,
        place: &'a Place,
    ) -> Result<Self, Fail> {
        // a bwrap the agent could have written would run outside any sandbox
        let bwrap = machine
            .find("bwrap")
            .filter(|path| !path.starts_with(&env.root))
            .ok_or_else(|| {
                refuse("needs bubblewrap (bwrap) on PATH to cut off the network; Linux only")
            })?;
        let program = machine
            .find(program)
            .ok_or_else(|| refuse(format!("{program} is not on PATH")))?;

        Ok(Self {
            machine,
            bwrap,
            program,
            place,
        })
    }

    fn run(&self, out: &Folder, args: &[String], limit: Duration) -> Result<(), Fail> {
        let path = self
            .program
            .parent()
            .map_or_default(|dir| format!("{}:/usr/bin:/bin", dir.display()));
        let reach = sandbox::Reach {
            read: [&self.place.workspace, &self.place.temp],
            path: &path,
        };
        let done = self
            .machine
            .run(
                &self.bwrap,
                &sandbox::argv(&reach, &self.program, args),
                &out.handle,
                limit,
            )
            .map_err(|why| refuse(why.to_string()))?;

        if done.status.success() {
            return Ok(());
        }
        let stderr = String::from_utf8_lossy(&done.stderr);
        let last = stderr.lines().rfind(|line| !line.trim().is_empty());

        Err(refuse(format!(
            "{} failed: {}",
            self.program.display(),
            last.unwrap_or("no message")
        )))
    }
}

/// The file at `path` is one this run wrote.
fn written(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|meta| meta.is_file() && meta.len() > 0)
}

/// Removes what an earlier run left, so [`written`] speaks for this one. A symlink goes, not its target.
fn clear(path: &Path) {
    // a missing file is the goal
    std::fs::remove_file(path).unwrap_or_default();
}

fn render(env: &Env, machine: &dyn Machine, args: &[&str]) -> Result<Vec<PathBuf>, Fail> {
    let found = words(Kind::Render, args).ok_or_else(|| refuse(RENDER_USAGE))?;
    let input = found.input.ok_or_else(|| refuse(RENDER_USAGE))?;
    let (width, height) = match found.size {
        Some(text) => dimensions(text).ok_or_else(|| refuse(RENDER_USAGE))?,
        None => DEFAULT_SIZE,
    };
    let place = place(env)?;
    let page = place.input(&env.cwd, input)?;
    let name = name_of(found.out, &page)?;
    let url =
        url::Url::from_file_path(&page).map_err(|()| refuse(format!("no file URL for {input}")))?;
    let browser = Sandboxed::new(machine, env, &machine.browser(), &place)?;

    let folder = Folder::open(&place.media)?;
    let name = match found.out {
        Some(_) => name,
        None => folder.unused(&name, |name| format!("{name}.png"))?,
    };
    let file = format!("{name}.png");

    clear(&folder.host(&file));
    browser.run(
        &folder,
        &[
            "--headless".to_owned(),
            "--disable-gpu".to_owned(),
            "--hide-scrollbars".to_owned(),
            "--no-first-run".to_owned(),
            "--virtual-time-budget=5000".to_owned(),
            "--user-data-dir=/tmp/profile".to_owned(),
            format!("--window-size={width},{height}"),
            format!("--screenshot={}", inside(&file)),
            url.into(),
        ],
        RENDER_LIMIT,
    )?;
    if !written(&folder.host(&file)) {
        return Err(refuse("the browser wrote no image"));
    }

    Ok(vec![place.media.join(file)])
}

/// When the frames are taken.
enum Times {
    At(Vec<f64>),
    Every(f64),
}

fn times(at: Option<&str>, every: Option<&str>) -> Result<Times, Fail> {
    match (at, every) {
        (Some(list), None) => list
            .split(',')
            .map(seconds)
            .collect::<Option<Vec<_>>>()
            .filter(|times| times.len() <= MAX_FRAMES)
            .map(Times::At)
            .ok_or_else(|| {
                refuse(format!(
                    "--at is up to {MAX_FRAMES} times in seconds, as in 1,2.5"
                ))
            }),
        (None, Some(step)) => seconds(step)
            .filter(|step| *step > 0.0)
            .map(Times::Every)
            .ok_or_else(|| refuse("--every is a number of seconds above 0")),
        (None, None) | (Some(_), Some(_)) => Err(refuse("pass one of --at or --every")),
    }
}

fn frames(env: &Env, machine: &dyn Machine, args: &[&str]) -> Result<Vec<PathBuf>, Fail> {
    let found = words(Kind::Frames, args).ok_or_else(|| refuse(FRAMES_USAGE))?;
    let input = found.input.ok_or_else(|| refuse(FRAMES_USAGE))?;
    let times = times(found.at, found.every)?;
    let crop = found
        .crop
        .map(|text| crop_filter(text).ok_or_else(|| refuse(FRAMES_USAGE)))
        .transpose()?;
    let place = place(env)?;
    let video = place.input(&env.cwd, input)?;
    let name = name_of(found.out, &video)?;
    let ffmpeg = Sandboxed::new(machine, env, "ffmpeg", &place)?;
    let quiet = || {
        ["-nostdin", "-v", "error", "-y"]
            .map(str::to_owned)
            .to_vec()
    };
    let source = || ["-i".to_owned(), video.display().to_string()];
    let folder = Folder::open(&place.media)?;
    let name = match found.out {
        Some(_) => name,
        None => folder.unused(&name, |name| format!("{name}-001.png"))?,
    };
    let numbered = |index: usize| format!("{name}-{index:03}.png");
    // one past the cap shows that a run would have been cut short
    let slots = || 1..=MAX_FRAMES + 1;
    let has = |index: usize| written(&folder.host(&numbered(index)));
    let wipe = || slots().for_each(|index| clear(&folder.host(&numbered(index))));

    wipe();
    match times {
        Times::At(times) => times
            .iter()
            .zip(1..)
            .map(|(time, index)| {
                let file = numbered(index);
                let mut args = quiet();

                args.extend(["-ss".to_owned(), time.to_string()]);
                args.extend(source());
                args.extend(["-frames:v", "1"].map(str::to_owned));
                if let Some(filter) = &crop {
                    args.extend(["-vf".to_owned(), filter.clone()]);
                }
                args.push(inside(&file));
                ffmpeg.run(&folder, &args, FRAMES_LIMIT)?;

                has(index)
                    .then(|| place.media.join(file))
                    .ok_or_else(|| refuse(format!("no frame at {time}s")))
            })
            .collect(),
        Times::Every(step) => {
            // `round=up` takes the frame at 0, step, 2 x step; the default takes one half a step late
            let mut filter = format!("fps=1/{step}:start_time=0:round=up");
            let mut args = quiet();

            if let Some(crop) = &crop {
                filter = format!("{filter},{crop}");
            }
            args.extend(source());
            args.extend(["-vf".to_owned(), filter, "-frames:v".to_owned()]);
            args.push((MAX_FRAMES + 1).to_string());
            args.push(inside(&format!("{name}-%03d.png")));
            ffmpeg.run(&folder, &args, FRAMES_LIMIT)?;
            if has(MAX_FRAMES + 1) {
                wipe();
                return Err(refuse(format!(
                    "--every {step} gives more than {MAX_FRAMES} frames; raise it"
                )));
            }
            let out: Vec<PathBuf> = slots()
                .take_while(|index| has(*index))
                .map(|index| place.media.join(numbered(index)))
                .collect();

            if out.is_empty() {
                return Err(refuse("ffmpeg wrote no frame"));
            }

            Ok(out)
        }
    }
}

/// Runs `render` or `frames` and prints the files it wrote, one per line.
pub(crate) fn run(
    env: &Env,
    machine: &dyn Machine,
    kind: Kind,
    args: &[&str],
    io: &mut Io<'_>,
) -> Exit {
    let (command, done) = match kind {
        Kind::Render => ("render", render(env, machine, args)),
        Kind::Frames => ("frames", frames(env, machine, args)),
    };

    match done {
        Ok(files) => {
            for file in files {
                if writeln!(io.out, "{}", file.display()).is_err() {
                    return Exit::Code(1);
                }
            }
            Exit::Code(0)
        }
        Err(Fail(why)) => fail(io, &format!("{command}: {why}")),
    }
}
