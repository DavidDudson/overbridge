/// One digit each.
const PICKABLE: usize = 9;

/// Digits pick, at most nine.
#[must_use]
pub fn repo_prompt(key: &str, repos: &[&str]) -> String {
    let offered: Vec<String> = repos
        .iter()
        .take(PICKABLE)
        .enumerate()
        .map(|(at, repo)| format!("{} {repo}", at.saturating_add(1)))
        .collect();

    format!("start {key} in: {}   esc cancel", offered.join("  "))
}

#[must_use]
pub fn pick_repo<'a>(key: &str, repos: &[&'a str]) -> Option<&'a str> {
    let digit = key
        .chars()
        .next()
        .filter(|_| key.chars().count() == 1)
        .and_then(|found| found.to_digit(10))
        .and_then(|found| usize::try_from(found).ok())
        .filter(|found| *found > 0)?;

    repos
        .iter()
        .take(PICKABLE)
        .nth(digit.saturating_sub(1))
        .copied()
}
