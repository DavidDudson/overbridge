//! What a Bash command wrote to GitHub that `overbridge gh`'s cache may hold.

use std::sync::LazyLock;

use ob_guard::gh_write::gh_write;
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
/// The PR or issue numbers a Bash `command` wrote to, `Some(vec![])` for a write that names none, `None` for a read.
pub(crate) fn gh_writes(command: &str) -> Option<Vec<u64>> {
    gh_write(command).or_else(|| test(&PUSH, command).then(Vec::new))
}

/// The server path that drops what the cache holds for `ws`.
pub(crate) fn invalidate_path(ws: &str, numbers: &[u64]) -> String {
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
    #[case("gh pr merge 12 --squash", Some(vec![12]))]
    #[case("git push origin main", Some(vec![]))]
    #[case("gh pr view 12", None)]
    fn writes(#[case] command: &str, #[case] want: Option<Vec<u64>>) {
        assert_eq!(gh_writes(command), want);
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
