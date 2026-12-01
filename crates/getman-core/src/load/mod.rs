//! Load tests: many virtual users sending the workspace's requests at once,
//! to see how a service holds up.
//!
//! Each user sends the requests in order, over and over, with the variables,
//! captures and cookies of its own; checks decide what failed. Scripts do
//! not run: they would make the test measure Getman. Without a rate, a user
//! starts its next iteration as soon as the last one ends. With a rate,
//! iterations are due on a schedule, and latency counts from the moment one
//! was due.
//!
//! A test only sends to this machine and to the servers
//! [`LoadOptions::allow_hosts`] names, redirects included.

mod engine;
mod guard;
mod plan;
mod profile;
mod stages;
mod stats;
#[cfg(test)]
mod tests;
mod thresholds;

use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::task::JoinSet;
use tokio::time::{Instant, MissedTickBehavior};

use crate::error::{Error, Result};
use crate::execute::{Cancel, Executor};
use crate::model::{Settings, Vars};
use crate::runner::RunItem;

pub use guard::{ABORT_FOR, Breakpoint, FAIL_FAST};
pub use plan::{Plan, Target};
pub use profile::{Profile, Span};
pub use stages::{MAX_STAGES, Stage};
pub use stats::{
    FailureGroup, FailureKind, Failures, Latency, Point, RequestStats, ServiceSample, Totals,
};
pub use thresholds::{Metric, Threshold, ThresholdResult};

/// The most users a test may have.
pub const MAX_VUS: u32 = 2000;
/// The longest a test may take.
pub const MAX_DURATION: Duration = Duration::from_secs(3600);
/// The highest rate, in iterations a second.
pub const MAX_RATE: f64 = 100_000.0;
/// How long a test takes when neither a duration nor a number of
/// iterations is given.
pub const DEFAULT_DURATION: Duration = Duration::from_secs(30);

/// Where figures about containers come from: whoever watches them leaves
/// the latest here, and each point of the test takes a copy.
pub type Samples = Arc<Mutex<Vec<ServiceSample>>>;

/// What to test and how hard.
#[derive(Debug, Clone)]
pub struct LoadOptions {
    /// Folders and requests, sent in this order; empty for the whole
    /// workspace.
    pub targets: Vec<String>,
    /// Id of the environment to use.
    pub environment: Option<String>,
    /// Variables that override every scope.
    pub vars: Vars,
    /// Virtual users.
    pub vus: u32,
    /// How long new requests are started for.
    pub duration: Option<Duration>,
    /// Iterations to stop after.
    pub iterations: Option<u64>,
    /// Over how long users, or with a rate the rate, build up.
    pub ramp_up: Duration,
    /// Iterations to start a second.
    pub rate: Option<f64>,
    /// How the users change over the test; with stages, they replace
    /// `vus`, `duration` and `ramp_up`.
    pub stages: Vec<Stage>,
    /// Whether each user keeps cookies, in a jar of its own.
    pub cookies: bool,
    /// What the totals must meet.
    pub thresholds: Vec<Threshold>,
    /// End the test when no request has succeeded after this long, since
    /// a server that is down shows nothing by being hit. `None` goes on.
    pub fail_fast: Option<Duration>,
    /// Conditions on a second of the test that end it once they have held
    /// for [`LoadOptions::abort_for`], such as `error_rate>20%`.
    pub abort_on: Vec<Threshold>,
    /// How long an abort condition must hold, in whole seconds.
    pub abort_for: Duration,
    /// Transport settings that override every file's.
    pub settings: Settings,
    /// Servers beyond this machine that may be sent to, as `host` or
    /// `host:port`.
    pub allow_hosts: Vec<String>,
    /// Variables whose values are blanked out of the failures reported,
    /// also the values captures give them.
    pub secrets: Vec<String>,
    /// Figures about containers, if someone watches them.
    pub samples: Option<Samples>,
    /// Warnings of the caller's, reported with the test's own.
    pub notes: Vec<String>,
}

impl Default for LoadOptions {
    fn default() -> Self {
        Self {
            targets: Vec::new(),
            environment: None,
            vars: Vars::new(),
            vus: 10,
            duration: None,
            iterations: None,
            ramp_up: Duration::ZERO,
            rate: None,
            stages: Vec::new(),
            cookies: true,
            thresholds: Vec::new(),
            fail_fast: Some(FAIL_FAST),
            abort_on: Vec::new(),
            abort_for: ABORT_FOR,
            settings: Settings::default(),
            allow_hosts: Vec::new(),
            secrets: Vec::new(),
            samples: None,
            notes: Vec::new(),
        }
    }
}

impl LoadOptions {
    /// With stages, the users, the time and the ramp-up they stand for.
    fn staged(mut self) -> Self {
        if !self.stages.is_empty() {
            self.vus = stages::peak(&self.stages);
            self.duration = Some(stages::total(&self.stages));
            self.ramp_up = Duration::ZERO;
        }
        self
    }

