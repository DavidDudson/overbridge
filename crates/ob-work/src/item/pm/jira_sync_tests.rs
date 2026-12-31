use std::cell::RefCell;

use pretty_assertions::assert_eq;
use rstest::rstest;

use super::*;

/// A ticket on a workflow: each status lists where it leads. Transition ids are the target names.
struct Fake {
    status: RefCell<String>,
    assignee: RefCell<Value>,
    workflow: Vec<(&'static str, Vec<&'static str>)>,
    writes: RefCell<Vec<String>>,
    graph: RefCell<Graph>,
}

impl Fake {
    fn at(status: &str) -> Self {
        Self {
            status: RefCell::new(status.to_owned()),
            assignee: RefCell::new(Value::Null),
            workflow: vec![
                ("To Do", vec!["Doing", "Blocked"]),
                ("Doing", vec!["Review"]),
                ("Review", vec!["Done"]),
                ("Done", vec!["To Do"]),
            ],
            writes: RefCell::default(),
            graph: RefCell::default(),
        }
    }

    fn knows(self, from: &str, to: &[&str]) -> Self {
        let edges = to
            .iter()
            .map(|name| ((*name).to_owned(), category(name).to_owned()))
            .collect();
        self.graph.borrow_mut().insert(from.to_owned(), edges);
        self
    }

    fn sync(&self) -> JiraSync<'_> {
        JiraSync {
            api: self,
            routes: self,
        }
    }
}

fn category(status: &str) -> &'static str {
    if status == "Done" {
        "done"
    } else {
        "indeterminate"
    }
}

impl JiraApi for Fake {
    fn call(&self, method: Method, path: &str, body: Option<&Value>) -> Result<Value, String> {
        let status = self.status.borrow().clone();

        if method == Method::Get && path.ends_with("/myself") {
            return Ok(json!({"accountId": "me"}));
        }

        if method == Method::Get && path.ends_with("/transitions") {
            let next: Vec<Value> = self
                .workflow
                .iter()
                .filter(|(from, _)| *from == status)
                .flat_map(|(_, to)| to)
                .map(|to| json!({"id": to, "to": {"name": to, "statusCategory": {"key": category(to)}}}))
                .collect();

            return Ok(json!({"transitions": next}));
        }

        if method == Method::Get {
            return Ok(json!({"fields": {
                "status": {"name": status, "statusCategory": {"key": category(&status)}},
                "project": {"key": "ENG"},
                "issuetype": {"name": "Task"},
                "assignee": *self.assignee.borrow(),
            }}));
        }
        let body = body.cloned().unwrap_or_default();

        if path.ends_with("/assignee") {
            self.writes.borrow_mut().push(format!("assign {body}"));
        } else {
            let id = text(&body, "/transition/id").unwrap();
            self.writes.borrow_mut().push(format!("move {id}"));
            self.status.replace(id);
        }

        Ok(Value::Null)
    }
}

impl Routes for Fake {
    fn learn(&self, _: &str, from: &str, edges: Edges) -> Graph {
        self.graph.borrow_mut().insert(from.to_owned(), edges);
        self.graph.borrow().clone()
    }
}

#[rstest]
#[case::direct(Fake::at("To Do"), "doing", &["move Doing"])]
#[case::through_the_learned_map(
    Fake::at("To Do").knows("Doing", &["Review"]),
    "Review",
    &["move Doing", "move Review"]
)]
#[case::already_there(Fake::at("Review"), "Review", &[])]
#[case::past_the_target(Fake::at("Review"), "Doing", &[])]
#[case::finished(Fake::at("Done"), "To Do", &[])]
fn moves_toward_the_target(#[case] fake: Fake, #[case] target: &str, #[case] moves: &[&str]) {
    fake.sync()
        .move_to(
            "ENG-1",
            target,
            &["Review"].repeat(usize::from(target == "Doing")),
        )
        .unwrap();

    assert_eq!(*fake.writes.borrow(), moves);
}

#[rstest]
#[case::nothing_learned(Fake::at("To Do"))]
#[case::only_through_done(Fake::at("To Do").knows("Blocked", &["Done"]).knows("Done", &["Review"]))]
fn leaves_a_ticket_with_no_known_route(#[case] fake: Fake) {
    let refused = fake.sync().move_to("ENG-1", "Review", &[]).unwrap_err();

    assert_eq!(refused, "jira: ENG-1: no known route from To Do to Review");
    assert!(fake.writes.borrow().is_empty());
}

#[rstest]
#[case::unassigned(Value::Null, &[r#"assign {"accountId":"me"}"#])]
#[case::held(json!({"accountId": "other"}), &[])]
fn assigns_only_a_ticket_nobody_holds(#[case] holder: Value, #[case] writes: &[&str]) {
    let fake = Fake::at("To Do");
    fake.assignee.replace(holder);

    fake.sync().assign("ENG-1").unwrap();

    assert_eq!(*fake.writes.borrow(), writes);
}

#[rstest]
#[case::mine(json!({"accountId": "me"}), &[r#"assign {"accountId":null}"#])]
#[case::taken_over(json!({"accountId": "other"}), &[])]
fn unassigns_only_the_user(#[case] holder: Value, #[case] writes: &[&str]) {
    let fake = Fake::at("To Do");
    fake.assignee.replace(holder);

    fake.sync().unassign("ENG-1").unwrap();

    assert_eq!(*fake.writes.borrow(), writes);
}
