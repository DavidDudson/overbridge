use ob_perf::Views;
use ob_perf::gui::perf_of;
use pretty_assertions::assert_eq;

#[test]
fn a_long_list_is_cut_to_the_first_500_rows_of_its_ranking() {
    let denials: Vec<String> = (0..501)
        .map(|at| {
            format!(
                r#"{{"source":"guard","rule":"r{at}","reason":"","count":{at},"workspaces":[],"tools":[],"commandClasses":[],"firstAt":0,"lastAt":0}}"#
            )
        })
        .collect();
    let views = Views::parse(&format!(
        r#"{{"windows":{{"7d":{{"denials":[{}]}}}}}}"#,
        denials.join(",")
    ))
    .unwrap();

    let shown = perf_of("7d", &views, None, &[]).denials;

    assert_eq!(
        (
            shown.len(),
            shown[0].rule.as_str(),
            shown[499].rule.as_str()
        ),
        (500, "r500", "r1")
    );
}

/// Half idle, half as busy as a long-lived workspace.
fn long_history(workspaces: usize) -> String {
    let tallies = (0..25)
        .map(|at| format!(r#""mcp__server__tool_{at}":{{"count":40,"ms":9000}}"#))
        .collect::<Vec<_>>()
        .join(",");
    let rows: Vec<String> = (0..workspaces)
        .map(|at| match at % 2 {
            0 => format!(r#"{{"ws":"gh-repo-{at}","summary":{{}},"stages":[]}}"#),
            _ => format!(
                r#"{{"ws":"gh-repo-{at}","summary":{{"sessions":1,"turns":12,"turnMs":{at},"tools":{{{tallies}}},"bash":{{{tallies}}},"checks":{{{tallies}}}}},"stages":[{{"stage":"plan","entries":1,"wallMs":1000}}]}}"#
            ),
        })
        .collect();

    format!(
        r#"{{"windows":{{"7d":{{"workspaces":[{}]}}}}}}"#,
        rows.join(",")
    )
}

#[test]
fn a_long_history_fits_the_windows_reply_limit() {
    let views = Views::parse(&long_history(3000)).unwrap();

    let sizes: Vec<usize> = (0..3)
        .map(|_| {
            serde_json::to_string(&perf_of("7d", &views, None, &[]))
                .unwrap()
                .len()
        })
        .collect();

    assert!(
        sizes.iter().all(|size| *size < 4 * 1024 * 1024),
        "{sizes:?}"
    );
}

#[test]
fn a_workspace_in_its_first_turn_is_listed() {
    let views = Views::parse(
        r#"{"windows":{"7d":{"workspaces":[
            {"ws":"tooling","summary":{"tools":{"Read":{"count":1,"ms":5}}},"stages":[]},
            {"ws":"waiting","summary":{"blockedMs":5},"stages":[]},
            {"ws":"quiet","summary":{},"stages":[]}
        ]}}}"#,
    )
    .unwrap();

    let shown: Vec<String> = perf_of("7d", &views, None, &[])
        .workspaces
        .into_iter()
        .map(|row| row.ws)
        .collect();

    assert_eq!(shown, ["tooling", "waiting"]);
}

#[test]
fn a_dashboard_list_that_grows_with_workspaces_is_cut_to_500_rows() {
    let tasks: Vec<String> = (0..501)
        .map(|at| {
            format!(
                r#"{{"ws":"w{at}","left":1,"blocked":0,"acsMet":0,"acsSkipped":0,"acsOpen":0,"removed":false}}"#
            )
        })
        .collect();
    let views = Views::parse(&format!(
        r#"{{"windows":{{"7d":{{"tasks":[{}]}}}}}}"#,
        tasks.join(",")
    ))
    .unwrap();

    assert_eq!(perf_of("7d", &views, None, &[]).dashboard.tasks.len(), 500);
}

#[test]
fn idle_workspaces_are_left_out_and_the_rest_are_counted_before_the_cap() {
    let views = Views::parse(&long_history(3000)).unwrap();

    let shown = perf_of("7d", &views, None, &[]);

    assert_eq!(
        (
            shown.workspaces.len(),
            shown.dashboard.workspace_count.get(),
            shown.workspaces[0].ws.as_str(),
        ),
        (500, 1500.0, "gh-repo-2999")
    );
}
