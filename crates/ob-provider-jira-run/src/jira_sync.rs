//! What the tracker sync writes to a Jira ticket, over the REST API. Transition ids are read each time. Only the
//! status names seen are kept, as a map that gives the shortest route where no single transition reaches the target.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use serde_json::{Value, json};

/// The status category of a finished ticket. No route passes through one.
const DONE: &str = "done";
/// How many transitions one move may make.
const MAX_HOPS: usize = 10;

/// The statuses one status leads to, each with its category.
pub(crate) type Edges = BTreeMap<String, String>;
/// The moves seen so far, keyed by the status they start from.
pub(crate) type Graph = BTreeMap<String, Edges>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Method {
    Get,
    Put,
    Post,
}

/// One Jira REST call; the error says why it failed.
pub(crate) trait JiraApi {
    /// Send one request.
    ///
    /// # Errors
    /// Why the call failed.
    fn call(&self, method: Method, path: &str, body: Option<&Value>) -> Result<Value, String>;
}

/// Where the learned maps are kept, one for each project and issue type.
pub(crate) trait Routes {
    /// Replace what `from` leads to in the map of `scope`, and answer that map.
    fn learn(&self, scope: &str, from: &str, edges: Edges) -> Graph;
}

struct Ticket {
    status: String,
    category: String,
    scope: String,
    assignee: Option<Value>,
}

struct Transition {
    id: String,
    to: String,
    category: String,
}

fn text(value: &Value, pointer: &str) -> Option<String> {
    value
        .pointer(pointer)
        .and_then(Value::as_str)
        .map(str::to_owned)
}

fn same(one: &str, two: &str) -> bool {
    one.to_lowercase() == two.to_lowercase()
}

/// The first status to move to on a shortest known route from `from` to `to`.
fn first_hop<'map>(graph: &'map Graph, from: &str, to: &str) -> Option<&'map str> {
    let edges_of = |status: &str| {
        graph
            .iter()
            .find(|(name, _)| same(name, status))
            .into_iter()
            .flat_map(|(_, edges)| edges)
    };
    let mut seen = BTreeSet::from([from.to_lowercase()]);
    let mut queue: VecDeque<(&str, Option<&'map str>)> = VecDeque::from([(from, None)]);

    while let Some((at, first)) = queue.pop_front() {
        for (next, category) in edges_of(at) {
            let hop = first.unwrap_or(next);

            if same(next, to) {
                return Some(hop);
            }

            if category != DONE && seen.insert(next.to_lowercase()) {
                queue.push_back((next, Some(hop)));
            }
        }
    }

    None
}

/// The account field that names a user: Cloud uses `accountId`, Data Center `name`.
fn user_key(user: &Value) -> Option<(&'static str, &str)> {
    ["accountId", "name"]
        .into_iter()
        .find_map(|key| Some((key, user.get(key)?.as_str()?)))
}

/// The ticket writes of the sync.
pub(crate) struct JiraSync<'run> {
    pub(crate) api: &'run dyn JiraApi,
    pub(crate) routes: &'run dyn Routes,
}

impl JiraSync<'_> {
    fn ticket(&self, key: &str) -> Result<Ticket, String> {
        let path = format!("/rest/api/2/issue/{key}?fields=assignee,status,issuetype,project");
        let issue = self.api.call(Method::Get, &path, None)?;
        let need = |pointer: &str| {
            text(&issue, pointer).ok_or_else(|| format!("jira: {key} has no {pointer}"))
        };

        Ok(Ticket {
            status: need("/fields/status/name")?,
            category: need("/fields/status/statusCategory/key")?,
            scope: format!(
                "{} {}",
                need("/fields/project/key")?,
                need("/fields/issuetype/name")?
            ),
            assignee: issue
                .pointer("/fields/assignee")
                .filter(|who| !who.is_null())
                .cloned(),
        })
    }

    pub(crate) fn is_open(&self, key: &str) -> Result<bool, String> {
        Ok(self.ticket(key)?.category != DONE)
    }

    fn set_assignee(&self, key: &str, field: &str, who: Option<&str>) -> Result<(), String> {
        let path = format!("/rest/api/2/issue/{key}/assignee");

        self.api
            .call(Method::Put, &path, Some(&json!({ field: who })))
            .map(drop)
    }

    fn me(&self) -> Result<Value, String> {
        self.api.call(Method::Get, "/rest/api/2/myself", None)
    }

    /// Assign the user to an open ticket nobody holds; whether this call did.
    pub(crate) fn assign(&self, key: &str) -> Result<bool, String> {
        let ticket = self.ticket(key)?;

        if ticket.assignee.is_some() || ticket.category == DONE {
            return Ok(false);
        }
        let me = self.me()?;
        let (field, who) = user_key(&me).ok_or("jira: cannot read your account")?;

        self.set_assignee(key, field, Some(who)).map(|()| true)
    }

    /// Take the assignee off when it is still the user.
    pub(crate) fn unassign(&self, key: &str) -> Result<(), String> {
        let ticket = self.ticket(key)?;
        let me = self.me()?;
        let held = ticket.assignee.as_ref().and_then(user_key);

        match (held, user_key(&me)) {
            (Some((field, held)), Some((_, mine))) if held == mine => {
                self.set_assignee(key, field, None)
            }
            _ => Ok(()),
        }
    }

    fn transitions(&self, key: &str) -> Result<Vec<Transition>, String> {
        let path = format!("/rest/api/2/issue/{key}/transitions");
        let read = self.api.call(Method::Get, &path, None)?;

        Ok(read
            .get("transitions")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|each| {
                Some(Transition {
                    id: text(each, "/id")?,
                    to: text(each, "/to/name")?,
                    category: text(each, "/to/statusCategory/key")?,
                })
            })
            .collect())
    }

    /// Move the ticket to `target`, one transition at a time. A ticket at the target, at one of the `later` statuses, or
    /// done already is left alone. Whether the ticket moved.
    pub(crate) fn move_to(&self, key: &str, target: &str, later: &[&str]) -> Result<bool, String> {
        let ticket = self.ticket(key)?;
        let past = later.iter().any(|name| same(name, &ticket.status));
        let mut at = ticket.status;
        let mut visited = BTreeSet::from([at.to_lowercase()]);

        if past || same(&at, target) {
            return Ok(false);
        }

        for hop in 0..MAX_HOPS {
            let live = self.transitions(key)?;
            let edges = live
                .iter()
                .map(|each| (each.to.clone(), each.category.clone()))
                .collect();
            let graph = self.routes.learn(&ticket.scope, &at, edges);

            // a done ticket stays done, but its transitions are still worth learning
            if hop == 0 && ticket.category == DONE {
                return Ok(false);
            }
            let next = first_hop(&graph, &at, target)
                .and_then(|name| live.iter().find(|each| same(&each.to, name)))
                .filter(|each| visited.insert(each.to.to_lowercase()))
                .ok_or_else(|| format!("jira: {key}: no known route from {at} to {target}"))?;
            let path = format!("/rest/api/2/issue/{key}/transitions");
            let body = json!({"transition": {"id": next.id}});

            self.api.call(Method::Post, &path, Some(&body))?;

            if same(&next.to, target) {
                return Ok(true);
            }
            at.clone_from(&next.to);
        }

        Err(format!(
            "jira: {key}: {target} is more than {MAX_HOPS} moves away, stopped at {at}"
        ))
    }
}

#[cfg(test)]
#[path = "jira_sync_tests.rs"]
mod tests;
