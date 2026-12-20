//! The PRs a top cache names against what the TypeScript made of them (`tests/golden/links.json`, made by `tests/golden/record-links.ts`).

#[cfg(test)]
mod cases {
    use ob_sidebar::{Link, QueueView, checks_of, prs_of, stacks_of};
    use pretty_assertions::assert_eq;
    use serde_json::{Value, json};

    fn golden() -> Value {
        serde_json::from_str(include_str!("golden/links.json")).expect("golden json")
    }

    fn links(case: &Value) -> Vec<Link> {
        serde_json::from_value(case["links"].clone()).expect("links")
    }

    #[test]
    fn stacks_and_claimed_prs_match() {
        for case in golden()["cases"].as_array().expect("cases") {
            let stacks: Vec<Value> = stacks_of(&links(case))
                .iter()
                .map(|stack| json!({ "prs": stack.prs, "current": stack.current, "reached": stack.reached }))
                .collect();
            let prs: Vec<Value> = prs_of(&links(case))
                .iter()
                .map(|pr| json!({ "number": pr.number, "status": pr.status }))
                .collect();

            assert_eq!(Value::Array(stacks), case["stacks"], "stacks of {case}");
            assert_eq!(Value::Array(prs), case["prs"], "prs of {case}");
        }
    }

    #[test]
    fn checks_count_running_and_waiting_per_workspace() {
        for case in golden()["queues"].as_array().expect("queues") {
            let queue: Option<QueueView> =
                serde_json::from_value(case["queue"].clone()).expect("queue");
            let out = checks_of(queue.as_ref(), case["ws"].as_str().expect("ws")).map_or(
                Value::Null,
                |checks| json!({ "running": checks.running, "waiting": checks.waiting }),
            );

            assert_eq!(out, case["out"], "checks of {case}");
        }
    }
}
