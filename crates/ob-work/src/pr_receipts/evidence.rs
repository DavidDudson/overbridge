//! Turning a manifest's paths into checked evidence. Only files from this workspace or its scratch folder are read or
//! sent, and text that looks like a credential is never published.

use std::io::Read as _;
use std::path::{Path, PathBuf};

use ob_cli::Env;
use ob_shellview::holds_secret;

use super::manifest::{Kind, Manifest, Receipt};
use super::render::{Evidence, Media, Section};
use crate::audited::{real_path, resolve};
use crate::pr_target::Refusal;

/// GitHub's limit on an image attachment.
const MAX_IMAGE: u64 = 10 * 1024 * 1024;
/// GitHub's limit on a video attachment on a paid plan.
const MAX_VIDEO: u64 = 100 * 1024 * 1024;
const MAX_TEXT: u64 = 20 * 1024;
const MAX_MANIFEST: u64 = 256 * 1024;

/// Where a manifest's paths start, and the folders they may not leave.
pub(crate) struct Folder {
    base: PathBuf,
    roots: Vec<PathBuf>,
}

impl Folder {
    fn file(&self, path: &str) -> Result<(PathBuf, u64), Refusal> {
        let unreadable = || Refusal(format!("{path} cannot be read"));
        let file = real_path(&resolve(&self.base, Path::new(path))).ok_or_else(unreadable)?;

        if !self.roots.iter().any(|root| file.starts_with(root)) {
            return Err(Refusal(format!(
                "files must be inside this workspace's folder or its scratch folder. {path} is not"
            )));
        }
        let size = std::fs::metadata(&file).map_err(|_why| unreadable())?.len();

        Ok((file, size))
    }

    pub(super) fn text(&self, path: &str, limit: u64) -> Result<String, Refusal> {
        let (file, size) = self.file(path)?;

        if size > limit {
            return Err(Refusal(format!("{path} is over {} kB", limit / 1024)));
        }
        let text = std::fs::read_to_string(&file)
            .map_err(|why| Refusal(format!("{path} cannot be read as text: {why}")))?;

        if holds_secret(&text) {
            return Err(Refusal(format!(
                "{path} looks like it holds a credential: redact it"
            )));
        }

        Ok(text)
    }

    /// Paths read from the current folder, confined to the workspace and its scratch folder.
    pub(crate) fn within(env: &Env, ws: &str) -> Self {
        let roots = [env.root.join(ws), env.meta().join("tmp").join(ws)]
            .iter()
            .filter_map(|root| real_path(root))
            .collect();

        Self {
            base: env.cwd.clone(),
            roots,
        }
    }

    pub(crate) fn open(env: &Env, ws: &str, path: &str) -> Result<(Self, String), Refusal> {
        let mut folder = Self::within(env, ws);
        let text = folder.text(path, MAX_MANIFEST)?;

        if let Some(parent) = resolve(&env.cwd, Path::new(path)).parent() {
            folder.base = parent.to_path_buf();
        }

        Ok((folder, text))
    }

    pub(crate) fn picture(&self, path: &str) -> Result<Vec<u8>, Refusal> {
        let (file, size) = self.file(path)?;
        let refused = || {
            Refusal(format!(
                "{path} is not a PNG, JPEG, GIF, WebP or SVG picture of at most 10 MB"
            ))
        };

        if size > MAX_IMAGE {
            return Err(refused());
        }
        let bytes =
            std::fs::read(&file).map_err(|_why| Refusal(format!("{path} cannot be read")))?;

        if is_image(&bytes) {
            return Ok(bytes);
        }
        let svg = std::str::from_utf8(&bytes)
            .ok()
            .map(|text| text.trim_start_matches('\u{feff}').trim_start())
            .filter(|text| is_svg(text))
            .ok_or_else(refused)?;

        if holds_secret(svg) {
            return Err(Refusal(format!(
                "{path} looks like it holds a credential: redact it"
            )));
        }

        Ok(svg.as_bytes().to_vec())
    }

    pub(crate) fn write_beside(&self, name: &str, text: &str) -> Result<PathBuf, Refusal> {
        let outside = || {
            Refusal(format!(
                "{name} must be a plain file inside this workspace's folder or its scratch folder"
            ))
        };
        let folder = real_path(&self.base).ok_or_else(outside)?;
        let target = folder.join(name);
        let link = std::fs::symlink_metadata(&target).is_ok_and(|found| found.is_symlink());

        if link || !self.roots.iter().any(|root| folder.starts_with(root)) {
            return Err(outside());
        }
        std::fs::write(&target, text)
            .map_err(|why| Refusal(format!("{} cannot be written: {why}", target.display())))?;

        Ok(target)
    }

