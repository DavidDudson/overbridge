mod html;
mod manifest;
#[cfg(test)]
mod tests;

use ob_cli::Env;

use self::html::Media;
use self::manifest::Plan;
use crate::audited::{bound_workspace, fail};
use crate::gh::claims;
use crate::pr_receipts::evidence::Folder;
use crate::pr_receipts::html::data_uri;
use crate::pr_target::Refusal;
use crate::registry::Failed;
use crate::{Exit, Io};

const USAGE: &str = "usage: overbridge plan page <plan.json> [--check]";
const PAGE: &str = "plan.html";
const MAX_EMBEDDED: usize = 8 * 1024 * 1024;

fn media(folder: &Folder, plan: &Plan) -> Result<Media, Refusal> {
    let mut embedded = 0_usize;
    let mut uri = |path: &str| {
        let bytes = folder.picture(path)?;
        embedded = embedded.saturating_add(bytes.len());

        if embedded > MAX_EMBEDDED {
            return Err(Refusal(format!(
                "{path} takes the page's images over {} MB: shrink them",
                MAX_EMBEDDED / (1024 * 1024)
            )));
        }

        Ok(data_uri(&bytes))
    };
    let diagram = plan.diagram.as_deref().map(&mut uri).transpose()?;
    let designs = plan
        .designs
        .iter()
        .map(|design| design.image.as_deref().map(&mut uri).transpose())
        .collect::<Result<_, _>>()?;

    Ok(Media { diagram, designs })
}

fn execute(env: &Env, ws: &str, args: &[&str]) -> Result<String, Refusal> {
    let (path, check) = match args {
        [path] if !path.starts_with('-') => (*path, false),
        [path, "--check"] | ["--check", path] if !path.starts_with('-') => (*path, true),
        _ => return Err(Refusal::new(USAGE)),
    };
    let (folder, text) = Folder::open(env, ws, path)?;
    let plan: Plan = serde_json::from_str(&text)
        .map_err(|why| Refusal(format!("{path} is not a plan manifest: {why}")))?;
    let gaps = plan.gaps();

    if !gaps.is_empty() {
        return Err(Refusal(format!(
            "the plan is not ready:\n{}",
            gaps.join("\n")
        )));
    }
    let media = media(&folder, &plan)?;

    if check {
        return Ok("plan ready, no gaps".to_owned());
    }
    let page = folder.beside(PAGE);

    std::fs::write(&page, html::page(&plan, &media))
        .map_err(|why| Refusal(format!("{} cannot be written: {why}", page.display())))?;

    Ok(format!(
        "wrote {}\npublish it with the artifact tool and put its link at the top of the plan",
        page.display()
    ))
}

pub(crate) fn run(env: &Env, args: &[&str], io: &mut Io<'_>) -> Exit {
    let ws = match bound_workspace(env) {
        Ok(ws) if claims(env, ws).is_some() => ws,
        Ok(ws) => return fail(io, &format!("no workspace '{ws}'")),
        Err(Failed(why)) => return fail(io, &why),
    };

    match execute(env, ws, args) {
        Ok(said) => {
            drop(writeln!(io.out, "{said}"));
            Exit::Code(0)
        }
        Err(Refusal(why)) => fail(io, &why),
    }
}
