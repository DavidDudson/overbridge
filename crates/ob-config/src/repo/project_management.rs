use super::{
    BRANCH_PLACEHOLDERS, Obj, PM_KEYS, PM_NAMES, PR_SCOPES, Problems, SYNC_KEYS, SYNC_STATUSES,
    Value, WORKLIST_SCOPES, WORKSPACE_PLACEHOLDERS, def, is_worklist_project, js_keys, json,
    present, put, template_problems,
};

fn template_key(pred: &mut Problems, pm: &Obj, key: &str, allowed: &[&str]) -> Option<String> {
    let text = pred.string(pm, key, "project-management", false);

    if let Some(template) = present(text.as_ref()) {
        for problem in template_problems(template, allowed, true) {
            pred.add(&format!("project-management.{key}"), &problem);
        }
    }

    text
}

fn branch_types(pred: &mut Problems, pm: &Obj) -> Option<Obj> {
    let types = def(pm, "branch-types")?;
    let Value::Object(types) = types else {
        pred.add(
            "project-management.branch-types",
            "expected a mapping of item type to branch type",
        );

        return None;
    };
    let mut out = Obj::new();

    for ty in js_keys(types) {
        if let Some(value) = pred.string(types, ty, "project-management.branch-types", true) {
            out.insert(ty.clone(), value.into());
        }
    }

    Some(out)
}

/// An explicitly empty JQL is kept.
fn parse_worklist_jql(pred: &mut Problems, pm: &Obj, path: &str) -> Option<String> {
    if pm.get("worklist-jql").and_then(Value::as_str) == Some("") {
        return Some(String::new());
    }

    pred.string(pm, "worklist-jql", path, false)
}

fn check_worklist_project(pred: &mut Problems, value: Option<&String>) {
    let Some(project) = present(value) else {
        return;
    };

    if !is_worklist_project(project) {
        pred.add(
            "project-management.worklist-project",
            "expected <owner>/<number> or a project number, e.g. DavidDudson/2",
        );
    }
}

/// The `sync.status` block: the status each stage writes, and on GitHub the board that holds it. A block with a
/// `project` names a GitHub board, so a jira repo that inherits one from root defaults ignores it.
fn sync_status(pred: &mut Problems, block: &Obj, jira: bool) -> Option<Value> {
    let path = "project-management.sync.status";
    let Value::Object(status) = def(block, "status")? else {
        pred.add(path, "expected a mapping with project and status names");

        return None;
    };

    if jira && def(status, "project").is_some() {
        return None;
    }
    let keys: Vec<&str> = std::iter::once("project")
        .chain(SYNC_STATUSES.iter().map(|(key, _)| *key))
        .collect();
    pred.unknown_keys(status, &keys, path);
    let project = if jira {
        None
    } else {
        Some(pred.string(status, "project", path, true)?)
    };

    if let Some(project) = &project
        && (!project.contains('/') || !is_worklist_project(project))
    {
        pred.add(&format!("{path}.project"), "expected <owner>/<number>");
    }
    let names = SYNC_STATUSES.iter().filter_map(|(key, name)| {
        let option = pred.string(status, key, path, false)?;

        Some(((*name).to_owned(), Value::from(option)))
    });
    let out: Obj = project
        .map(|project| ("project".to_owned(), Value::from(project)))
        .into_iter()
        .chain(names.collect::<Vec<_>>())
        .collect();

    (!out.is_empty()).then_some(Value::Object(out))
}

/// The `sync.fields` map: a Jira field id to the value a blank one takes.
fn sync_fields(pred: &mut Problems, block: &Obj) -> Option<Value> {
    let path = "project-management.sync.fields";
    let Value::Object(fields) = def(block, "fields")? else {
        pred.add(path, "expected a mapping of field id to value");

        return None;
    };

    for (id, value) in fields {
        if value.is_null() {
            pred.add(&format!("{path}.{id}"), "expected a value");
        }
    }

    (!fields.is_empty()).then(|| Value::Object(fields.clone()))
}

