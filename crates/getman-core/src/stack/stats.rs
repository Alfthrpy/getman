//! What the stack's containers use, read once a second while a load test
//! runs.
//!
//! The figures come from the containers' Linux control groups: reading a
//! few files disturbs the machine being measured far less than starting
//! Podman every second would. Podman is asked again only when a container
//! has gone.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use tokio::task::JoinHandle;
use tokio::time::Instant;

use super::{Container, Stack};
use crate::error::{Error, Result};
use crate::load::{Samples, ServiceSample};

/// Where control groups are mounted.
const CGROUPS: &str = "/sys/fs/cgroup";

/// How often the containers are read.
const EVERY: Duration = Duration::from_secs(1);

/// What one control group has used so far.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Reading {
    cpu_micros: u64,
    periods: u64,
    throttled: u64,
    memory: u64,
    oom_kills: u64,
}

/// The value of `name` in a file of `name value` lines.
fn field(text: &str, name: &str) -> Option<u64> {
    text.lines()
        .find_map(|line| line.strip_prefix(name)?.strip_prefix(' '))
        .and_then(|value| value.trim().parse().ok())
}

fn read(group: &Path) -> Option<Reading> {
    let file = |name: &str| fs::read_to_string(group.join(name)).ok();
    let cpu = file("cpu.stat")?;
    let current: u64 = file("memory.current")?.trim().parse().ok()?;
    // File pages the kernel can drop at once are not memory in use; this
    // is what `podman stats` leaves out too.
    let reclaimable = file("memory.stat")
        .and_then(|text| field(&text, "inactive_file"))
        .unwrap_or_default();
    Some(Reading {
        cpu_micros: field(&cpu, "usage_usec")?,
        periods: field(&cpu, "nr_periods").unwrap_or_default(),
        throttled: field(&cpu, "nr_throttled").unwrap_or_default(),
        memory: current.saturating_sub(reclaimable),
        oom_kills: file("memory.events")
            .and_then(|text| field(&text, "oom_kill"))
            .unwrap_or_default(),
    })
}

#[derive(Debug)]
struct Watched {
    container: Container,
    group: PathBuf,
    last: Option<(Instant, Reading)>,
}

/// Follows what containers use from one reading to the next.
#[derive(Debug)]
pub(super) struct Meter {
    root: PathBuf,
    watched: Vec<Watched>,
    /// Services that lost a container to the memory limit.
    killed: Vec<String>,
}

/// The sums of one service's containers.
#[derive(Default)]
struct Sum {
    sample: ServiceSample,
    periods: u64,
    throttled: u64,
    unlimited_cpu: bool,
    unlimited_memory: bool,
}

impl Meter {
    pub(super) fn new(root: impl Into<PathBuf>, containers: &[Container]) -> Self {
        let mut meter = Self {
            root: root.into(),
            watched: Vec::new(),
            killed: Vec::new(),
        };
        meter.follow(containers);
        meter
    }

    /// Takes in the containers there are now, keeping the history of those
    /// already followed.
    pub(super) fn follow(&mut self, containers: &[Container]) {
        for container in containers {
            if container.oom_killed && !self.killed.contains(&container.service) {
                self.killed.push(container.service.clone());
            }
        }
        let mut before: BTreeMap<String, Watched> = self
            .watched
            .drain(..)
            .map(|w| (w.container.id.clone(), w))
            .collect();
        for container in containers {
            if container.state != "running" || container.cgroup.is_empty() {
                continue;
            }
            let group = self.root.join(container.cgroup.trim_start_matches('/'));
            let last = before
                .remove(&container.id)
                .filter(|w| w.group == group)
                .and_then(|w| w.last)
                .or_else(|| Some((Instant::now(), read(&group)?)));
            self.watched.push(Watched {
                container: container.clone(),
                group,
                last,
            });
        }
    }

    /// What each service used since the last call, and whether a container
    /// could not be read.
    #[allow(clippy::cast_precision_loss)]
    pub(super) fn sample(&mut self) -> (Vec<ServiceSample>, bool) {
        let now = Instant::now();
        let mut services: BTreeMap<String, Sum> = BTreeMap::new();
        let mut lost = false;
        for watched in &mut self.watched {
            let Some(reading) = read(&watched.group) else {
                lost = true;
                continue;
            };
            let Some((then, before)) = watched.last.replace((now, reading)) else {
                continue;
            };
            let seconds = (now - then).as_secs_f64();
            if seconds <= 0.0 {
                continue;
            }
            let service = &watched.container.service;
            let sum = services.entry(service.clone()).or_default();
            sum.sample.service.clone_from(service);
            sum.sample.cpus +=
                reading.cpu_micros.saturating_sub(before.cpu_micros) as f64 / 1e6 / seconds;
            sum.sample.memory += reading.memory;
            sum.sample.oom_killed |= reading.oom_kills > 0;
            sum.periods += reading.periods.saturating_sub(before.periods);
            sum.throttled += reading.throttled.saturating_sub(before.throttled);
            match watched.container.cpus {
                Some(limit) => *sum.sample.cpu_limit.get_or_insert(0.0) += limit,
                None => sum.unlimited_cpu = true,
            }
            match watched.container.memory {
                Some(limit) => *sum.sample.memory_limit.get_or_insert(0) += limit.bytes(),
                None => sum.unlimited_memory = true,
            }
        }
        for service in &self.killed {
            let sum = services.entry(service.clone()).or_default();
            sum.sample.service.clone_from(service);
            sum.sample.oom_killed = true;
        }
        let samples = services
            .into_values()
            .map(|mut sum| {
                let sample = &mut sum.sample;
                sample.cpus = (sample.cpus * 1000.0).round() / 1000.0;
                if sum.unlimited_cpu {
                    sample.cpu_limit = None;
                }
                if sum.unlimited_memory {
                    sample.memory_limit = None;
                }
                sample.throttled = (sum.periods > 0)
                    .then(|| (sum.throttled as f64 / sum.periods as f64 * 1000.0).round() / 10.0);
                sum.sample
            })
            .collect();
        (samples, lost)
    }
}

/// Containers being watched; watching stops when this is dropped.
#[derive(Debug)]
pub struct Watch {
    samples: Samples,
    task: JoinHandle<()>,
}

impl Watch {
    /// Where the latest figures are left, for a load test to take.
    pub fn samples(&self) -> Samples {
        Arc::clone(&self.samples)
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Stack {
    /// Starts reading what the running containers use, once a second.
    pub async fn watch(&self) -> Result<Watch> {
        let containers = self.containers().await?;
        if !containers.iter().any(|c| c.state == "running") {
            return Err(Error::Invalid(
                "the stack is not running, so there is no usage to show".into(),
            ));
        }
        let mut meter = Meter::new(CGROUPS, &containers);
        if meter.watched.iter().all(|w| w.last.is_none()) {
            return Err(Error::Invalid(
                "container usage is read from Linux control groups, which cannot be read here"
                    .into(),
            ));
        }
        let samples = Samples::default();
        let latest = Arc::clone(&samples);
        let stack = self.clone();
        let task = tokio::spawn(async move {
            let mut ticker = tokio::time::interval_at(Instant::now() + EVERY, EVERY);
            loop {
                ticker.tick().await;
                let (read, lost) = meter.sample();
                *latest.lock().expect("samples lock") = read;
                // A container went: it may have been restarted, or killed.
                if lost && let Ok(containers) = stack.containers().await {
                    meter.follow(&containers);
                }
            }
        });
        Ok(Watch { samples, task })
    }
}
