use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::time::Duration;

use ob_ws::read_local_claims;
use serde_json::json;

use crate::handler::Reply;

const PREFIX: &str = "/view/menu/";
const LIMIT: Duration = Duration::from_secs(30);

#[must_use]
pub fn menu_of(path: &str) -> Option<&str> {
    path.strip_prefix(PREFIX)
        .filter(|name| !name.is_empty() && !name.starts_with(['.', '-']) && !name.contains('/'))
}

async fn ask(program: &OsStr, root: &Path, ws: &str, limit: Duration) -> Reply {
    let child = tokio::process::Command::new(program)
        .args(["top", "menu", "--ws", ws])
        .env("OVERBRIDGE_ROOT", root)
        .env("OVERBRIDGE_CALLER", "daemon")
        .env_remove("OVERBRIDGE_NAME")
        .stdin(std::process::Stdio::null())
        .kill_on_drop(true)
        .output();
    let failed = |why: String| Reply::json(500, &json!({ "error": why }));

    match tokio::time::timeout(limit, child).await {
        Err(_elapsed) => failed("the menu read timed out".to_owned()),
        Ok(Err(fault)) => failed(format!("could not read the menu: {fault}")),
        Ok(Ok(out)) if !out.status.success() => {
            failed(String::from_utf8_lossy(&out.stderr).trim().to_owned())
        }
        Ok(Ok(out)) => serde_json::from_slice::<serde_json::Value>(&out.stdout).map_or_else(
            |fault| failed(fault.to_string()),
            |view| Reply::json(200, &view),
        ),
    }
}

pub async fn answer(root: PathBuf, ws: &str) -> Reply {
    match read_local_claims(&crate::files::meta_dir(&root), ws) {
        Ok(Some(_)) => {}
        Ok(None) => return Reply::json(404, &json!({ "error": format!("no workspace {ws}") })),
        Err(fault) => return Reply::json(500, &json!({ "error": fault.to_string() })),
    }

    ask(&crate::export_run::ob_program(), &root, ws, LIMIT).await
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    #[rstest]
    #[case("/view/menu/w1", Some("w1"))]
    #[case("/view/menu/", None)]
    #[case("/view/menu/..", None)]
    #[case("/view/menu/--force", None)]
    #[case("/view/menu/a/b", None)]
    fn a_workspace_is_named_by_one_segment(#[case] path: &str, #[case] want: Option<&str>) {
        assert_eq!(menu_of(path), want);
    }

    #[tokio::test]
    async fn an_unlisted_workspace_is_not_found() {
        let got = answer(PathBuf::from("/no/such/root"), "w1").await;

        assert_eq!(got.status, 404);
    }

    #[rstest]
    #[case("echo", 500)]
    #[case("false", 500)]
    #[case("/no/such/program", 500)]
    #[tokio::test]
    async fn a_child_that_prints_no_menu_is_an_error(#[case] program: &str, #[case] status: u16) {
        let got = ask(OsStr::new(program), Path::new("/tmp"), "w1", LIMIT).await;

        assert_eq!(got.status, status);
    }
}
