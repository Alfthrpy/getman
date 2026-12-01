//! A load profile: the settings of a load test kept in a file of the
//! workspace, to be committed, shared and run again: `getman load
//! --profile checkout`, or from the Load test view.

use std::fmt;
use std::time::Duration;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use super::stages::parse_time;
use super::{LoadOptions, Stage, Threshold};

/// A length of time written as `90s`, `2m` or `1m30s`; a bare number is
/// seconds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Span(pub Duration);

impl fmt::Display for Span {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let seconds = self.0.as_secs_f64();
        if seconds >= 60.0 && seconds % 60.0 == 0.0 {
            write!(f, "{}m", seconds / 60.0)
        } else {
            write!(f, "{seconds}s")
        }
    }
}

impl Serialize for Span {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Span {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Written {
            Seconds(f64),
            Text(String),
        }
        let invalid = |text: String| {
            serde::de::Error::custom(format!("{text:?} is not a time; write it like 90s or 2m"))
        };
        match Written::deserialize(deserializer)? {
            Written::Seconds(s) => Duration::try_from_secs_f64(s)
                .map(Span)
                .map_err(|_| invalid(s.to_string())),
            Written::Text(text) => parse_time(text.trim())
                .map(Span)
                .ok_or_else(|| invalid(text)),
        }
    }
}

/// The settings of a load test. What is left out is what the command line
/// or the view would have by default.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Profile {
    /// What to call it.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub name: String,
    /// Folders and requests to send, in order, as paths in the workspace;
    /// the whole workspace when empty.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub targets: Vec<String>,
    /// The environment, by file name.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub environment: Option<String>,
    /// Virtual users.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vus: Option<u32>,
    /// How long to keep starting requests.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duration: Option<Span>,
    /// Passes to stop after.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub iterations: Option<u64>,
    /// Over how long users, or the rate, build up.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ramp_up: Option<Span>,
    /// Passes to start a second.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rate: Option<f64>,
    /// How the users change over the test, each as `30s:20`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub stages: Vec<Stage>,
    /// Whether each user keeps cookies; they do unless this says not.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cookies: Option<bool>,
    /// What the test must meet.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub thresholds: Vec<Threshold>,
    /// Conditions that end the test while it runs.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub abort_on: Vec<Threshold>,
    /// How long they must hold.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub abort_for: Option<Span>,
    /// Whether to stop when nothing succeeds; it does unless this says not.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fail_fast: Option<bool>,
}

impl Profile {
    /// The options the profile sets, over what a test has by default. The
    /// caller says what the targets and the environment are.
    pub fn options(&self) -> LoadOptions {
        let mut options = LoadOptions::default();
        if let Some(vus) = self.vus {
            options.vus = vus;
        }
        options.duration = self.duration.map(|s| s.0);
        options.iterations = self.iterations;
        options.ramp_up = self.ramp_up.map_or(Duration::ZERO, |s| s.0);
        options.rate = self.rate;
        options.stages.clone_from(&self.stages);
        options.cookies = self.cookies.unwrap_or(true);
        options.thresholds.clone_from(&self.thresholds);
        options.abort_on.clone_from(&self.abort_on);
        if let Some(span) = self.abort_for {
            options.abort_for = span.0;
        }
        if self.fail_fast == Some(false) {
            options.fail_fast = None;
        }
        options
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_profile_is_written_and_read_as_yaml() {
        let text = "\
name: Checkout under load
targets: [checkout]
environment: staging
stages: [30s:20, 1m:200, 30s:0]
cookies: false
thresholds: [p95<300ms, error_rate<1%]
abort_on: [error_rate>20%]
abort_for: 10s
fail_fast: false
";
        let profile: Profile = serde_yaml_ng::from_str(text).unwrap();
        assert_eq!(profile.name, "Checkout under load");
        assert_eq!(profile.stages.len(), 3);
        assert_eq!(profile.abort_for, Some(Span(Duration::from_secs(10))));
        let options = profile.options();
        assert!(!options.cookies);
        assert_eq!(options.fail_fast, None);
        assert_eq!(options.thresholds.len(), 2);
        assert_eq!(options.abort_for, Duration::from_secs(10));
        // Written again, it reads back the same, with nothing extra in it.
        let written = serde_yaml_ng::to_string(&profile).unwrap();
        assert!(!written.contains("vus"), "{written}");
        let again: Profile = serde_yaml_ng::from_str(&written).unwrap();
        assert_eq!(again, profile);
    }

    #[test]
    fn times_are_written_in_words_and_read_from_either() {
        let profile: Profile =
            serde_yaml_ng::from_str("duration: 2m\nramp_up: 90\nvus: 7\n").unwrap();
        assert_eq!(profile.duration, Some(Span(Duration::from_secs(120))));
        assert_eq!(profile.ramp_up, Some(Span(Duration::from_secs(90))));
        assert_eq!(Span(Duration::from_secs(120)).to_string(), "2m");
        assert_eq!(Span(Duration::from_secs(90)).to_string(), "90s");
        assert_eq!(Span(Duration::from_millis(1500)).to_string(), "1.5s");
        let options = profile.options();
        assert_eq!(options.vus, 7);
        assert_eq!(options.duration, Some(Duration::from_secs(120)));
        assert!(options.check().is_ok());
    }

    #[test]
    fn a_profile_with_a_mistake_says_where() {
        for bad in [
            "vus: lots\n",
            "duration: soon\n",
            "thresholds: [p95~3]\n",
            "stages: [fast]\n",
            "colour: red\n",
        ] {
            assert!(serde_yaml_ng::from_str::<Profile>(bad).is_err(), "{bad:?}");
        }
    }
}
