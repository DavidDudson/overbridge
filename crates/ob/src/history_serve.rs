use ob_shellview::Vocabulary;
use std::path::Path;
use std::time::{Duration, SystemTime};

use ob_history_native::{Asked, Served};
use obd_client::{CallOptions, Client, HISTORY_ROUTE, Reply};

const TIMEOUT: Duration = Duration::from_secs(10);

pub(crate) fn serve(argv: &[String], meta: &Path, vocabulary: Vocabulary) -> Served {
    from_server(argv).unwrap_or_else(|| {
        ob_history_native::serve_cli(argv, meta, &crate::worklist_cmd::top, vocabulary)
    })
}

fn from_server(argv: &[String]) -> Option<Served> {
    let client = Client::from_env(
        |key| std::env::var(key).ok(),
        rustix::process::getuid().as_raw(),
        &std::env::temp_dir(),
        Vec::new(),
        SystemTime::now(),
    );
    let asked = Asked {
        argv: argv.to_vec(),
        tz: std::env::var("TZ").ok(),
    };
    let options = CallOptions {
        timeout: Some(TIMEOUT),
        body: Some(serde_json::to_string(&asked).ok()?),
    };

    accepted(&client.call("POST", HISTORY_ROUTE, &options)?)
}

fn accepted(reply: &Reply) -> Option<Served> {
    (reply.status == 200)
        .then(|| serde_json::from_str(&reply.body).ok())
        .flatten()
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    const SERVED: &str = r#"{"code":0,"out":"a\n","err":""}"#;

    #[rstest]
    #[case::answered(200, SERVED, Some("a\n"))]
    #[case::behind(502, r#"{"error":"analytics is behind"}"#, None)]
    #[case::other_build(409, SERVED, None)]
    #[case::not_a_history_reply(200, "{}", None)]
    fn only_a_history_reply_replaces_the_files(
        #[case] status: u16,
        #[case] body: &str,
        #[case] out: Option<&str>,
    ) {
        let reply = Reply {
            status,
            body: body.to_owned(),
        };

        assert_eq!(accepted(&reply).map(|served| served.out).as_deref(), out);
    }
}
