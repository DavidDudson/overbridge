//! `project-management`: the item tracker block, checked key by key with the TypeScript error text.

use super::{
    BRANCH_PLACEHOLDERS, Obj, PM_KEYS, PM_NAMES, Problems, Value, WORKLIST_SCOPES,
    WORKSPACE_PLACEHOLDERS, def, is_worklist_project, js_keys, json, present, put,
    template_problems,
};

/// A `project-management` template key: its text, and a problem for each placeholder that is not allowed.
fn template_key(pred: &mut Problems, pm: &Obj, key: &str, allowed: &[&str]) -> Option<String> {
    let text = pred.string(pm, key, "project-management", false);

    if let Some(template) = present(text.as_ref()) {
        for problem in template_problems(template, allowed, true) {
            pred.add(&format!("project-management.{key}"), &problem);
        }
    }

    text
}

/// `project-management.branch-types`: item type to branch type.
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
    let worklist_jql = if pm.get("worklist-jql").and_then(Value::as_str) == Some("") {
        Some(String::new())
    } else {
        pred.string(pm, "worklist-jql", path, false)
    };
    let scope_text = pred.string(pm, "worklist-scope", path, false);
    let worklist_scope = pred.one_of(
        scope_text.as_deref(),
        WORKLIST_SCOPES,
        "project-management.worklist-scope",
    );
    let worklist_project = pred.string(pm, "worklist-project", path, false);

    if let Some(project) = present(worklist_project.as_ref())
        && !is_worklist_project(project)
    {
        pred.add(
            "project-management.worklist-project",
            "expected <owner>/<number> or a project number, e.g. DavidDudson/2",
        );
    }

    let worklist_statuses = pred.string_list(pm, "worklist-statuses", path);
    let branch_types = branch_types(pred, pm);

    let (Some(name), Some(project)) = (name, project.filter(|sval| !sval.is_empty())) else {
        return;
    };
    let mut out = Obj::new();
    out.insert("name".into(), name.into());
    out.insert("project".into(), project.into());

    for (key, value) in [
        ("url", &url),
        ("techDebt", &tech_debt),
        ("branch", &branch),
        ("workspace", &workspace),
        ("issueType", &issue_type),
    ] {
        if let Some(val) = present(value.as_ref()) {
            out.insert(key.into(), val.clone().into());
        }
    }

    if let Some(types) = branch_types {
        out.insert("branchTypes".into(), Value::Object(types));
    }

    if let Some(jql) = worklist_jql {
        out.insert("worklistJql".into(), jql.into());
    }

    if let Some(scope) = worklist_scope {
        out.insert("worklistScope".into(), scope.into());
    }

    if let Some(project) = present(worklist_project.as_ref()) {
        out.insert("worklistProject".into(), project.clone().into());
    }

    if let Some(statuses) = worklist_statuses {
        out.insert("worklistStatuses".into(), json!(statuses));
    }

    put(config, "projectManagement", Value::Object(out));
}
