//! What a Bash command wrote to GitHub that `overbridge gh`'s cache may hold (`ghWrites`, `src/gh-writes.ts`).

use std::sync::LazyLock;

use ob_shellview::js::{self, group};
use obd_client::encode_component;
use regress::Regex;

use crate::util::test;

static ITEM_WRITE: LazyLock<Regex> = LazyLock::new(|| {
    js::re(
        r"(?:^|[\s;&|(`])gh\s+(?:issue|pr)\s+(edit|comment|close|reopen|merge|ready|review|lock|unlock|transfer|delete|create)\b([^;&|\n]*)",
        "",
    )
});
static API_WRITE: LazyLock<Regex> = LazyLock::new(|| {
    js::re(
        r"(?:^|[\s;&|(`])gh\s+api\b[^;&|\n]*?(?:-X|--method)[ =]+(?:POST|PATCH|PUT|DELETE)\b",
        "i",
    )
});
static PUSH: LazyLock<Regex> = LazyLock::new(|| {
    js::re(
        r"(?:^|[\s;&|(`])(?:git(?:\s+-[cC]\s+\S+)*\s+push|gh\s+stack\s+(?:push|submit|sync|rebase)|overbridge\s+(?:pr|ship))\b",
        "",
    )
});
static NUMBER: LazyLock<Regex> = LazyLock::new(|| js::re(r"(?:^|\s)#?(\d+)(?=\s|$)", ""));
static URL_NUMBER: LazyLock<Regex> = LazyLock::new(|| js::re(r"/(?:issues|pull)/(\d+)", ""));

/// The PR or issue numbers a Bash `command` wrote to, `Some(vec![])` for a write that names none, `None` for a read.
pub(crate) fn gh_writes(command: &str) -> Option<Vec<u64>> {
    let mut numbers: Vec<u64> = Vec::new();
    let mut write = false;

    for found in ITEM_WRITE.find_iter(command) {
        write = true;

        let verb = group(&found, command, 1).unwrap_or("");
        let rest = group(&found, command, 2).unwrap_or("");
        let number = NUMBER
            .find(rest)
            .and_then(|number| group(&number, rest, 1))
            .or_else(|| {
                URL_NUMBER
                    .find(rest)
                    .and_then(|number| group(&number, rest, 1))
            })
            .and_then(|number| number.parse::<u64>().ok());

        if let Some(number) = number.filter(|_| verb != "create")
            && !numbers.contains(&number)
        {
            numbers.push(number);
        }
    }

    (write || test(&API_WRITE, command) || test(&PUSH, command)).then_some(numbers)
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
    #[case("gh issue comment #7 --body x && gh pr edit 8 --title y", Some(vec![7, 8]))]
    #[case("gh pr close https://github.com/o/r/pull/9", Some(vec![9]))]
    #[case("gh pr create --fill", Some(vec![]))]
    #[case("git push origin main", Some(vec![]))]
    #[case("gh api -X POST repos/o/r/issues", Some(vec![]))]
    #[case("gh pr view 12", None)]
    #[case("ls", None)]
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
