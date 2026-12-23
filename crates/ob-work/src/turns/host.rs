//! The turns pane on a real terminal: the ring, the history file, the diff column's view files, tmux and the editor, behind [`Host`].

use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use ob_cli::Env;
use ob_mux::Mux as _;
use ob_mux::tmux::{Direction, NewPane, TabLayout as _};
use serde_json::Value;

use crate::tty::raw::Screen;
use crate::{Exit, Io};

use super::app::{App, Host, Switch};
use super::editor::{Editor, Kind, folder_for, landing_for, launches_for};
use super::model::{Record, RecordKind, RingTurn, TurnEntry, TurnFile};

/// How long an editor command may take to hand off to its running instance before the next one starts.
const EDITOR_HANDOFF: Duration = Duration::from_secs(5);

/// How long `git show` of a file may take.
const GIT_SHOW: Duration = Duration::from_secs(10);

/// How old the shared view of the multiplexer's tabs may be before a pane refreshes it.
const VIEW_MAX_AGE_MS: u64 = 1_000;

/// Not worth a note on the footer: the pane keeps working without it.
fn ignore<T>(_outcome: T) {}

/// The whole milliseconds of a JSON number; 0 for one that is negative or not finite.
fn whole(value: f64) -> u64 {
    if value.is_finite() && value > 0.0 {
        format!("{:.0}", value.floor()).parse().unwrap_or(0)
    } else {
        0
    }
}

fn mtime_ms(path: &Path) -> u128 {
    std::fs::metadata(path)
        .and_then(|meta| meta.modified())
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |span| span.as_millis())
}

/// `safeName` of `src/history.ts`: the characters a file name keeps.
fn safe_name(ws: &str) -> String {
    ws.chars()
        .map(|letter| {
            if letter.is_ascii_alphanumeric() || matches!(letter, '_' | '@' | '.' | '-') {
                letter
            } else {
                '_'
            }
        })
        .collect()
}

/// A history line as the panel reads it; None for one that is not a record.
fn record_of(line: &str) -> Option<Record> {
    let Value::Object(map) = serde_json::from_str(line).ok()? else {
        return None;
    };
    let at = whole(map.get("at")?.as_f64()?);
    let text = |key: &str| {
        map.get(key)
            .and_then(Value::as_str)
            .filter(|found| !found.is_empty())
    };
    let count = |key: &str| map.get(key).and_then(Value::as_f64).map_or(0, whole);
    let kind = match text("kind")? {
        "claude" if text("event") == Some("PreToolUse") && text("tool").is_some() => {
            RecordKind::Tool {
                tool: text("tool")?.to_owned(),
                label: text("label").map(str::to_owned),
            }
        }
        "check" => RecordKind::Check {
            failed: map.get("exit").and_then(Value::as_f64) != Some(0.0)
                && map.get("killed") != Some(&Value::Bool(true)),
        },
        "usage" => RecordKind::Usage {
            context: count("input")
                .saturating_add(count("cacheCreate"))
                .saturating_add(count("cacheRead")),
            output: count("output"),
        },
        "context" => map
            .get("added")
            .and_then(Value::as_i64)
            .map_or(RecordKind::Other, |added| RecordKind::Context { added }),
        _ => RecordKind::Other,
    };

    Some(Record { at, kind })
}

/// What a real terminal and workspace give the pane.
#[derive(Debug)]
pub struct System<'env> {
    env: &'env Env,
    ws: &'env str,
}

