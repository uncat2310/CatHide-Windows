//! Successful checks only. Transport failures use Backoff and never advance this schedule.
const DAY: u64 = 24 * 3600;
const REGULAR: u64 = 4 * 3600;
const FOLLOW_UP: [u64; 3] = [75, 180, 900];

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(untagged)]
pub enum CheckStamp {
    // Also reads the bare Unix timestamp written by earlier releases.
    Regular(u64),
    Background { at: u64, step: usize },
}

impl CheckStamp {
    fn at(self) -> u64 {
        match self {
            Self::Regular(at) | Self::Background { at, .. } => at,
        }
    }

    pub fn remaining(self, now: u64, background: bool, resume: bool) -> u64 {
        let last = self.at();
        if last == 0 || now < last || (background && resume) {
            return 0;
        }
        let interval = match (background, self) {
            (false, _) => DAY,
            (true, Self::Regular(_)) => REGULAR,
            (true, Self::Background { step, .. }) => {
                FOLLOW_UP.get(step).copied().unwrap_or(REGULAR)
            }
        };
        interval.saturating_sub(now - last)
    }

    // Only start a fresh burst after a long absence, a clock reset or a regular check.
    // Staying up to date for days should cost just one request per four hours.
    pub fn no_update(self, at: u64) -> Self {
        let step = match self {
            Self::Background { at: last, step } if at >= last && at - last < DAY => {
                step.min(FOLLOW_UP.len() - 1) + 1
            }
            _ => 0,
        };
        Self::Background { at, step }
    }
}

#[cfg(test)]
mod tests {
    use super::CheckStamp;

    #[test]
    fn stale_successes_back_off_across_restarts() {
        let mut now = 100_000;
        let mut stamp = CheckStamp::Regular(0);
        assert_eq!(stamp.remaining(now, true, false), 0);
        for interval in [75, 180, 900, 14_400, 14_400, 14_400] {
            stamp = stamp.no_update(now);
            let saved = serde_json::to_vec(&stamp).unwrap();
            stamp = serde_json::from_slice(&saved).unwrap();
            assert_eq!(stamp.remaining(now, true, false), interval);
            assert_eq!(stamp.remaining(now + interval - 1, true, false), 1);
            now += interval;
            assert_eq!(stamp.remaining(now, true, false), 0);
        }
    }

    #[test]
    fn manual_check_supersedes_follow_up_and_legacy_timestamps_still_work() {
        let pending = CheckStamp::Regular(0).no_update(100);
        assert_eq!(pending.remaining(175, true, false), 0);
        let manual: CheckStamp = serde_json::from_str("140").unwrap();
        assert_eq!(manual, CheckStamp::Regular(140));
        assert_eq!(manual.remaining(175, true, false), 14_365);
        assert_eq!(manual.remaining(175, false, false), 86_365);
        assert_eq!(manual.remaining(140 + 14_400, true, false), 0);
    }

    #[test]
    fn reminders_stay_daily_and_only_background_can_resume_downloads() {
        let stamp = CheckStamp::Regular(0).no_update(100).no_update(175);
        assert_eq!(stamp.remaining(180, true, true), 0);
        assert_eq!(stamp.remaining(180, false, true), 86_395);
        assert_eq!(stamp.remaining(180, false, false), 86_395);
        assert_eq!(stamp.remaining(180, true, false), 175);
        assert_eq!(stamp.remaining(175 + 86_400, false, false), 0);
    }

    #[test]
    fn overdue_and_clock_rollback_do_not_replay_missed_checks() {
        let stamp = CheckStamp::Regular(0).no_update(100).no_update(175);
        for now in [90, 175 + 86_400] {
            assert_eq!(stamp.remaining(now, true, false), 0);
            assert_eq!(stamp.no_update(now).remaining(now, true, false), 75);
        }
        let late = 1000;
        assert_eq!(stamp.remaining(late, true, false), 0);
        assert_eq!(stamp.no_update(late).remaining(late, true, false), 900);
    }

    #[test]
    fn failures_do_not_consume_the_next_follow_up() {
        let stamp = CheckStamp::Regular(0).no_update(100);
        let mut retry = super::super::Backoff::default();
        let mut now = 175;
        for delay in [5, 15, 30] {
            assert_eq!(stamp.remaining(now, true, false), 0);
            assert_eq!(retry.next_delay(), delay);
            now += delay;
        }
        assert_eq!(stamp.no_update(now).remaining(now, true, false), 180);
    }
}
