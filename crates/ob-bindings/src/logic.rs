//! What a binding acts on, what it is told and what the footer says after.

use ob_termtext::flat_line;

use crate::types::KeyBinding;

pub const BINDING_TIMEOUT_MS: u64 = 30_000;

/// As `timeout(1)` reports it.
const TIMED_OUT_CODE: i32 = 124;

/// Unset fields are left out of the environment.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BindingTarget {
    /// The workspace holding the row.
    pub name: Option<String>,
    pub item: Option<String>,
    pub item_url: Option<String>,
    pub repo: Option<String>,
    pub pr: Option<u64>,
    pub pr_url: Option<String>,
}

#[must_use]
pub fn ticket_target(id: &str, url: &str, repo: &str, ws: Option<&str>) -> BindingTarget {
    BindingTarget {
        name: ws.map(str::to_owned),
        item: Some(id.to_owned()),
        item_url: Some(url.to_owned()),
        repo: Some(repo.to_owned()),
        ..BindingTarget::default()
    }
}

/// `repo` is `owner/name`.
#[must_use]
pub fn pr_target(number: u64, url: &str, repo: &str, ws: Option<&str>) -> BindingTarget {
    BindingTarget {
        name: ws.map(str::to_owned),
        repo: Some(repo.to_owned()),
        pr: Some(number),
        pr_url: Some(url.to_owned()),
        ..BindingTarget::default()
    }
}

/// Beyond `OVERBRIDGE_ROOT` and `OVERBRIDGE_SELF`; unset and empty ones are left out.
#[must_use]
pub fn binding_env(target: &BindingTarget, input: Option<&str>) -> Vec<(&'static str, String)> {
    let pairs = [
        ("OVERBRIDGE_NAME", target.name.clone()),
        ("OVERBRIDGE_ITEM", target.item.clone()),
        ("OVERBRIDGE_ITEM_URL", target.item_url.clone()),
        ("OVERBRIDGE_REPO", target.repo.clone()),
        ("OVERBRIDGE_PR", target.pr.map(|number| number.to_string())),
        ("OVERBRIDGE_PR_URL", target.pr_url.clone()),
        ("OVERBRIDGE_INPUT", input.map(str::to_owned)),
    ];

    pairs
        .into_iter()
        .filter_map(|(name, value)| {
            value
                .filter(|text| !text.is_empty())
                .map(|text| (name, text))
        })
        .collect()
}

#[must_use]
pub fn send_text_of(binding: &KeyBinding, input: Option<&str>) -> String {
    let send = binding.send.as_deref().unwrap_or_default();

    flat_line(
        &input
            .filter(|text| !text.is_empty())
            .map_or_else(|| send.to_owned(), |text| format!("{send} {text}")),
    )
}

#[must_use]
pub fn send_target_of(binding: &KeyBinding, target: &BindingTarget) -> Option<String> {
    binding.to.clone().or_else(|| target.name.clone())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    pub ok: bool,
    pub message: String,
}

#[must_use]
pub fn run_outcome(label: &str, code: i32, stderr: &str) -> Outcome {
    let (ok, message) = if code == 0 {
        (true, format!("{label}: done"))
    } else if code == TIMED_OUT_CODE {
        (
            false,
            format!(
                "{label}: stopped after {} s",
                BINDING_TIMEOUT_MS.div_euclid(1000)
            ),
        )
    } else {
        let first = stderr
            .lines()
            .map(str::trim)
            .find(|line| !line.is_empty())
            .map_or_else(|| format!("exit code {code}"), str::to_owned);

        (false, format!("{label}: {first}"))
    };

    Outcome { ok, message }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClaimedBranch {
    pub ws: String,
    pub repo: String,
    pub branch: String,
}

fn all_digits(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit())
}

/// Providers' branch names: a GitHub number at the start or after `/` or `#`, followed by `-` or the end; any other id
/// as a whole word (`feat/ENG-12-title`), in any case.
#[must_use]
pub fn branch_names_item(branch: &str, id: &str) -> bool {
    let lower = branch.to_lowercase();
    let wanted = id.to_lowercase();
    let numeric = all_digits(id);

    lower.match_indices(&wanted).any(|(start, found)| {
        let before = lower.get(..start).and_then(|head| head.chars().next_back());
        let after = lower
            .get(start.saturating_add(found.len())..)
            .and_then(|tail| tail.chars().next());

        if numeric {
            matches!(before, None | Some('/' | '#')) && matches!(after, None | Some('-'))
        } else {
            !before.is_some_and(|letter| letter.is_ascii_alphanumeric())
                && !after.is_some_and(|letter| letter.is_ascii_digit())
        }
    })
}

/// A GitHub number names an item of its own repo only; a key such as `ENG-12` names it in any of `repos`.
#[must_use]
pub fn workspace_for_item<'a>(
    claims: &'a [ClaimedBranch],
    id: &str,
    repos: &[String],
) -> Option<&'a str> {
    let any_repo = !all_digits(id);

    claims
        .iter()
        .find(|claim| {
            (any_repo || repos.contains(&claim.repo)) && branch_names_item(&claim.branch, id)
        })
        .map(|claim| claim.ws.as_str())
}

/// `N note   T ticket sync`, or "" with none.
#[must_use]
pub fn binding_legend(list: &[KeyBinding]) -> String {
    list.iter()
        .map(|binding| format!("{} {}", binding.key, binding.label))
        .collect::<Vec<_>>()
        .join("   ")
}
