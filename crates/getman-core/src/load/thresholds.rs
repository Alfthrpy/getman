//! Thresholds: what a test must meet to pass, such as `p95<300ms`.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use super::stats::{Point, Totals};
use crate::error::{Error, Result};

/// What a threshold looks at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Metric {
    /// Median latency.
    P50,
    /// 90th percentile latency.
    P90,
    /// 95th percentile latency.
    P95,
    /// 99th percentile latency.
    P99,
    /// The slowest request.
    Max,
    /// Average latency.
    Mean,
    /// Failed requests, as a percentage.
    ErrorRate,
    /// Requests a second.
    Rps,
}

const METRICS: [(&str, Metric); 8] = [
    ("p50", Metric::P50),
    ("p90", Metric::P90),
    ("p95", Metric::P95),
    ("p99", Metric::P99),
    ("max", Metric::Max),
    ("mean", Metric::Mean),
    ("error_rate", Metric::ErrorRate),
    ("rps", Metric::Rps),
];

impl Metric {
    fn name(self) -> &'static str {
        METRICS
            .iter()
            .find(|(_, m)| *m == self)
            .map_or("", |(name, _)| name)
    }

    fn unit(self) -> &'static str {
        match self {
            Self::ErrorRate => "%",
            Self::Rps => "",
            _ => "ms",
        }
    }
}

/// The comparisons, the two-character ones first so they are found.
const OPERATORS: [&str; 4] = ["<=", ">=", "<", ">"];

/// One condition on a test's totals.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Threshold {
    /// What it looks at.
    pub metric: Metric,
    operator: &'static str,
    /// The value compared with, in milliseconds, percent or requests a
    /// second.
    pub value: f64,
}

/// How a threshold came out.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ThresholdResult {
    /// The threshold as written.
    pub threshold: String,
    /// The value the test reached; `None` when nothing was measured.
    pub actual: Option<f64>,
    /// Whether it was met.
    pub passed: bool,
}

impl FromStr for Threshold {
    type Err = Error;

    fn from_str(text: &str) -> Result<Self> {
        let invalid = || {
            Error::Invalid(format!(
                "{text:?} is not a threshold; write it like p95<300ms, error_rate<1% or rps>200"
            ))
        };
        let compact: String = text
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect::<String>()
            .to_ascii_lowercase();
        let (at, operator) = OPERATORS
            .iter()
            .find_map(|op| compact.find(op).map(|at| (at, *op)))
            .ok_or_else(invalid)?;
        let name = &compact[..at];
        let metric = METRICS
            .iter()
            .find(|(n, _)| *n == name)
            .map(|(_, m)| *m)
            .ok_or_else(invalid)?;
        let written = &compact[at + operator.len()..];
        let (number, scale) = match metric {
            Metric::ErrorRate => (written.strip_suffix('%').unwrap_or(written), 1.0),
            Metric::Rps => (written, 1.0),
            _ => match (written.strip_suffix("ms"), written.strip_suffix('s')) {
                (Some(ms), _) => (ms, 1.0),
                (None, Some(seconds)) => (seconds, 1000.0),
                (None, None) => (written, 1.0),
            },
        };
        let value: f64 = number.parse().map_err(|_| invalid())?;
        if !value.is_finite() || value < 0.0 {
            return Err(invalid());
        }
        Ok(Self {
            metric,
            operator,
            value: value * scale,
        })
    }
}

impl fmt::Display for Threshold {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}{}{}{}",
            self.metric.name(),
            self.operator,
            self.value,
            self.metric.unit()
        )
    }
}

impl Serialize for Threshold {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Threshold {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        String::deserialize(deserializer)?
            .parse()
            .map_err(serde::de::Error::custom)
    }
}

impl Threshold {
    /// Whether `actual` is on the right side of the value.
    pub(super) fn holds(&self, actual: f64) -> bool {
        match self.operator {
            "<" => actual < self.value,
            "<=" => actual <= self.value,
            ">" => actual > self.value,
            _ => actual >= self.value,
        }
    }

    /// What the metric was in one second of the test; `None` when no
    /// request finished in it.
    pub(super) fn of_point(&self, point: &Point) -> Option<f64> {
        if point.requests == 0 {
            return None;
        }
        let latency = point.latency;
        Some(match self.metric {
            Metric::P50 => latency.p50,
            Metric::P90 => latency.p90,
            Metric::P95 => latency.p95,
            Metric::P99 => latency.p99,
            Metric::Max => latency.max,
            Metric::Mean => latency.mean,
            #[allow(clippy::cast_precision_loss)]
            Metric::ErrorRate => point.failed as f64 * 100.0 / point.requests as f64,
            Metric::Rps => point.rps,
        })
    }

    /// Whether the totals meet it. Without a single request, nothing is
    /// met: a test that measured nothing has shown nothing.
    pub fn evaluate(&self, totals: &Totals) -> ThresholdResult {
        let latency = totals.latency;
        let actual = (totals.requests > 0).then_some(match self.metric {
            Metric::P50 => latency.p50,
            Metric::P90 => latency.p90,
            Metric::P95 => latency.p95,
            Metric::P99 => latency.p99,
            Metric::Max => latency.max,
            Metric::Mean => latency.mean,
            Metric::ErrorRate => totals.error_rate,
            Metric::Rps => totals.rps,
        });
        let passed = actual.is_some_and(|actual| self.holds(actual));
        ThresholdResult {
            threshold: self.to_string(),
            actual,
            passed,
        }
    }
}
