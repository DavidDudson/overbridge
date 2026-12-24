//! What the pane says about a `/refresh/perf` reply.

use pretty_assertions::assert_eq;

#[test]
fn a_reply_that_names_an_error_is_a_notice() {
    let replies = [
        (202, r#"{"queued":"perf"}"#),
        (202, r#"{"queued":"perf","error":"cannot read state.json"}"#),
        (502, r#"{"error":"disk full"}"#),
        (404, ""),
    ];

    assert_eq!(
        replies.map(|(status, body)| ob_perf_cmd::refresh_outcome(status, body)),
        [
            Ok(()),
            Err("perf.json not rebuilt: cannot read state.json".to_owned()),
            Err("perf.json not rebuilt: disk full".to_owned()),
            Err("perf.json could not be rebuilt. Showing the last views".to_owned()),
        ]
    );
}