    /// How long new requests are started for, at most.
    fn time_limit(&self) -> Duration {
        if !self.stages.is_empty() {
            return stages::total(&self.stages);
        }
        self.duration.unwrap_or(if self.iterations.is_some() {
            MAX_DURATION
        } else {
            DEFAULT_DURATION
        })
    }

    /// Refuses a test that cannot be run as asked.
    pub fn check(&self) -> Result<()> {
        let invalid = |message: String| Err(Error::Invalid(message));
        if !self.abort_on.is_empty() && self.abort_for < Duration::from_secs(1) {
            return invalid("an abort rule must hold for at least a second".into());
        }
        if !self.stages.is_empty() {
            if self.rate.is_some() || self.iterations.is_some() || !self.ramp_up.is_zero() {
                return invalid(
                    "stages set the users and the time: use no rate, iterations or ramp-up with them"
                        .into(),
                );
            }
            return stages::check(&self.stages, MAX_VUS, MAX_DURATION);
        }
        if !(1..=MAX_VUS).contains(&self.vus) {
            return invalid(format!("use between 1 and {MAX_VUS} users"));
        }
        let limit = self.time_limit();
        if limit.is_zero() || limit > MAX_DURATION {
            return invalid(format!(
                "a test takes up to {} seconds, and more than none",
                MAX_DURATION.as_secs()
            ));
        }
        if self.iterations == Some(0) {
            return invalid("a test needs at least one iteration".into());
        }
        if self.ramp_up > limit {
            return invalid("the ramp-up is longer than the test".into());
        }
        if let Some(rate) = self.rate
            && !(rate > 0.0 && rate <= MAX_RATE)
        {
            return invalid(format!(
                "use a rate above 0 and up to {MAX_RATE} iterations a second"
            ));
        }
        Ok(())
    }
}

/// How a test was set up, as its report records it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Shape {
    /// Virtual users.
    pub vus: u32,
    /// Seconds new requests were to be started for.
    pub duration_s: Option<f64>,
    /// Iterations to stop after.
    pub iterations: Option<u64>,
    /// Seconds of ramp-up.
    pub ramp_up_s: f64,
    /// Iterations to start a second.
    pub rate: Option<f64>,
    /// How the users changed over the test, if they did.
    pub stages: Vec<Stage>,
    /// Whether users kept cookies.
    pub cookies: bool,
}

/// What a test found.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct LoadReport {
    /// How it was set up.
    pub shape: Shape,
    /// The requests of one iteration.
    pub requests: Vec<RunItem>,
    /// Seconds it took.
    pub elapsed_s: f64,
    /// A point for every second.
    pub series: Vec<Point>,
    /// The figures of the whole test.
    pub total: Totals,
    /// Each request's share.
    pub per_request: Vec<RequestStats>,
    /// How each threshold came out.
    pub thresholds: Vec<ThresholdResult>,
    /// The failures by sort, the most frequent first.
    pub failures: Vec<FailureGroup>,
    /// Failures of sorts beyond those told apart.
    pub other_failures: u64,
    /// What did not work the way a run does.
    pub warnings: Vec<String>,
    /// Why it ended early, if it did.
    pub stopped: Option<String>,
    /// Where it first went past a threshold and stayed there.
    pub breakpoint: Option<Breakpoint>,
    /// Whether it ran to the end and met every threshold, or, with none,
    /// had no failed request.
    pub passed: bool,
}

/// Progress of a test.
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum LoadEvent {
    /// The test started.
    Start {
        /// How it is set up.
        shape: Shape,
        /// The requests of one iteration.
        requests: Vec<RunItem>,
        /// What will not work the way a run does.
        warnings: Vec<String>,
    },
    /// A second passed.
    Tick {
        /// What happened in it.
        point: Point,
        /// The figures so far.
        total: Box<Totals>,
        /// Each request's share so far.
        per_request: Vec<RequestStats>,
        /// The failures so far, by sort.
        failures: Vec<FailureGroup>,
    },
    /// The test finished.
    Finish {
        /// What it found.
        report: Box<LoadReport>,
    },
}

/// What a test with these options would send, and where. Sends nothing.
pub fn plan(executor: &Executor, options: &LoadOptions) -> Result<Plan> {
    options.check()?;
    Ok(plan::load(executor, options)?.plan)
}