/// The `sync` block in its resolved form; none when it turns nothing on.
fn sync(pred: &mut Problems, pm: &Obj, name: Option<&str>) -> Option<Value> {
    let path = "project-management.sync";
    let Value::Object(block) = def(pm, "sync")? else {
        pred.add(path, "expected a mapping such as { assign: true }");

        return None;
    };
    pred.unknown_keys(block, SYNC_KEYS, path);

    let assign = match def(block, "assign") {
        None => false,
        Some(Value::Bool(on)) => *on,
        Some(_) => {
            pred.add(&format!("{path}.assign"), "expected true or false");
            false
        }
    };

    let on: Obj = [
        ("assign", assign.then(|| Value::from(true))),
        ("status", sync_status(pred, block, name == Some("jira"))),
        (
            "fields",
            sync_fields(pred, block).filter(|_| name == Some("jira")),
        ),
        (
            "estimateField",
            pred.string(block, "estimate-field", path, false)
                .filter(|field| name == Some("jira") && !field.is_empty())
                .map(Value::from),
        ),
        (
            "labels",
            pred.string_list(block, "labels", path)
                .filter(|labels| name == Some("jira") && !labels.is_empty())
                .map(|labels| json!(labels)),
        ),
    ]
    .into_iter()
    .filter_map(|(key, value)| Some((key.to_owned(), value?)))
    .collect();

    (!on.is_empty()).then_some(Value::Object(on))
}

pub(super) fn project_management(pred: &mut Problems, raw: &Obj, config: &mut Value) {
    let Some(pm) = def(raw, "project-management") else {
        return;
    };
    let Value::Object(pm) = pm else {
        pred.add(
            "project-management",
            "expected a mapping with name and project",
        );

        return;
    };
    let path = "project-management";

    pred.unknown_keys(pm, PM_KEYS, path);
    let name_text = pred.string(pm, "name", path, true);
    let name = pred.one_of(name_text.as_deref(), PM_NAMES, "project-management.name");
    let project = pred.string(pm, "project", path, true);
    let url = pred.string(pm, "url", path, false);
    let tech_debt = pred.string(pm, "tech-debt", path, false);
    let branch = template_key(pred, pm, "branch", BRANCH_PLACEHOLDERS);
    let workspace = template_key(pred, pm, "workspace", WORKSPACE_PLACEHOLDERS);

    let issue_type = pred.string(pm, "issue-type", path, false);
    let worklist_jql = parse_worklist_jql(pred, pm, path);
    let scope_text = pred.string(pm, "worklist-scope", path, false);
    let worklist_scope = pred.one_of(
        scope_text.as_deref(),
        WORKLIST_SCOPES,
        "project-management.worklist-scope",
    );
    let worklist_project = pred.string(pm, "worklist-project", path, false);
    let pr_scope_text = pred.string(pm, "pr-scope", path, false);
    let pr_scope = pred.one_of(
        pr_scope_text.as_deref(),
        PR_SCOPES,
        "project-management.pr-scope",
    );

    check_worklist_project(pred, worklist_project.as_ref());

    let worklist_statuses = pred.string_list(pm, "worklist-statuses", path);
    let joins = super::bool_or_true(pred, pm, "worklist-join", path);
    let branch_types = branch_types(pred, pm);
    let sync = sync(pred, pm, name);

    let (Some(name), Some(project)) = (name, project.filter(|sval| !sval.is_empty())) else {
        return;
    };
    let mut out = Obj::new();
    out.insert("name".into(), name.into());
    out.insert("project".into(), project.into());

    let text = |value: &Option<String>| present(value.as_ref()).map(|val| Value::from(val.clone()));
    let optional = [
        ("url", text(&url)),
        ("techDebt", text(&tech_debt)),
        ("branch", text(&branch)),
        ("workspace", text(&workspace)),
        ("issueType", text(&issue_type)),
        ("branchTypes", branch_types.map(Value::Object)),
        ("worklistJql", worklist_jql.map(Value::from)),
        ("worklistScope", worklist_scope.map(Value::from)),
        ("worklistProject", text(&worklist_project)),
        (
            "worklistStatuses",
            worklist_statuses.map(|statuses| json!(statuses)),
        ),
        ("worklistJoin", (!joins).then(|| Value::from(false))),
        ("prScope", pr_scope.map(Value::from)),
        ("sync", sync),
    ];

    out.extend(
        optional
            .into_iter()
            .filter_map(|(key, value)| Some((key.to_owned(), value?))),
    );

    put(config, "projectManagement", Value::Object(out));
}
