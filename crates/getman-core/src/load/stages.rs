//! Stages: how many users a test has as it goes. Between two levels the
//! number rises or falls evenly, so `30s:20` then `1m:100` climbs from 20
//! users to 100 over a minute, and a stage to 0 lets them go.

use std::fmt;
use std::str::FromStr;
use std::time::Duration;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::error::{Error, Result};

/// The most stages a test may have.
pub const MAX_STAGES: usize = 50;

/// A stretch of a test over which the users go to a level.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stage {
    /// How long the stretch lasts.
    pub duration: Duration,
    /// The number of users at its end; it starts at the level before.
    pub target: u32,
}

impl FromStr for Stage {
    type Err = Error;

    /// Reads `30s:20`, `1m30s:100` or `500ms:5`.
    fn from_str(text: &str) -> Result<Self> {
        let invalid = || {
            Error::Invalid(format!(
                "{text:?} is not a stage; write it like 30s:20, for 20 users after 30 seconds"
            ))
        };
        let (time, users) = text.split_once(':').ok_or_else(invalid)?;
        let duration = parse_time(time.trim()).ok_or_else(invalid)?;
        let target = users.trim().parse().map_err(|_| invalid())?;
        Ok(Self { duration, target })
    }
}

/// A time such as `90s`, `5m` or `1m30s`; a bare number is seconds.
pub(super) fn parse_time(text: &str) -> Option<Duration> {
    let mut total = 0.0_f64;
    let mut rest = text;
    if rest.is_empty() {
        return None;
    }
    while !rest.is_empty() {
        let end = rest
            .find(|c: char| !(c.is_ascii_digit() || c == '.'))
            .unwrap_or(rest.len());
        let (number, after) = rest.split_at(end);
        let value: f64 = number.parse().ok()?;
        let unit_end = after
            .find(|c: char| c.is_ascii_digit() || c == '.')
            .unwrap_or(after.len());
        let (unit, next) = after.split_at(unit_end);
        total += value
            * match unit {
                "" | "s" => 1.0,
                "ms" => 0.001,
                "m" => 60.0,
                "h" => 3600.0,
                _ => return None,
            };
        rest = next;
    }
    Duration::try_from_secs_f64(total).ok()
}

impl fmt::Display for Stage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}s:{}", self.duration.as_secs_f64(), self.target)
    }
}

impl Serialize for Stage {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Stage {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        String::deserialize(deserializer)?
            .parse()
            .map_err(serde::de::Error::custom)
    }
}

/// How long all the stages take.
pub(super) fn total(stages: &[Stage]) -> Duration {
    stages.iter().map(|s| s.duration).sum()
}

/// The most users any stage reaches.
pub(super) fn peak(stages: &[Stage]) -> u32 {
    stages.iter().map(|s| s.target).max().unwrap_or(0)
}

/// Refuses stages that cannot make a test.
pub(super) fn check(stages: &[Stage], max_users: u32, max_time: Duration) -> Result<()> {
    let invalid = |message: String| Err(Error::Invalid(message));
    if stages.len() > MAX_STAGES {
        return invalid(format!("use at most {MAX_STAGES} stages"));
    }
    if stages.iter().any(|s| s.duration < Duration::from_secs(1)) {
        return invalid("a stage lasts at least a second".into());
    }
    if peak(stages) == 0 {
        return invalid("a test needs a stage with at least one user".into());
    }
    if peak(stages) > max_users {
        return invalid(format!("use between 1 and {max_users} users"));
    }
    if total(stages) > max_time {
        return invalid(format!("a test takes up to {} seconds", max_time.as_secs()));
    }
    Ok(())
}

/// The users there are `at` seconds in, between the levels of the stages.
pub(super) fn users_at(stages: &[Stage], at: f64) -> f64 {
    let mut begin = 0.0_f64;
    let mut level = 0.0_f64;
    for stage in stages {
        let end = begin + stage.duration.as_secs_f64();
        let target = f64::from(stage.target);
        if at < end {
            return level + (target - level) * ((at - begin) / (end - begin)).clamp(0.0, 1.0);
        }
        begin = end;
        level = target;
    }
    level
}

