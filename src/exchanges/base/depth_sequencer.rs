/// How an exchange chains diff-depth events to each other and to the REST snapshot.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SequenceMode {
    /// Binance USD-M futures: drop `u < id`, first applied has `U <= id <= u`, then `pu == previous u`.
    Futures,
    /// Binance spot and Gate.io futures: drop `u <= id`, first applied has `U <= id + 1 <= u`,
    /// then `U == previous u + 1`.
    Contiguous,
}

#[derive(Debug, PartialEq)]
pub enum SeqAction {
    /// Older than the snapshot: ignore.
    Skip,
    /// Next in sequence: apply to the book.
    Apply,
    /// Events were lost: the book is out of sync and needs a fresh snapshot.
    Gap,
}

/// Decides, from the update ids alone, whether each diff-depth event applies to the book.
pub struct DepthSequencer {
    mode: SequenceMode,
    snapshot_id: u64,
    last_u: Option<u64>,
}

impl DepthSequencer {
    pub fn new(mode: SequenceMode, snapshot_id: u64) -> Self {
        Self {
            mode,
            snapshot_id,
            last_u: None,
        }
    }

    /// `first_u` = U, `last_u` = u, `prev_u` = pu (Binance futures only).
    pub fn check(&mut self, first_u: u64, last_u: u64, prev_u: Option<u64>) -> SeqAction {
        let id = self.snapshot_id;
        let action = match self.last_u {
            None => match self.mode {
                SequenceMode::Futures if last_u < id => SeqAction::Skip,
                SequenceMode::Futures if first_u <= id => SeqAction::Apply,
                SequenceMode::Contiguous if last_u <= id => SeqAction::Skip,
                SequenceMode::Contiguous if first_u <= id + 1 => SeqAction::Apply,
                _ => SeqAction::Gap,
            },
            Some(prev) => {
                let chained = match (self.mode, prev_u) {
                    (SequenceMode::Futures, Some(pu)) => pu == prev,
                    _ => first_u == prev + 1,
                };
                if chained {
                    SeqAction::Apply
                } else if last_u <= prev {
                    // A duplicate or late event we already covered.
                    SeqAction::Skip
                } else {
                    SeqAction::Gap
                }
            }
        };
        if action == SeqAction::Apply {
            self.last_u = Some(last_u);
        }
        action
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn futures_skips_old_events() {
        let mut s = DepthSequencer::new(SequenceMode::Futures, 100);
        assert_eq!(s.check(90, 99, Some(89)), SeqAction::Skip);
    }

    #[test]
    fn futures_applies_straddling_then_chained() {
        let mut s = DepthSequencer::new(SequenceMode::Futures, 100);
        assert_eq!(s.check(95, 105, Some(94)), SeqAction::Apply);
        assert_eq!(s.check(106, 110, Some(105)), SeqAction::Apply);
    }

    #[test]
    fn futures_detects_gap() {
        let mut s = DepthSequencer::new(SequenceMode::Futures, 100);
        s.check(95, 105, Some(94));
        s.check(106, 110, Some(105));
        assert_eq!(s.check(111, 115, Some(109)), SeqAction::Gap);
    }

    #[test]
    fn futures_first_event_after_snapshot_is_gap() {
        let mut s = DepthSequencer::new(SequenceMode::Futures, 100);
        assert_eq!(s.check(101, 105, Some(100)), SeqAction::Gap);
    }

    #[test]
    fn contiguous_skips_old_events() {
        let mut s = DepthSequencer::new(SequenceMode::Contiguous, 100);
        assert_eq!(s.check(90, 100, None), SeqAction::Skip);
    }

    #[test]
    fn contiguous_applies_straddling_then_chained() {
        let mut s = DepthSequencer::new(SequenceMode::Contiguous, 100);
        assert_eq!(s.check(95, 105, None), SeqAction::Apply);
        assert_eq!(s.check(106, 110, None), SeqAction::Apply);
    }

    #[test]
    fn contiguous_detects_gap() {
        let mut s = DepthSequencer::new(SequenceMode::Contiguous, 100);
        s.check(95, 105, None);
        s.check(106, 110, None);
        assert_eq!(s.check(112, 115, None), SeqAction::Gap);
    }

    #[test]
    fn contiguous_first_event_after_snapshot_is_gap() {
        let mut s = DepthSequencer::new(SequenceMode::Contiguous, 100);
        assert_eq!(s.check(102, 105, None), SeqAction::Gap);
    }
}
