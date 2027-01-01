//! `overbridge whoami`: the workspace this process is bound to.

use ob_cli::Env;

use crate::{Exit, Io};

/// Prints the workspace name; outside a workspace it fails.
pub(crate) fn run(env: &Env, io: &mut Io<'_>) -> Exit {
    let Some(name) = &env.name else {
        writeln!(io.err, "overbridge: not inside a workspace").unwrap_or_default();

        return Exit::Code(1);
    };

    match writeln!(io.out, "{name}") {
        Ok(()) => Exit::Code(0),
        Err(_) => Exit::Code(1),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use std::path::PathBuf;

    fn env(name: Option<&str>) -> Env {
        Env {
            root: PathBuf::from("/r"),
            cwd: PathBuf::from("/r"),
            name: name.map(str::to_owned),
            vocabulary: ob_provider_all::PROVIDERS.vocabulary(),
        }
    }

    fn go(name: Option<&str>) -> (Exit, String, String) {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let exit = run(
            &env(name),
            &mut Io {
                now_ms: 0,
                out: &mut out,
                err: &mut err,
            },
        );

        (
            exit,
            String::from_utf8_lossy(&out).into_owned(),
            String::from_utf8_lossy(&err).into_owned(),
        )
    }

    #[test]
    fn bound_workspace_is_printed_and_none_fails_as_typescript_does() {
        assert_eq!(
            go(Some("ws1")),
            (Exit::Code(0), "ws1\n".to_owned(), String::new())
        );
        assert_eq!(
            go(None),
            (
                Exit::Code(1),
                String::new(),
                "overbridge: not inside a workspace\n".to_owned()
            )
        );
    }
}
