//! A test that ends itself when going on would measure nothing useful: a
//! server that is down, or a rule the person set, such as `error_rate>20%`
//! for five seconds.

use std::time::Duration;

use super::LoadOptions;
use super::stats::{Point, Totals};
use super::thresholds::Threshold;

/// How long nothing may succeed before a test stops by itself.
pub const FAIL_FAST: Duration = Duration::from_secs(5);
/// How many seconds in a row an abort rule must hold.
pub const ABORT_FOR: Duration = Duration::from_secs(5);

/// Watches each second of a test.
pub(super) struct Guard {
    fail_fast: Option<Duration>,
    /// Each rule with how many seconds in a row it has held.
    rules: Vec<(Threshold, u64)>,
    needed: u64,
    needed_text: String,
}

impl Guard {
    pub(super) fn new(options: &LoadOptions) -> Self {
        let needed = options.abort_for.as_secs().max(1);
        Self {
            fail_fast: options.fail_fast,
            rules: options.abort_on.iter().map(|t| (*t, 0)).collect(),
            needed,
            needed_text: format!("{needed} s"),
        }
    }

    /// Looks at the second that has just passed, and says why the test
    /// should end, if it should.
    pub(super) fn watch(&mut self, point: &Point, total: &Totals) -> Option<String> {
        for (rule, held) in &mut self.rules {
            // A second in which nothing finished says nothing either way.
            let Some(actual) = rule.of_point(point) else {
                continue;
            };
            *held = if rule.holds(actual) { *held + 1 } else { 0 };
            if *held >= self.needed {
                return Some(format!("{rule} for {}", self.needed_text));
            }
        }
        let wait = self.fail_fast?;
        (point.at >= wait.as_secs_f64() && total.requests > 0 && total.failed == total.requests)
            .then(|| {
                format!(
                    "every one of {} requests failed in the first {} s",
                    total.requests,
                    wait.as_secs()
                )
            })
    }
}
