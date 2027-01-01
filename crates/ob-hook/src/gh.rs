//! What a Bash command wrote to GitHub that `overbridge gh`'s cache may hold.

use ob_shellview::Vocabulary;
use std::sync::LazyLock;

use ob_guard::gh_write::{Write, gh_write};
use ob_shellview::js;
use obd_client::encode_component;
use regress::Regex;

use crate::util::test;

static PUSH: LazyLock<Regex> = LazyLock::new(|| {
    js::re(
        r"(?:^|[\s;&|(`])(?:git(?:\s+-[cC]\s+\S+)*\s+push|gh\s+stack\s+(?:push|submit|sync|rebase)|overbridge\s+(?:pr|ship))\b",
        "",
    )
});
/// What a Bash `command` wrote to GitHub, `None` for a read. A push may change any PR.
pub(crate) fn gh_writes(command: &str, vocabulary: Vocabulary) -> Option<Write> {
    let pushed = test(&PUSH, command);

    match gh_write(command, vocabulary) {
        Some(write) => Some(Write {
            wide: write.wide || pushed,
            ..write
        }),
        None => pushed.then(|| Write {
            numbers: Vec::new(),
            wide: true,
        }),
    }
}

/// One path for the named items, and one for the whole repo when something else may have changed.
pub(crate) fn invalidate_paths(ws: &str, write: &Write) -> Vec<String> {
    let named = (!write.numbers.is_empty()).then(|| invalidate_path(ws, &write.numbers));
    let wide = (write.wide || named.is_none()).then(|| invalidate_path(ws, &[]));

    named.into_iter().chain(wide).collect()
}

/// The server path that drops what the cache holds for `ws`.
fn invalidate_path(ws: &str, numbers: &[u64]) -> String {
    let list: Vec<String> = numbers.iter().map(u64::to_string).collect();
    let numbers = if list.is_empty() {
        String::new()
    } else {
        format!("&numbers={}", list.join(","))
    };

    format!("/gh/invalidate?ws={}{numbers}", encode_component(ws))
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    #[rstest]
    #[case("gh pr merge 12 --squash", &["/gh/invalidate?ws=w&numbers=12"])]
    #[case("git push origin main", &["/gh/invalidate?ws=w"])]
    #[case("git push && gh pr comment 5 -b x", &["/gh/invalidate?ws=w&numbers=5", "/gh/invalidate?ws=w"])]
    #[case("gh pr view 12", &[])]
    fn writes(#[case] command: &str, #[case] want: &[&str]) {
        let paths = gh_writes(command, crate::providers::PROVIDERS.vocabulary())
            .map_or_else(Vec::new, |write| invalidate_paths("w", &write));

        assert_eq!(paths, want);
    }

    #[test]
    fn the_invalidate_path_names_the_workspace_and_numbers() {
        assert_eq!(
            invalidate_path("a b", &[1, 2]),
            "/gh/invalidate?ws=a%20b&numbers=1,2"
        );
        assert_eq!(invalidate_path("w", &[]), "/gh/invalidate?ws=w");
    }
}
