//! Adding up what a load test measures: totals, each request's share, and
//! one point for every second. Only figures are kept, and failures counted
//! by sort with one example of each, so a long test needs no more memory
//! than a short one.

use std::collections::BTreeMap;
use std::time::Duration;

use hdrhistogram::Histogram;
use serde::{Deserialize, Serialize};

use crate::runner::RunItem;

/// The most sorts of failure told apart.
const GROUPS: usize = 30;

/// The longest latency told apart, in microseconds: an hour.
const LONGEST: u64 = 3_600_000_000;

/// Latency percentiles, in milliseconds.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Latency {
    /// Half the requests were answered within this.
    pub p50: f64,
    /// 90 % within this.
    pub p90: f64,
    /// 95 % within this.
    pub p95: f64,
    /// 99 % within this.
    pub p99: f64,
    /// The slowest.
    pub max: f64,
    /// The average.
    pub mean: f64,
}

/// Why a request counts as failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FailureKind {
    /// No connection could be made.
    Connect,
    /// No answer in time.
    Timeout,
    /// It failed on the way for another reason.
    Send,
    /// A status of 400 or more, with no check that expects it.
    Status,
    /// A check failed.
    Check,
    /// It could not be built.
    Request,
    /// It goes somewhere that was not agreed to.
    Blocked,
}

/// Failed requests by reason.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Failures {
    /// No connection.
    pub connect: u64,
    /// No answer in time.
    pub timeout: u64,
    /// Failed on the way.
    pub send: u64,
    /// An unexpected status.
    pub status: u64,
    /// A failed check.
    pub check: u64,
    /// Could not be built.
    pub request: u64,
    /// Went somewhere not agreed to.
    pub blocked: u64,
}

impl Failures {
    fn add(&mut self, kind: FailureKind) {
        *match kind {
            FailureKind::Connect => &mut self.connect,
            FailureKind::Timeout => &mut self.timeout,
            FailureKind::Send => &mut self.send,
            FailureKind::Status => &mut self.status,
            FailureKind::Check => &mut self.check,
            FailureKind::Request => &mut self.request,
            FailureKind::Blocked => &mut self.blocked,
        } += 1;
    }
}

/// The figures of a test so far.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Totals {
    /// Requests that finished.
    pub requests: u64,
    /// Those that failed.
    pub failed: u64,
    /// Failed requests as a percentage.
    pub error_rate: f64,
    /// Requests a second, on average.
    pub rps: f64,
    /// Latency of every request.
    pub latency: Latency,
    /// Failed requests by reason.
    pub failures: Failures,
    /// Responses by status.
    pub statuses: BTreeMap<u16, u64>,
    /// Body bytes received.
    pub bytes: u64,
    /// Requests that opened a connection rather than reusing one.
    pub connections: u64,
    /// Passes through the whole list of requests.
    pub iterations: u64,
    /// With a rate: iterations that were due but never started, for want
    /// of a free user.
    pub missed: u64,
}

/// One request's share.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RequestStats {
    /// Path in the workspace.
    pub path: String,
    /// Display name.
    pub name: String,
    /// HTTP method.
    pub method: String,
    /// Times it finished.
    pub requests: u64,
    /// Times it failed.
    pub failed: u64,
    /// Its latency.
    pub latency: Latency,
}

/// What a container used at one moment.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ServiceSample {
    /// The service; its containers are added up.
    pub service: String,
    /// CPUs in use, such as 0.62.
    pub cpus: f64,
    /// The CPU limit.
    pub cpu_limit: Option<f64>,
    /// Memory in use, in bytes.
    pub memory: u64,
    /// The memory limit.
    pub memory_limit: Option<u64>,
    /// The share of scheduling periods, as a percentage, in which the CPU
    /// limit held the service back.
    pub throttled: Option<f64>,
    /// Whether a container was killed for running out of memory.
    pub oom_killed: bool,
}

/// What happened in one stretch of the test, usually a second.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Point {
    /// Seconds from the start to the end of the stretch.
    pub at: f64,
    /// Users busy at that moment.
    pub vus: usize,
    /// Requests that finished in it.
    pub requests: u64,
    /// Those that failed.
    pub failed: u64,
    /// Requests a second.
    pub rps: f64,
    /// Their latency.
    pub latency: Latency,
    /// Connections opened.
    pub connections: u64,
    /// Body bytes received.
    pub bytes: u64,
    /// With a rate: how far behind schedule the latest start was, in
    /// milliseconds.
    pub lag_ms: f64,
    /// What the stack's containers used, when it is watched.
    pub containers: Vec<ServiceSample>,
}