impl System<'_> {
    fn meta(&self) -> PathBuf {
        self.env.meta()
    }

    fn ws_dir(&self) -> PathBuf {
        self.env.root.join(self.ws)
    }

    fn history_file(&self) -> PathBuf {
        self.meta()
            .join("history")
            .join(format!("{}.jsonl", safe_name(self.ws)))
    }

    /// Where a terminal opens: the first claimed repo's worktree, else the workspace folder.
    fn terminal_dir(&self) -> PathBuf {
        crate::diff_show::repos_of(self.env, self.ws)
            .and_then(|repos| repos.into_iter().next())
            .map_or_else(|| self.ws_dir(), |repo| self.ws_dir().join(repo))
    }

    /// The editor `ide` of the first repo that names one.
    fn repo_ide(&self) -> Option<Kind> {
        let layers = ob_config::load_root_layers(&self.env.root.join("config.yml")).ok()?;

        for repo in crate::diff_show::repos_of(self.env, self.ws)? {
            let file = self.ws_dir().join(&repo).join("overbridge.yml");
            let owner = ob_cli::repos::owner_of(self.env, &layers, &repo).flatten();
            let Ok(config) =
                ob_config::load_config_file(&file, Some(&repo), &layers, owner.as_deref())
            else {
                continue;
            };

            if let Some(kind) = ide_kind(&config) {
                return Some(kind);
            }
        }

        None
    }

    /// The editor the tab's top panel launches: the repos' `ide`, else `$OVERBRIDGE_IDE` / `$EDITOR`.
    fn editor(&self) -> Option<Editor> {
        let cmd = match self.repo_ide() {
            Some(kind) => vec![ide_command(kind).to_owned()],
            None => env_command()?,
        };
        let head = cmd.first()?;
        let cmd = if on_path(head) || !on_path("zeditor") || head != "zed" {
            cmd
        } else {
            std::iter::once("zeditor".to_owned())
                .chain(cmd.into_iter().skip(1))
                .collect()
        };
        let name = cmd
            .first()
            .and_then(|head| Path::new(head).file_name())
            .and_then(|name| name.to_str())
            .unwrap_or_default();
        let kind = match name {
            "code" | "codium" => Kind::Vscode,
            "zed" | "zeditor" => Kind::Zed,
            "webstorm" => Kind::Webstorm,
            _ => Kind::Other,
        };

        Some(Editor { kind, cmd })
    }

    /// The file as the turn found it, written under the workspace's scratch folder for the editor's diff; None when the turn created it.
    fn start_copy(&self, at: u64, repo: &str, path: &str) -> Option<PathBuf> {
        let ring = ob_turn::ring::read(&self.meta(), self.ws);
        let turn = ring.iter().find(|turn| whole(turn.at) == at)?;
        let (_, tree) = turn.start.iter().find(|(name, _)| name == repo)?;
        let mut show = Command::new("git");

        show.arg("-C")
            .arg(self.ws_dir().join(repo))
            .arg("show")
            .arg(format!("{tree}:{path}"));

        let blob = ob_spawn::capture(&mut show, GIT_SHOW)
            .ok()
            .filter(|done| done.success)?;
        let name = Path::new(path).file_name()?.to_string_lossy().into_owned();
        let (stem, ext) = name
            .rsplit_once('.')
            .map_or((name.as_str(), String::new()), |(stem, ext)| {
                (stem, format!(".{ext}"))
            });
        let out = self
            .meta()
            .join("tmp")
            .join(self.ws)
            .join("turn-start")
            .join(format!("{stem}.turn-{at}{ext}"));

        std::fs::create_dir_all(out.parent()?).ok()?;
        std::fs::write(&out, format!("{}\n", blob.stdout)).ok()?;

        Some(out)
    }

    fn client() -> Option<impl ob_mux::Mux + ob_mux::tmux::TabLayout> {
        crate::diff_panel::Tmux::client()
    }

    /// The command that runs this program: `$OVERBRIDGE_SELF` split on spaces, else the running executable.
    fn own() -> Vec<String> {
        std::env::var("OVERBRIDGE_SELF")
            .ok()
            .filter(|own| !own.is_empty())
            .map(|own| own.split(' ').map(str::to_owned).collect())
            .or_else(|| {
                std::env::current_exe()
                    .ok()
                    .map(|exe| vec![exe.to_string_lossy().into_owned()])
            })
            .unwrap_or_default()
    }
}

/// The editor an `ide` names; None for `none`, another name, or no ide.
fn ide_kind(config: &Value) -> Option<Kind> {
    match config.pointer("/ide/name").and_then(Value::as_str)? {
        "vscode" => Some(Kind::Vscode),
        "zed" => Some(Kind::Zed),
        "webstorm" => Some(Kind::Webstorm),
        _ => None,
    }
}

/// The words of `$OVERBRIDGE_IDE`, else `$EDITOR`, as a command; an ide name stands for its command.
fn env_command() -> Option<Vec<String>> {
    let from_env = |name: &str| {
        std::env::var(name)
            .ok()
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty())
    };
    let words: Vec<String> = from_env("OVERBRIDGE_IDE")
        .or_else(|| from_env("EDITOR"))?
        .split_whitespace()
        .map(str::to_owned)
        .collect();

    match words.as_slice() {
        [only] if only == "none" => None,
        [only] if only == "vscode" => Some(vec!["code".to_owned()]),
        _ => Some(words),
    }
}

const fn ide_command(kind: Kind) -> &'static str {
    match kind {
        Kind::Vscode => "code",
        Kind::Zed => "zed",
        Kind::Webstorm => "webstorm",
        Kind::Other => "",
    }
}

/// Whether `program` is a file on `PATH` (or a path that exists).
fn on_path(program: &str) -> bool {
    if program.contains('/') {
        return Path::new(program).is_file();
    }

    std::env::var_os("PATH")
        .is_some_and(|paths| std::env::split_paths(&paths).any(|dir| dir.join(program).is_file()))
}

