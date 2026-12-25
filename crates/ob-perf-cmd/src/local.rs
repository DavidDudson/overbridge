const MAX_AGE_MS: i64 = 30_000;

#[derive(Debug, Default)]
pub struct Local {
    kept: Option<(i64, String)>,
}

impl Local {
    #[expect(clippy::missing_errors_doc, reason = "the error is the fold's own message")]
    pub fn refresh(
        &mut self,
        now_ms: i64,
        force: bool,
        fold: impl FnOnce() -> Result<String, String>,
    ) -> Result<(), String> {
        let young = self
            .kept
            .as_ref()
            .is_some_and(|(at, _)| now_ms.saturating_sub(*at) < MAX_AGE_MS);

        if force || !young {
            self.kept = Some((now_ms, fold()?));
        }

        Ok(())
    }

    #[must_use]
    pub fn text(&self) -> Option<String> {
        self.kept.as_ref().map(|(_, text)| text.clone())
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
}