/// Failures of one sort: the same request failing the same way. The
/// details are those of the first.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FailureGroup {
    /// The request's name.
    pub request: String,
    /// Its method.
    pub method: String,
    /// Why it failed.
    pub kind: Option<FailureKind>,
    /// The status it was answered with.
    pub status: Option<u16>,
    /// What went wrong.
    pub message: String,
    /// Where it was sent; empty if it never was.
    pub url: String,
    /// The start of the response's body, where it was read. Not kept in
    /// saved reports.
    pub body: Option<String>,
    /// How many requests failed this way.
    pub count: u64,
    /// Seconds from the start to the first.
    pub first_at: f64,
}

/// How one request failed.
#[derive(Debug, Clone, Default)]
pub(super) struct Failed {
    pub(super) kind: Option<FailureKind>,
    /// What failures of one sort have in common beyond request, kind and
    /// status: the check that failed, or else the message.
    pub(super) sort: String,
    pub(super) message: String,
    pub(super) url: String,
    pub(super) body: Option<String>,
}

/// How one request went.
#[derive(Debug, Default)]
pub(super) struct Outcome {
    /// Its position in the list.
    pub(super) index: usize,
    /// When it finished, from the start.
    pub(super) at: Duration,
    pub(super) latency: Duration,
    pub(super) status: Option<u16>,
    pub(super) bytes: u64,
    pub(super) connected: bool,
    /// How late it started.
    pub(super) lag: Duration,
    pub(super) failure: Option<Failed>,
}

impl Outcome {
    /// Whether the request never left: it has no latency to speak of.
    pub(super) fn not_sent(&self) -> bool {
        self.failure
            .as_ref()
            .is_some_and(|f| matches!(f.kind, Some(FailureKind::Request | FailureKind::Blocked)))
    }
}

#[derive(Debug)]
struct Timings {
    histogram: Histogram<u64>,
}

impl Timings {
    fn new() -> Self {
        Self {
            histogram: Histogram::new_with_bounds(1, LONGEST, 3).expect("valid bounds"),
        }
    }

    fn record(&mut self, latency: Duration) {
        let micros = u64::try_from(latency.as_micros()).unwrap_or(LONGEST);
        self.histogram.saturating_record(micros.max(1));
    }

    #[allow(clippy::cast_precision_loss)]
    fn latency(&self) -> Latency {
        let h = &self.histogram;
        if h.is_empty() {
            return Latency::default();
        }
        let ms = |micros: f64| (micros / 10.0).round() / 100.0;
        let at = |quantile: f64| ms(h.value_at_quantile(quantile) as f64);
        Latency {
            p50: at(0.50),
            p90: at(0.90),
            p95: at(0.95),
            p99: at(0.99),
            max: ms(h.max() as f64),
            mean: ms(h.mean()),
        }
    }
}

#[derive(Debug, Default)]
struct Interval {
    requests: u64,
    failed: u64,
    connections: u64,
    bytes: u64,
    lag: Duration,
}

/// Takes in outcomes as they happen.
#[derive(Debug)]
pub(super) struct Collector {
    items: Vec<RunItem>,
    all: Timings,
    totals: Totals,
    per_request: Vec<(u64, u64, Timings)>,
    interval: Interval,
    interval_timings: Timings,
    /// Each with its request's position and what its failures share.
    groups: Vec<(usize, String, FailureGroup)>,
    /// Failures beyond the sorts told apart.
    ungrouped: u64,
}

#[allow(clippy::cast_precision_loss)]
fn per_second(count: u64, seconds: f64) -> f64 {
    if seconds > 0.0 {
        (count as f64 / seconds * 100.0).round() / 100.0
    } else {
        0.0
    }
}

impl Collector {
    pub(super) fn new(items: Vec<RunItem>) -> Self {
        Self {
            per_request: items.iter().map(|_| (0, 0, Timings::new())).collect(),
            items,
            all: Timings::new(),
            totals: Totals::default(),
            interval: Interval::default(),
            interval_timings: Timings::new(),
            groups: Vec::new(),
            ungrouped: 0,
        }
    }

