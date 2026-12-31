//! The work list and PR lists obd holds, as a command asks for them.

use ob_cmd::Server;

#[must_use]
pub fn held_worklist(server: &dyn Server) -> Option<serde_json::Value> {
    let (status, body) = server.get("/view/worklist/rows")?;

    serde_json::from_str(&body).ok().filter(|_| status == 200)
}

#[must_use]
pub fn held_list(server: &dyn Server, kind: &str) -> Option<serde_json::Value> {
    let (status, body) = server.get(&format!("/view/prlist/{kind}"))?;

    serde_json::from_str(&body).ok().filter(|_| status == 200)
}

#[must_use]
pub fn held_lists(server: &dyn Server) -> ob_prlist::Lists {
    let held = |kind| held_list(server, kind).map(std::sync::Arc::new);

    ob_prlist::Lists {
        prs: held("prs"),
        reviews: held("reviews"),
    }
}
