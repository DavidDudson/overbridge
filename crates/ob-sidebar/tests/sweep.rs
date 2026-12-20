//! The sweep turn against a frozen golden of scripted server answers (`tests/golden/sweep.json`); edit it by hand, as there is no recorder.

#[cfg(test)]
mod cases {
    use ob_sidebar::{SweepTrigger, SweepTurn};
    use pretty_assertions::assert_eq;
    use serde_json::Value;

    /// Plays one script: the server's answer is read when it is asked, as the TypeScript did, and a throw is no answer.
    fn play(steps: &[Value]) -> Vec<SweepTurn> {
        let mut trigger = SweepTrigger::default();
        let mut pending: Option<bool> = Some(false);

        steps
            .iter()
            .map(|step| {
                pending = step.get("answer").map_or(pending, Value::as_bool);

                let turn = trigger.turn(step["now"].as_f64().expect("now"));

                if turn.ask_server {
                    trigger.answered(pending);
                }

                turn
            })
            .collect()
    }

    fn turn_of(value: &Value) -> SweepTurn {
        SweepTurn {
            ask_server: value["asked"] == 1,
            claim: value["claimed"] == 1,
        }
    }

    #[test]
    fn the_server_is_asked_every_ten_seconds_and_the_sidebar_claims_only_once_it_is_down() {
        let golden: Value =
            serde_json::from_str(include_str!("golden/sweep.json")).expect("golden json");

        for case in golden["cases"].as_array().expect("cases") {
            let want: Vec<SweepTurn> = case["turns"]
                .as_array()
                .expect("turns")
                .iter()
                .map(turn_of)
                .collect();

            assert_eq!(
                play(case["steps"].as_array().expect("steps")),
                want,
                "case {case}"
            );
        }
    }
}