    pub(super) fn record(&mut self, outcome: Outcome) {
        let failed = outcome.failure.is_some();
        self.totals.requests += 1;
        self.totals.failed += u64::from(failed);
        self.totals.bytes += outcome.bytes;
        self.totals.connections += u64::from(outcome.connected);
        if let Some(status) = outcome.status {
            *self.totals.statuses.entry(status).or_default() += 1;
        }
        self.interval.requests += 1;
        self.interval.failed += u64::from(failed);
        self.interval.bytes += outcome.bytes;
        self.interval.connections += u64::from(outcome.connected);
        self.interval.lag = self.interval.lag.max(outcome.lag);
        let sent = !outcome.not_sent();
        if sent {
            self.all.record(outcome.latency);
            self.interval_timings.record(outcome.latency);
        }
        if let Some((requests, failures, timings)) = self.per_request.get_mut(outcome.index) {
            *requests += 1;
            *failures += u64::from(failed);
            if sent {
                timings.record(outcome.latency);
            }
        }
        if let Some(failed) = outcome.failure {
            self.group(outcome.index, outcome.status, outcome.at, failed);
        }
    }

    fn group(&mut self, index: usize, status: Option<u16>, at: Duration, failed: Failed) {
        if let Some(kind) = failed.kind {
            self.totals.failures.add(kind);
        }
        if let Some((.., group)) = self.groups.iter_mut().find(|(i, sort, g)| {
            *i == index && g.kind == failed.kind && g.status == status && *sort == failed.sort
        }) {
            group.count += 1;
            return;
        }
        if self.groups.len() == GROUPS {
            self.ungrouped += 1;
            return;
        }
        let item = self.items.get(index);
        self.groups.push((
            index,
            failed.sort,
            FailureGroup {
                request: item.map(|i| i.name.clone()).unwrap_or_default(),
                method: item.map(|i| i.method.clone()).unwrap_or_default(),
                kind: failed.kind,
                status,
                message: failed.message,
                url: failed.url,
                body: failed.body,
                count: 1,
                first_at: (at.as_secs_f64() * 100.0).round() / 100.0,
            },
        ));
    }

    pub(super) fn iteration_done(&mut self) {
        self.totals.iterations += 1;
    }

    pub(super) fn set_missed(&mut self, missed: u64) {
        self.totals.missed = missed;
    }

    /// Whether anything finished since the last point.
    pub(super) fn has_news(&self) -> bool {
        self.interval.requests > 0
    }

    /// The stretch since the last point, which lasted `seconds`.
    pub(super) fn point(&mut self, at: f64, seconds: f64, vus: usize) -> Point {
        let interval = std::mem::take(&mut self.interval);
        let latency = self.interval_timings.latency();
        self.interval_timings.histogram.reset();
        Point {
            at: (at * 100.0).round() / 100.0,
            vus,
            requests: interval.requests,
            failed: interval.failed,
            rps: per_second(interval.requests, seconds),
            latency,
            connections: interval.connections,
            bytes: interval.bytes,
            lag_ms: (interval.lag.as_secs_f64() * 100_000.0).round() / 100.0,
            containers: Vec::new(),
        }
    }

    /// The figures after `seconds`.
    #[allow(clippy::cast_precision_loss)]
    pub(super) fn totals(&self, seconds: f64) -> Totals {
        let mut totals = self.totals.clone();
        totals.rps = per_second(totals.requests, seconds);
        totals.latency = self.all.latency();
        if totals.requests > 0 {
            totals.error_rate =
                (totals.failed as f64 / totals.requests as f64 * 10_000.0).round() / 100.0;
        }
        totals
    }

    pub(super) fn per_request(&self) -> Vec<RequestStats> {
        self.items
            .iter()
            .zip(&self.per_request)
            .map(|(item, (requests, failed, timings))| RequestStats {
                path: item.path.clone(),
                name: item.name.clone(),
                method: item.method.clone(),
                requests: *requests,
                failed: *failed,
                latency: timings.latency(),
            })
            .collect()
    }

    /// The sorts of failure, the most frequent first.
    pub(super) fn failures(&self) -> Vec<FailureGroup> {
        let mut groups: Vec<FailureGroup> = self.groups.iter().map(|(.., g)| g.clone()).collect();
        groups.sort_by_key(|g| std::cmp::Reverse(g.count));
        groups
    }

    /// Failures of sorts beyond those told apart.
    pub(super) fn ungrouped(&self) -> u64 {
        self.ungrouped
    }
}