/// Runs a load test, reporting each second as it passes. Cancelling ends
/// it at once, with a report of what was measured.
pub async fn run(
    executor: &Executor,
    options: LoadOptions,
    cancel: Cancel,
    mut on_event: impl FnMut(LoadEvent) + Send,
) -> Result<LoadReport> {
    options.check()?;
    let options = options.staged();
    let loaded = plan::load(executor, &options)?;
    let allowed = options
        .allow_hosts
        .iter()
        .map(|h| h.trim().to_ascii_lowercase())
        .collect::<std::collections::BTreeSet<_>>();
    let refused: Vec<&str> = loaded
        .plan
        .targets
        .iter()
        .filter(|t| {
            !t.local
                && !allowed.contains(&t.address)
                && !t
                    .address
                    .rsplit_once(':')
                    .is_some_and(|(host, _)| allowed.contains(host))
        })
        .map(|t| t.address.as_str())
        .collect();
    if !refused.is_empty() {
        return Err(Error::Invalid(format!(
            "not on this machine, so it must be allowed before it is load tested: {}",
            refused.join(", ")
        )));
    }

    let shape = Shape {
        vus: options.vus,
        duration_s: options
            .duration
            .or(options.iterations.is_none().then_some(DEFAULT_DURATION))
            .map(|d| d.as_secs_f64()),
        iterations: options.iterations,
        ramp_up_s: options.ramp_up.as_secs_f64(),
        rate: options.rate,
        stages: options.stages.clone(),
        cookies: options.cookies,
    };
    let requests = loaded.plan.requests.clone();
    let mut warnings = loaded.plan.warnings.clone();
    warnings.extend(options.notes.iter().cloned());
    on_event(LoadEvent::Start {
        shape: shape.clone(),
        requests: requests.clone(),
        warnings: warnings.clone(),
    });

    let clients = engine::clients(executor, &loaded, &options, &cancel).await;
    let shared = Arc::new(engine::Shared::new(
        executor.clone(),
        loaded,
        options,
        cancel,
    ));
    // Dropping the set, as when the caller gives up, stops the users.
    let mut users = JoinSet::new();
    for (number, http) in (0..).zip(clients) {
        users.spawn(engine::user(Arc::clone(&shared), number, http));
    }

    let second = Duration::from_secs(1);
    let mut ticker = tokio::time::interval_at(shared.start + second, second);
    ticker.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let mut series = Vec::new();
    let mut last = shared.start;
    let mut crashed = 0_usize;
    let mut guard = guard::Guard::new(&shared.options);
    let mut ended_by = None;
    loop {
        let ended = tokio::select! {
            _ = ticker.tick() => false,
            done = users.join_next() => match done {
                Some(done) => {
                    crashed += usize::from(done.is_err());
                    continue;
                }
                None => true,
            },
        };
        let now = Instant::now();
        let elapsed = (now - shared.start).as_secs_f64();
        let (point, total, per_request, failures) = {
            let mut collector = shared.collector();
            // The last stretch is kept only if something finished in it,
            // and, after other points, only if it is long enough for its
            // rate to mean something. The totals count it either way.
            let short = now - last < second / 2 && !series.is_empty();
            if ended && (short || !collector.has_news()) {
                break;
            }
            let mut point = collector.point(
                elapsed,
                (now - last).as_secs_f64(),
                shared.busy.load(Ordering::Relaxed),
            );
            if let Some(samples) = &shared.options.samples {
                point
                    .containers
                    .clone_from(&samples.lock().expect("samples lock"));
            }
            (
                point,
                collector.totals(elapsed),
                collector.per_request(),
                collector.failures(),
            )
        };
        last = now;
        series.push(point.clone());
        let why = if ended || ended_by.is_some() {
            None
        } else {
            guard.watch(&point, &total)
        };
        on_event(LoadEvent::Tick {
            point,
            total: Box::new(total),
            per_request,
            failures,
        });
        if let Some(why) = why {
            // The users stop at once; the loop ends when the last one has.
            ended_by = Some(why);
            shared.cancel.cancel();
        }
        if ended {
            break;
        }
    }

    let elapsed = shared.start.elapsed();
    let cancelled = shared.cancel.is_cancelled();
    let mut collector = shared.collector();
    if let Some(rate) = shared.options.rate {
        let until = elapsed.min(shared.options.time_limit()).as_secs_f64();
        let mut due = engine::due_before(until, rate, shared.options.ramp_up.as_secs_f64());
        if let Some(limit) = shared.options.iterations {
            due = due.min(limit);
        }
        collector.set_missed(due.saturating_sub(shared.started.load(Ordering::Relaxed)));
    }
    let total = collector.totals(elapsed.as_secs_f64());
    let thresholds: Vec<ThresholdResult> = shared
        .options
        .thresholds
        .iter()
        .map(|t| t.evaluate(&total))
        .collect();
    if crashed > 0 {
        warnings.push(format!(
            "{crashed} users stopped because of a fault in Getman."
        ));
    }
    if total.missed > 0 {
        warnings.push(format!(
            "{} iterations were due but not started: there were too few users, or this machine could not keep up.",
            total.missed
        ));
    }
    let breakpoint = guard::breakpoint(&series, &shared.options.thresholds);
    let met = if thresholds.is_empty() {
        total.requests > 0 && total.failed == 0
    } else {
        thresholds.iter().all(|t| t.passed)
    };
    let report = LoadReport {
        shape,
        requests,
        elapsed_s: (elapsed.as_secs_f64() * 100.0).round() / 100.0,
        series,
        per_request: collector.per_request(),
        failures: collector.failures(),
        other_failures: collector.ungrouped(),
        passed: met && !cancelled && crashed == 0,
        stopped: ended_by.or_else(|| cancelled.then(|| "cancelled".into())),
        breakpoint,
        total,
        thresholds,
        warnings,
    };
    drop(collector);
    on_event(LoadEvent::Finish {
        report: Box::new(report.clone()),
    });
    Ok(report)
}
