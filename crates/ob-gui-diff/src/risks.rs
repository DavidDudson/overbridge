use ob_diff::FileDiff;
use ob_diffview::new_range;
use ob_proto::gui::Risk;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Risks {
    items: Vec<Risk>,
    repos: Vec<String>,
}

impl Risks {
    #[must_use]
    pub fn new(items: Vec<Risk>) -> Self {
        let clean = |text: &str| text.replace(char::is_control, " ");
        Self {
            items: items
                .into_iter()
                .map(|item| Risk {
                    file: clean(&item.file),
                    why: clean(&item.why),
                    ..item
                })
                .collect(),
            repos: Vec::new(),
        }
    }

    #[must_use]
    pub fn in_repos(self, repos: Vec<String>) -> Self {
        Self { repos, ..self }
    }

    #[must_use]
    pub fn items(&self) -> &[Risk] {
        &self.items
    }

    #[must_use]
    pub fn get(&self, index: usize) -> Option<&Risk> {
        self.items.get(index)
    }

    #[must_use]
    pub(crate) fn placed(&self, files: &[FileDiff]) -> Vec<Vec<(Option<usize>, usize)>> {
        files
            .iter()
            .enumerate()
            .map(|(file, diff)| {
                let repo = self.repos.get(file);
                self.items
                    .iter()
                    .enumerate()
                    .filter(|(_, item)| {
                        item.file == diff.path && repo.is_none_or(|repo| *repo == item.repo)
                    })
                    .map(|(index, item)| (item.lines.and_then(|lines| touched(diff, lines)), index))
                    .collect()
            })
            .collect()
    }
}

fn touched(diff: &FileDiff, (from, to): (u64, u64)) -> Option<usize> {
    diff.hunks.iter().position(|hunk| {
        let (start, end) = new_range(&hunk.header);
        from <= end && to >= start
    })
}

#[cfg(test)]
mod tests {
    use ob_diff::parse_diff;
    use pretty_assertions::assert_eq;

    use super::*;

    const DIFF: &str = "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1,2 +1,2 @@\n-x\n+y\n z\n@@ -20,2 +20,2 @@\n-p\n+q\n r\n";

    fn risk(repo: &str, file: &str, lines: Option<(u64, u64)>) -> Risk {
        Risk {
            repo: repo.to_owned(),
            file: file.to_owned(),
            lines,
            why: "w".to_owned(),
        }
    }

    #[test]
    fn a_risk_sits_under_the_hunk_it_touches_in_its_own_repo_and_file() {
        let files = parse_diff(DIFF).unwrap_or_default();
        let cases = [
            (risk("app", "a.rs", Some((21, 30))), vec![(Some(1), 0)]),
            (risk("app", "a.rs", Some((1, 40))), vec![(Some(0), 0)]),
            (risk("app", "a.rs", Some((10, 12))), vec![(None, 0)]),
            (risk("app", "a.rs", None), vec![(None, 0)]),
            (risk("lib", "a.rs", None), vec![]),
            (risk("app", "b.rs", None), vec![]),
        ];
        for (item, want) in cases {
            let risks = Risks::new(vec![item.clone()]).in_repos(vec!["app".to_owned()]);
            assert_eq!(risks.placed(&files), [want], "{item:?}");
        }
    }
}