    /// The image or video at `path`.
    pub(super) fn media(&self, path: &str, kind: Kind) -> Result<Media, Refusal> {
        let (file, size) = self.file(path)?;
        let mut head = Vec::new();

        std::fs::File::open(&file)
            .and_then(|open| open.take(12).read_to_end(&mut head))
            .map_err(|_why| Refusal(format!("{path} cannot be read")))?;
        let video = is_video(&head);
        let fits = if video {
            kind == Kind::Recording && size <= MAX_VIDEO
        } else {
            is_image(&head) && size <= MAX_IMAGE
        };

        if !fits {
            return Err(Refusal(format!(
                "{path} is not a PNG, JPEG, GIF or WebP image of at most 10 MB, or a recording's MP4, MOV or WebM of at most 100 MB"
            )));
        }
        if kind == Kind::Recording && !video && !head.starts_with(b"GIF8") {
            return Err(Refusal(format!("{path}: a recording is a GIF or a video")));
        }
        let text = file
            .to_str()
            .ok_or_else(|| Refusal(format!("{path} cannot be read")))?;

        if text.contains(|ch: char| ch.is_whitespace() || matches!(ch, '(' | ')' | '<' | '>')) {
            return Err(Refusal(format!(
                "{path}: a receipt path cannot hold spaces or brackets"
            )));
        }

        Ok(Media {
            path: text.to_owned(),
            video,
        })
    }

    fn evidence<'doc>(&self, receipt: &'doc Receipt) -> Result<Evidence<'doc>, Refusal> {
        let after = || {
            receipt
                .after
                .as_deref()
                .ok_or_else(|| Refusal(format!("{}: has no `after` file", receipt.id)))
        };
        let before = receipt.before.as_deref();

        Ok(match receipt.kind {
            Kind::Perf => Evidence::Perf {
                setup: receipt.setup.as_deref().unwrap_or_default(),
                metrics: &receipt.metrics,
                chart: receipt
                    .chart
                    .as_deref()
                    .map(|path| self.text(path, MAX_TEXT))
                    .transpose()?,
            },
            Kind::Screenshot | Kind::Recording => Evidence::Media {
                before: before
                    .map(|path| self.media(path, receipt.kind))
                    .transpose()?,
                after: self.media(after()?, receipt.kind)?,
            },
            Kind::Transcript | Kind::Diagram => Evidence::Text {
                before: before.map(|path| self.text(path, MAX_TEXT)).transpose()?,
                after: self.text(after()?, MAX_TEXT)?,
            },
        })
    }

    /// Every receipt that has evidence, its files checked; waived ones are left out.
    pub(super) fn sections<'doc>(
        &self,
        manifest: &'doc Manifest,
    ) -> Result<Vec<Section<'doc>>, Refusal> {
        manifest
            .receipts
            .iter()
            .filter(|receipt| receipt.waived.is_none())
            .map(|receipt| {
                if receipt.title.contains(['|', '[', ']', '<', '>', '"', '\n']) {
                    return Err(Refusal(format!(
                        "'{}' is not a title. Use plain text with no | [ ] < > \"",
                        receipt.title
                    )));
                }

                Ok(Section {
                    title: &receipt.title,
                    kind: receipt.kind,
                    evidence: self.evidence(receipt)?,
                })
            })
            .collect()
    }
}

fn is_image(head: &[u8]) -> bool {
    head.starts_with(b"\x89PNG\r\n\x1a\n")
        || head.starts_with(b"\xff\xd8\xff")
        || head.starts_with(b"GIF87a")
        || head.starts_with(b"GIF89a")
        || (head.starts_with(b"RIFF") && head.get(8..12) == Some(b"WEBP".as_slice()))
}

fn is_svg(text: &str) -> bool {
    let mut rest = text;

    while !rest.starts_with("<svg") {
        let close = if rest.starts_with("<!--") {
            "-->"
        } else if rest.starts_with("<?") {
            "?>"
        } else if rest.starts_with("<!") {
            ">"
        } else {
            return false;
        };
        let Some((_, after)) = rest.split_once(close) else {
            return false;
        };
        rest = after.trim_start();
    }

    true
}

/// MP4 and MOV, or `WebM`.
fn is_video(head: &[u8]) -> bool {
    head.get(4..8) == Some(b"ftyp".as_slice()) || head.starts_with(b"\x1a\x45\xdf\xa3")
}

/// The manifest at `path` (from the current folder), with the folder its own paths start at.
pub(super) fn load(env: &Env, ws: &str, path: &str) -> Result<(Folder, Manifest), Refusal> {
    let (folder, text) = Folder::open(env, ws, path)?;
    let manifest: Manifest = serde_json::from_str(&text)
        .map_err(|why| Refusal(format!("{path} is not a receipts manifest: {why}")))?;

    Ok((folder, manifest))
}
