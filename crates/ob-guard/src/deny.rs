//! The `guard.deny` rules: JavaScript regular expressions over a command's text, checked with ECMAScript semantics.

use regress::Regex;

use crate::config::Deny;

/// The reason of the first rule whose pattern matches `text`.
///
/// # Errors
/// A pattern that does not compile. The caller blocks: a rule it cannot read must not read as no rule.
pub fn first_match<'a>(
    rules: &'a [Deny],
    text: &str,
) -> Result<Option<&'a str>, (&'a Deny, regress::Error)> {
    for rule in rules {
        let re = Regex::with_flags(&rule.regex, rule.flags.as_str()).map_err(|err| (rule, err))?;

        if re.find(text).is_some() {
            return Ok(Some(&rule.reason));
        }
    }

    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    fn rule(regex: &str, flags: &str, reason: &str) -> Deny {
        Deny {
            regex: regex.into(),
            flags: flags.into(),
            reason: reason.into(),
        }
    }

    #[test]
    fn the_first_matching_rule_names_its_reason() {
        let rules = [
            rule(r"\bcurl\b", "", "no curl"),
            rule("rm -rf", "", "no rm"),
            rule("RM", "i", "late"),
        ];

        assert_eq!(
            first_match(&rules, "ls && rm -rf x").ok(),
            Some(Some("no rm"))
        );
        assert_eq!(first_match(&rules, "rm").ok(), Some(Some("late")));
        assert_eq!(first_match(&rules, "ls").ok(), Some(None));
    }

    #[test]
    fn lookbehind_keeps_its_javascript_meaning() {
        let rules = [rule("(?<!git )push", "", "no bare push")];

        assert_eq!(first_match(&rules, "git push").ok(), Some(None));
        assert_eq!(
            first_match(&rules, "svn push").ok(),
            Some(Some("no bare push"))
        );
    }

    #[test]
    fn a_pattern_that_does_not_compile_is_an_error() {
        assert!(
            first_match(&[rule("(", "", "r")], "x").is_err(),
            "must not read as no rule"
        );
    }
}
