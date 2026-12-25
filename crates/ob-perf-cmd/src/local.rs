const MAX_AGE_MS: i64 = 30_000;

#[derive(Debug, Default)]
pub struct Local {
    kept: Option<String>,
    failed: Option<String>,
    tried: Option<i64>,
}

impl Local {
    #[expect(
        clippy::missing_errors_doc,
        reason = "the error is the fold's own message"
    )]
    pub fn refresh(
        &mut self,
        now_ms: i64,
        force: bool,
        fold: impl FnOnce() -> Result<String, String>,
    ) -> Result<(), String> {
        let young = self
            .tried
            .is_some_and(|at| now_ms.saturating_sub(at) < MAX_AGE_MS);

        if force || !young {
            self.tried = Some(now_ms);
            match fold() {
                Ok(text) => {
                    self.kept = Some(text);
                    self.failed = None;
                }
                Err(why) => self.failed = Some(why),
            }
        }

        self.failed.clone().map_or(Ok(()), Err)
    }

    pub fn views(
        &mut self,
        served: Option<(u16, String)>,
        now_ms: i64,
        fold: impl FnOnce() -> Result<String, String>,
    ) -> Option<String> {
        if let Some((200, body)) = served {
            return Some(body);
        }
        let _kept_the_last = self.refresh(now_ms, false, fold);

        self.kept.clone()
    }

    #[must_use]
    pub fn text(&self) -> Option<String> {
        self.kept.clone()
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    #[rstest]
    #[case::young(30_999, false, Ok("new"), "old")]
    #[case::aged(31_000, false, Ok("new"), "new")]
    #[case::forced(1_001, true, Ok("new"), "new")]
    #[case::failed(31_000, false, Err("no state"), "old")]
    fn folds_again_only_when_aged_or_forced(
        #[case] now: i64,
        #[case] force: bool,
        #[case] folded: Result<&str, &str>,
        #[case] shown: &str,
    ) {
        let mut local = Local::default();
        local
            .refresh(1_000, false, || Ok("old".to_owned()))
            .unwrap();

        let got = local.refresh(now, force, || {
            folded.map(str::to_owned).map_err(str::to_owned)
        });

        assert_eq!(
            (got.is_err(), local.text()),
            (folded.is_err(), Some(shown.to_owned()))
        );
    }

    #[test]
    fn a_failed_fold_is_not_retried_until_it_ages() {
        let mut local = Local::default();
        let mut folds = 0;

        let got: Vec<bool> = [1_000, 2_000, 31_000]
            .into_iter()
            .map(|now| {
                local
                    .refresh(now, false, || {
                        folds += 1;
                        Err("no state".to_owned())
                    })
                    .is_err()
            })
            .collect();

        assert_eq!((got, folds), (vec![true, true, true], 2));
    }

    #[rstest]
    #[case::served(Some((200, "served")), "served")]
    #[case::another_build(Some((409, "refused")), "local")]
    #[case::down(None, "local")]
    fn shows_the_server_views_or_folds_its_own(
        #[case] served: Option<(u16, &str)>,
        #[case] shown: &str,
    ) {
        let served = served.map(|(status, body)| (status, body.to_owned()));

        let got = Local::default().views(served, 1_000, || Ok("local".to_owned()));

        assert_eq!(got, Some(shown.to_owned()));
    }
}