impl Host for System<'_> {
    fn ring(&self) -> Vec<RingTurn> {
        ob_turn::ring::read(&self.meta(), self.ws)
            .into_iter()
            .map(|turn| RingTurn {
                at: whole(turn.at),
                ended_at: turn.ended_at.map(whole),
                ended: turn.end.is_some(),
                prompt: turn.prompt,
                files: turn
                    .files
                    .unwrap_or_default()
                    .into_iter()
                    .map(|file| TurnFile {
                        repo: file.repo,
                        path: file.path,
                        added: whole(file.added),
                        deleted: whole(file.deleted),
                    })
                    .collect(),
            })
            .collect()
    }

    fn records(&self, since: u64) -> Vec<Record> {
        std::fs::read_to_string(self.history_file()).map_or_else(
            |_| Vec::new(),
            |text| {
                text.lines()
                    .filter_map(record_of)
                    .filter(|record| record.at >= since)
                    .collect()
            },
        )
    }

    fn now_ms(&self) -> u64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |span| u64::try_from(span.as_millis()).unwrap_or(0))
    }

    fn clock(&self, ms: u64) -> String {
        i64::try_from(ms)
            .ok()
            .and_then(|millis| jiff::Timestamp::from_millisecond(millis).ok())
            .map_or_else(
                || "--:--:--".to_owned(),
                |at| {
                    at.to_zoned_datetime(jiff::tz::TimeZone::system())
                        .strftime("%H:%M:%S")
                        .to_string()
                },
            )
    }

    fn signature(&self) -> String {
        format!(
            "{}:{}",
            mtime_ms(&ob_turn::ring::path(&self.meta(), self.ws)),
            mtime_ms(&self.history_file())
        )
    }

    fn focused(&self) -> bool {
        let dir = self.meta();
        let file = dir.join("mux-view.json");
        let lock = dir.join("mux-view.lock");
        let now = self.now_ms();
        let read = || -> Option<(u64, Option<String>)> {
            let Value::Object(view) =
                serde_json::from_str(&std::fs::read_to_string(&file).ok()?).ok()?
            else {
                return None;
            };

            Some((
                whole(view.get("atMs")?.as_f64()?),
                view.get("focused")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
            ))
        };
        let cached = read();

        if let Some((at, focused)) = &cached
            && now.saturating_sub(*at) < VIEW_MAX_AGE_MS
        {
            return focused.as_deref().is_none_or(|tab| tab == self.ws);
        }

        // one pane refreshes the shared view; the others read what it left
        let claimed = u128::from(VIEW_MAX_AGE_MS)
            <= u128::from(now).saturating_sub(mtime_ms(&lock))
            && std::fs::File::create(&lock)
                .and_then(|made| made.set_modified(SystemTime::now()))
                .is_ok();
        let Some(mux) = Self::client().filter(|_| claimed) else {
            return cached
                .is_none_or(|(_, focused)| focused.as_deref().is_none_or(|tab| tab == self.ws));
        };
        let (tabs, focused) = mux.view();
        let tail = focused.as_ref().map_or_else(String::new, |tab| {
            format!(r#","focused":{}"#, Value::from(tab.as_str()))
        });

        ignore(ob_fs::write_atomic(
            &file,
            format!(r#"{{"order":{},"atMs":{now}{tail}}}"#, Value::from(tabs)).as_bytes(),
        ));

        focused.is_none_or(|tab| tab == self.ws)
    }

    fn show_turn(&self, at: Option<u64>) {
        ignore(crate::diff_toggle::show_turn(
            &self.meta(),
            self.ws,
            at.and_then(|found| i64::try_from(found).ok()),
        ));
    }

    fn focus_file(&self, repo: &str, path: &str) -> bool {
        crate::diff::write_focus(
            &self.meta(),
            self.ws,
            &format!("{}/{repo}/{path}", self.ws_dir().display()),
        )
        .is_ok()
    }

    fn toggle(&self, switch: Switch) {
        ignore(crate::diff_toggle::toggle(
            &self.meta(),
            self.ws,
            if switch == Switch::Mode {
                "mode"
            } else {
                "context"
            },
        ));
    }

    fn open_editor(&self, turn: &TurnEntry, picked: Option<&TurnFile>) -> String {
        let Some(editor) = self.editor() else {
            return "no editor: set `ide` in overbridge.yml or $EDITOR".to_owned();
        };
        let ws_dir = self.ws_dir();
        let (dir, repo) = folder_for(turn, &ws_dir);
        let picked = picked.and_then(|file| {
            turn.files
                .iter()
                .find(|candidate| candidate.repo == file.repo && candidate.path == file.path)
        });
        let file = landing_for(turn, repo.as_deref(), picked, &|file| {
            ws_dir.join(&file.repo).join(&file.path).exists()
        });
        let old = file.and_then(|found| self.start_copy(turn.at, &found.repo, &found.path));
        let absolute = file.map(|found| ws_dir.join(&found.repo).join(&found.path));
        let launches = launches_for(&editor, &dir, absolute.as_deref(), old.as_deref());
        let last = launches.len().saturating_sub(1);

        for (index, launch) in launches.iter().enumerate() {
            let Some((head, args)) = launch.split_first() else {
                continue;
            };
            let spawned = Command::new(head)
                .args(args)
                .current_dir(&self.env.cwd)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .process_group(0)
                .spawn();
            let Ok(mut child) = spawned else {
                return format!("{head} is not installed");
            };

            // the diff goes to the window the folder opened in, so the folder's command has to have handed off first
            if index < last {
                ignore(ob_spawn::wait_within(&mut child, EDITOR_HANDOFF));
            } else {
                std::thread::spawn(move || child.wait());
            }
        }

        let name = repo.unwrap_or_else(|| {
            dir.file_name()
                .map_or_else(String::new, |name| name.to_string_lossy().into_owned())
        });

        format!(
            "opened {name}{}{}",
            file.map_or_else(String::new, |found| format!(" on {}", found.path)),
            if old.is_some() {
                " with the turn's diff"
            } else {
                ""
            }
        )
    }

    fn open_overlay(&self) -> Option<String> {
        let failed = || Some("could not open the diff viewer".to_owned());
        let Some(mux) = Self::client() else {
            return failed();
        };
        let anchor = mux.own_pane_id().map(str::to_owned).or_else(|| {
            mux.list_panes()
                .into_iter()
                .find(|pane| {
                    !pane.exited
                        && pane.tab == self.ws
                        && pane.title == format!("{} · claude", self.ws)
                })
                .map(|pane| pane.id)
        });
        let command = Self::own()
            .into_iter()
            .chain(["diff", "viewer", "--ws", self.ws].map(str::to_owned))
            .collect();
        let request = NewPane {
            anchor: anchor.unwrap_or_default(),
            direction: Direction::Right,
            title: format!("{} · diff (viewer)", self.ws),
            cwd: self.terminal_dir().to_string_lossy().into_owned(),
            command,
            floating: true,
            size: None,
        };

        if mux.new_pane(&request) {
            None
        } else {
            failed()
        }
    }

    fn focus_diff_pane(&self) {
        let Some(mux) = Self::client() else { return };
        let title = format!("{} · diff", self.ws);

        if let Some(pane) = mux
            .list_panes()
            .into_iter()
            .find(|pane| !pane.exited && pane.tab == self.ws && pane.title == title)
        {
            ignore(mux.focus_pane(&pane.id));
        }
    }

    fn want_rows(&self, rows: usize) -> bool {
        let Some(mux) = Self::client() else {
            return false;
        };
        let Some(own) = mux.own_pane_id().map(str::to_owned) else {
            return false;
        };
        let Ok(rows) = u32::try_from(rows) else {
            return false;
        };

        mux.set_pane_rows(&own, rows) && mux.fit_heights()
    }
}

/// `turns [--ws name]`: the panel on the controlling terminal.
pub(crate) fn run(env: &Env, args: &[&str], io: &mut Io<'_>) -> Exit {
    let ws = match args {
        [] => env.name.as_deref(),
        ["--ws", name] => Some(*name),
        _ => return Exit::Fallback,
    };
    let Some(ws) = ws.filter(|name| !name.is_empty() && !name.contains('/')) else {
        return Exit::Fallback;
    };
    let Ok(mut screen) = Screen::enter() else {
        ignore(writeln!(
            io.err,
            "overbridge: overbridge turns needs a terminal"
        ));

        return Exit::Code(1);
    };
    let host = System { env, ws };

    App::new(&host).run(&mut screen);

    Exit::Code(0)
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::{RecordKind, record_of};

    #[test]
    fn a_context_line_keeps_its_signed_growth() {
        let cases = [
            (
                r#"{"kind":"context","at":1,"added":1200}"#,
                RecordKind::Context { added: 1200 },
            ),
            (
                r#"{"kind":"context","at":1,"added":-800}"#,
                RecordKind::Context { added: -800 },
            ),
            // the first turn of a session has no turn before it to grow from
            (r#"{"kind":"context","at":1,"end":500}"#, RecordKind::Other),
        ];

        for (line, want) in cases {
            assert_eq!(
                record_of(line).map(|record| record.kind),
                Some(want),
                "{line}"
            );
        }
    }
}
