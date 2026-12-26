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
