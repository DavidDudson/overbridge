//! Hand-written Copilot review requests (`gh api -X POST .../requested_reviewers`) and the
//! `pr request-reviews` command that replaces them.

use ob_shellview::Vocabulary;
use std::sync::LazyLock;

use ob_shellview::js::{group, re};
use regress::Regex;

use crate::gh_write::{gh_calls, method_of, sends_fields, without_repo};
use crate::log_reads::{name_of, slug_of};

/// One request that asks only Copilot: no repo or PR when the command names none as written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewPost {
    pub repo: Option<String>,
    pub pr: Option<u64>,
}

static ENDPOINT: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"^(?:https://api\.github\.com)?/?repos/(.+?)/pulls/([^/]+)/requested_reviewers$",
        "",
    )
});

const FIELD_FLAGS: [&str; 4] = ["-f", "-F", "--field", "--raw-field"];

/// The value of each field flag, in any spelling.
fn fields<'a>(words: &'a [&str]) -> impl Iterator<Item = &'a str> {
    words.iter().enumerate().filter_map(|(at, word)| {
        if FIELD_FLAGS.contains(word) {
            return words.get(at.saturating_add(1)).copied();
        }

        ["--field=", "--raw-field=", "-f", "-F"]
            .iter()
            .find_map(|flag| word.strip_prefix(flag))
    })
}

fn bots_only(words: &[&str], bots: &[&str]) -> bool {
    let mut asked = fields(words).peekable();

    !words.iter().any(|word| word.starts_with("--input"))
        && asked.peek().is_some()
        && asked.all(|field| {
            field.strip_prefix("reviewers[]=").is_some_and(|who| {
                let who = who.to_ascii_lowercase();

                bots.iter().any(|bot| who.contains(bot))
            })
        })
}

fn post_of(args: &[String], bots: &[&str]) -> Option<ReviewPost> {
    let words: Vec<&str> = without_repo(args).collect();
    let ["api", rest @ ..] = words.as_slice() else {
        return None;
    };
    let posts = method_of(rest).map_or_else(
        || rest.iter().any(|word| sends_fields(word)),
        |method| method.eq_ignore_ascii_case("POST"),
    );
    let post = rest.iter().find_map(|word| {
        let found = ENDPOINT.find(word)?;
        let part = |index| group(&found, word, index).unwrap_or_default();

        Some(ReviewPost {
            repo: slug_of(part(1)),
            pr: part(2).parse().ok(),
        })
    })?;

    (posts && bots_only(rest, bots)).then_some(post)
}

#[must_use]
pub fn review_posts(command: &str, vocabulary: Vocabulary, bots: &[&str]) -> Vec<ReviewPost> {
    gh_calls(command, vocabulary)
        .iter()
        .filter_map(|args| post_of(args, bots))
        .collect()
}

/// What to run instead of `posts`; `repo` serves a call that names none.
#[must_use]
pub fn advice(posts: &[ReviewPost], repo: &str) -> String {
    let mut commands: Vec<String> = posts
        .iter()
        .map(|post| {
            let pr = post
                .pr
                .map_or_else(|| "<n>".to_owned(), |pr| pr.to_string());
            let repo = post.repo.as_deref().map_or(repo, name_of);

            format!("overbridge pr request-reviews {repo} --pr {pr}")
        })
        .collect();

    commands.dedup();
    format!(
        "do not POST `requested_reviewers` by hand. Run `{}` (the `pr_request_reviews` tool): it asks Copilot once per head and says why when it does not ask",
        commands.join(" && ")
    )
}

#[cfg(test)]
mod tests {
    const WORDS: Vocabulary = ob_provider_all::PROVIDERS.vocabulary();

    use super::*;

    const BOTS: &[&str] = ob_provider_copilot::PROVIDER.facts.bot_reviewers;

    #[rstest::rstest]
    #[case::explicit(
        "gh api -X POST repos/o/lib/pulls/7/requested_reviewers -f 'reviewers[]=copilot-pull-request-reviewer[bot]'",
        "overbridge pr request-reviews lib --pr 7"
    )]
    #[case::implied_post(
        "gh api /repos/{owner}/{repo}/pulls/7/requested_reviewers --field=reviewers[]=Copilot",
        "overbridge pr request-reviews app --pr 7"
    )]
    #[case::variable(
        r#"bash -c 'gh api --method=post repos/o/r/pulls/$n/requested_reviewers -F "reviewers[]=Copilot"'"#,
        "overbridge pr request-reviews r --pr <n>"
    )]
    #[case::full_url(
        "gh api -X POST https://api.github.com/repos/o/r/pulls/7/requested_reviewers -f reviewers[]=Copilot",
        "overbridge pr request-reviews r --pr 7"
    )]
    fn a_copilot_request_is_pointed_at_the_command(#[case] cmd: &str, #[case] want: &str) {
        let said = advice(&review_posts(cmd, WORDS, BOTS), "app");

        assert!(said.contains(want), "{said}");
    }

    #[rstest::rstest]
    #[case::read("gh api repos/o/r/pulls/7/requested_reviewers")]
    #[case::removal(
        "gh api -X DELETE repos/o/r/pulls/7/requested_reviewers -f reviewers[]=Copilot"
    )]
    #[case::a_person("gh api -X POST repos/o/r/pulls/7/requested_reviewers -f reviewers[]=octocat")]
    #[case::both(
        "gh api repos/o/r/pulls/7/requested_reviewers -f reviewers[]=Copilot -f reviewers[]=octocat"
    )]
    #[case::team("gh api repos/o/r/pulls/7/requested_reviewers -f team_reviewers[]=copilot")]
    #[case::unseen_body("gh api -X POST repos/o/r/pulls/7/requested_reviewers --input body.json")]
    #[case::quoted("echo 'gh api repos/o/r/pulls/7/requested_reviewers -f reviewers[]=Copilot'")]
    #[case::asked_of_the_user(
        "overbridge request -- gh api repos/o/r/pulls/7/requested_reviewers -f reviewers[]=Copilot"
    )]
    fn these_are_left_alone(#[case] cmd: &str) {
        assert_eq!(review_posts(cmd, WORDS, BOTS), Vec::<ReviewPost>::new());
    }
}
