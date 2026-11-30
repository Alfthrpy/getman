//! A test that ends itself when going on would measure nothing useful: a
//! server that is down, or a rule the person set, such as `error_rate>20%`
//! for five seconds.

use std::time::Duration;

use serde::{Deserialize, Serialize};

use super::LoadOptions;
use super::stats::{Point, Totals};
use super::thresholds::{Metric, Threshold};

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

/// How many seconds in a row a threshold must be missed to count as broken.
const BREAK_AFTER: usize = 3;

/// Where a test first went past a threshold and stayed there.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Breakpoint {
    /// The threshold, as written.
    pub threshold: String,
    /// The second in which it was first missed.
    pub at_s: f64,
    /// The users busy in that second.
    pub vus: usize,
}

/// The first of the thresholds on a latency or the error rate that the
/// test missed for [`BREAK_AFTER`] seconds in a row, judged second by
/// second, with the users busy when it began. Where a test raises its
/// load, this is where the service gave way. A second in which nothing
/// finished says nothing either way.
pub(super) fn breakpoint(series: &[Point], thresholds: &[Threshold]) -> Option<Breakpoint> {
    thresholds
        .iter()
        .filter(|t| t.metric != Metric::Rps)
        .filter_map(|threshold| {
            let mut run: Vec<&Point> = Vec::new();
            for point in series {
                let Some(actual) = threshold.of_point(point) else {
                    continue;
                };
                if threshold.holds(actual) {
                    run.clear();
                } else {
                    run.push(point);
                    if run.len() == BREAK_AFTER {
                        let first = run[0];
                        return Some(Breakpoint {
                            threshold: threshold.to_string(),
                            at_s: first.at,
                            vus: first.vus,
                        });
                    }
                }
            }
            None
        })
        .min_by(|a, b| a.at_s.total_cmp(&b.at_s))
}