/// When user `number` (from 0) is next wanted, at or after `from` seconds:
/// when there are more users than `number`. `None` if never again.
pub(super) fn next_wanted(stages: &[Stage], number: u32, from: f64) -> Option<f64> {
    let number = f64::from(number);
    if users_at(stages, from) > number {
        return Some(from);
    }
    let mut begin = 0.0_f64;
    let mut level = 0.0_f64;
    for stage in stages {
        let end = begin + stage.duration.as_secs_f64();
        let target = f64::from(stage.target);
        if end > from && target > number && level.max(target) > number {
            // The users cross `number` inside this stage, or are there
            // already at its start.
            let crossing = if target > level && level <= number {
                begin + (number - level) / (target - level) * (end - begin)
            } else {
                begin
            };
            // Just past the crossing, where there are more than `number`.
            let when = crossing.max(from) + 1e-6;
            if users_at(stages, when) > number {
                return Some(when);
            }
        }
        begin = end;
        level = target;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stages(text: &str) -> Vec<Stage> {
        text.split_whitespace()
            .map(|s| s.parse().unwrap())
            .collect()
    }

    #[test]
    fn stages_are_read_and_written() {
        let stage: Stage = "1m30s:100".parse().unwrap();
        assert_eq!(stage.duration, Duration::from_secs(90));
        assert_eq!(stage.target, 100);
        assert_eq!(
            "500ms:5".parse::<Stage>().unwrap().duration,
            Duration::from_millis(500)
        );
        assert_eq!(
            "30:2".parse::<Stage>().unwrap().duration,
            Duration::from_secs(30)
        );
        assert_eq!(stage.to_string(), "90s:100");
        for bad in ["", "30s", "30s:", ":5", "x:5", "30s:-1", "30q:5", "30s:5:5"] {
            assert!(bad.parse::<Stage>().is_err(), "{bad:?}");
        }
    }

    #[test]
    fn users_rise_and_fall_evenly() {
        let s = stages("10s:20 10s:20 10s:0");
        assert!((users_at(&s, 0.0)).abs() < 1e-9);
        assert!((users_at(&s, 5.0) - 10.0).abs() < 1e-9);
        assert!((users_at(&s, 10.0) - 20.0).abs() < 1e-9);
        assert!((users_at(&s, 15.0) - 20.0).abs() < 1e-9);
        assert!((users_at(&s, 25.0) - 10.0).abs() < 1e-9);
        assert!(users_at(&s, 99.0).abs() < 1e-9);
        assert_eq!(total(&s), Duration::from_secs(30));
        assert_eq!(peak(&s), 20);
    }

    #[test]
    fn a_user_is_wanted_while_there_are_more_users_than_its_number() {
        let s = stages("10s:20 10s:20 10s:0");
        // User 0 is wanted almost at once; user 10 half way up.
        assert!(next_wanted(&s, 0, 0.0).unwrap() < 0.01);
        let ten = next_wanted(&s, 10, 0.0).unwrap();
        assert!((ten - 5.0).abs() < 0.01, "{ten}");
        // Wanted now stays now.
        assert_eq!(next_wanted(&s, 10, 12.0), Some(12.0));
        // On the way down, user 10 is let go at 25 s and not wanted again.
        assert_eq!(next_wanted(&s, 10, 26.0), None);
        // A level that goes up again wants it again.
        let s = stages("10s:10 10s:0 10s:10");
        let again = next_wanted(&s, 5, 15.0).unwrap();
        assert!(again > 20.0 && again < 26.0, "{again}");
    }

    #[test]
    fn stages_that_cannot_make_a_test_are_refused() {
        let max = Duration::from_secs(3600);
        assert!(check(&stages("10s:5"), 2000, max).is_ok());
        assert!(check(&[], 2000, max).is_err());
        assert!(check(&stages("10s:0"), 2000, max).is_err());
        assert!(check(&stages("10s:3000"), 2000, max).is_err());
        assert!(check(&stages("500ms:3"), 2000, max).is_err());
        assert!(check(&stages("2h:3"), 2000, max).is_err());
        assert!(
            check(
                &vec![
                    Stage {
                        duration: Duration::from_secs(1),
                        target: 1
                    };
                    51
                ],
                2000,
                max
            )
            .is_err()
        );
    }
}
