#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Trail {
    pub seq: Option<u64>,
    pub latest: Option<usize>,
    pub recent: Vec<usize>,
}

impl Trail {
    #[must_use]
    pub fn step(&self, current: Option<usize>, older: bool) -> Option<usize> {
        let at = self.recent.iter().position(|file| Some(*file) == current);
        let next = at.map_or(0, |at| {
            if older {
                at.saturating_add(1)
                    .min(self.recent.len().saturating_sub(1))
            } else {
                at.saturating_sub(1)
            }
        });
        self.recent.get(next).copied()
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn a_step_walks_the_recent_edits_and_stops_at_either_end() {
        let trail = Trail {
            seq: Some(1),
            latest: Some(4),
            recent: vec![4, 1, 7],
        };
        let steps = [
            (Some(4), true),
            (Some(7), true),
            (Some(1), false),
            (Some(4), false),
            (Some(0), true),
        ]
        .map(|(current, older)| trail.step(current, older));

        assert_eq!(steps, [Some(1), Some(7), Some(4), Some(4), Some(4)]);
        assert_eq!(Trail::default().step(Some(0), true), None);
    }
}
