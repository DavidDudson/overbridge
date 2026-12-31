//! The reviewer view's parts, read from GraphQL reply nodes. `ob_prlist` judges them.

use ob_prlist::{Author, Check, Thread};
use serde_json::Value;

use crate::query::{nodes_of, obj_of, str_of};

/// The `author` of a reply node.
pub(crate) fn author_of(node: &Value) -> Author {
    let author = obj_of(node, "author");
    Author {
        login: author
            .and_then(|author| str_of(author, "login"))
            .map(str::to_owned),
        kind: author
            .and_then(|author| str_of(author, "__typename"))
            .map(str::to_owned),
    }
}

/// A check from a `contexts` node.
pub(crate) fn check_of(node: &Value) -> Check {
    let own = |key: &str| str_of(node, key).map(str::to_owned);
    Check {
        name: own("name"),
        context: own("context"),
        status: own("status"),
        conclusion: own("conclusion"),
        state: own("state"),
        details_url: own("detailsUrl"),
        target_url: own("targetUrl"),
        started_at: own("startedAt"),
    }
}

/// The threads in a `reviewThreads` connection.
pub(crate) fn threads_of(connection: Option<&Value>) -> Vec<Thread> {
    nodes_of(connection)
        .into_iter()
        .map(|thread| Thread {
            resolved: thread.get("isResolved").and_then(Value::as_bool) == Some(true),
            opener: nodes_of(thread.get("comments"))
                .first()
                .map_or_default(|first| author_of(first)),
        })
        .collect()
}
