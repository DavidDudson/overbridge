//! Which held workspaces resume by themselves.

use ob_proto::state::{Standing, Workspace};
use rstest::rstest;
use serde_json::{Value, json};

#[rstest]
#[case::nothing(json!({}), false, None)]
#[case::waits(json!({"waits": [{"kind": "a-newer-kind", "since": "x"}]}), false, Some(Standing::Paused))]
#[case::stranded(json!({"waits": [{"kind": "after", "since": "x"}], "stranded": {"at": "x", "why": "w"}}), false, Some(Standing::Iceboxed))]
#[case::stranded_inbox_wait(json!({"iceboxed": {"since": "x", "reason": "inbox-wait"}, "stranded": {"at": "x", "why": "w"}}), false, Some(Standing::Iceboxed))]
#[case::stranded_check_wait(json!({"iceboxed": {"since": "x", "reason": "check-wait"}, "stranded": {"at": "x", "why": "w"}}), false, Some(Standing::Paused))]
#[case::old_hand_icebox(json!({"iceboxed": {"since": "x"}}), false, Some(Standing::Iceboxed))]
#[case::old_block(json!({"iceboxed": {"since": "x", "blocked": {"on": {"ws": "b"}}}}), false, Some(Standing::Paused))]
#[case::gone_block(json!({"iceboxed": {"since": "x", "blocked": {"gone": {"at": "x", "why": "w"}}}}), false, Some(Standing::Iceboxed))]
#[case::lost_item(json!({"iceboxed": {"since": "x", "reason": "blocked"}}), true, Some(Standing::Iceboxed))]
#[case::pressure(json!({"iceboxed": {"since": "x", "reason": "paused"}}), false, Some(Standing::Paused))]
#[case::checks(json!({"iceboxed": {"since": "x", "reason": "check-wait"}}), false, Some(Standing::Paused))]
#[case::inbox(json!({"iceboxed": {"since": "x", "reason": "inbox-wait"}}), false, Some(Standing::Paused))]
#[case::armada(json!({"iceboxed": {"since": "x", "reason": "armada-paused"}}), false, Some(Standing::Iceboxed))]
#[case::newer(json!({"iceboxed": {"since": "x", "reason": "later"}}), false, Some(Standing::Iceboxed))]
#[case::review(json!({"iceboxed": {"since": "x", "reason": "local review"}}), true, Some(Standing::LocalReview))]
fn a_workspace_stands_as(
    #[case] record: Value,
    #[case] lost: bool,
    #[case] want: Option<Standing>,
) {
    let mut stored = json!({"created": "x", "repos": {}});
    if let (Value::Object(all), Value::Object(fields)) = (&mut stored, record) {
        all.extend(fields);
    }
    let workspace: Workspace = serde_json::from_value(stored).expect("a workspace");

    assert_eq!(workspace.standing(lost), want);
}
