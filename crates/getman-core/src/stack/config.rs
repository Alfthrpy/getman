//! `.getman/stack.yaml`: which compose files a workspace's stack uses and
//! how much CPU and memory each service gets.
//!
//! The file lives in Getman's state directory because it describes this
//! machine: how much a laptop can spare is no business of the repository.

use std::fmt;
use std::path::{Path, PathBuf};
use std::str::FromStr;

use indexmap::IndexMap;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::error::{Error, Result};

/// The settings file, in the state directory.
pub const CONFIG_FILE: &str = "stack.yaml";

/// The override file Getman writes beside it before starting the stack.
pub const LIMITS_FILE: &str = "stack.limits.yaml";

const KIB: u64 = 1024;
const MIB: u64 = 1024 * KIB;
const GIB: u64 = 1024 * MIB;

/// The smallest memory limit accepted. A container needs more than this to
/// start at all, and a smaller number is nearly always a missing unit.
const MIN_MEMORY: u64 = 16 * MIB;

/// The smallest CPU limit Podman accepts.
const MIN_CPUS: f64 = 0.01;

/// An amount of memory, written as compose writes it: `512m`, `1.5g`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Memory(u64);

impl Memory {
    /// An amount in bytes.
    pub fn from_bytes(bytes: u64) -> Self {
        Self(bytes)
    }

    /// The amount in bytes.
    pub fn bytes(self) -> u64 {
        self.0
    }
}

impl FromStr for Memory {
    type Err = Error;

    fn from_str(text: &str) -> Result<Self> {
        let invalid = || {
            Error::Invalid(format!(
                "{text:?} is not an amount of memory; write it like 512m or 2g"
            ))
        };
        let lower = text.trim().to_ascii_lowercase();
        let end = lower
            .find(|c: char| !c.is_ascii_digit() && c != '.')
            .unwrap_or(lower.len());
        let (number, unit) = lower.split_at(end);
        let unit = match unit.trim() {
            "" | "b" => 1,
            "k" | "kb" | "kib" => KIB,
            "m" | "mb" | "mib" => MIB,
            "g" | "gb" | "gib" => GIB,
            _ => return Err(invalid()),
        };
        let number: f64 = number.parse().map_err(|_| invalid())?;
        #[allow(clippy::cast_precision_loss)]
        let bytes = (number * unit as f64).round();
        if !bytes.is_finite() || !(0.0..=1e18).contains(&bytes) {
            return Err(invalid());
        }
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        Ok(Self(bytes as u64))
    }
}

impl fmt::Display for Memory {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (unit, letter) in [(GIB, "g"), (MIB, "m"), (KIB, "k")] {
            if self.0 >= unit && self.0.is_multiple_of(unit) {
                return write!(f, "{}{letter}", self.0 / unit);
            }
        }
        write!(f, "{}b", self.0)
    }
}

impl Serialize for Memory {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Memory {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Written {
            Bytes(u64),
            Text(String),
        }
        match Written::deserialize(deserializer)? {
            Written::Bytes(bytes) => Ok(Self(bytes)),
            Written::Text(text) => text.parse().map_err(serde::de::Error::custom),
        }
    }
}

/// What one service may use. A value left out stays as the compose file
/// has it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Limit {
    /// CPUs, such as `0.5` or `2`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cpus: Option<f64>,
    /// Memory, swap included.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub memory: Option<Memory>,
}

impl Limit {
    /// Whether it limits nothing.
    pub fn is_empty(&self) -> bool {
        self.cpus.is_none() && self.memory.is_none()
    }

    /// Refuses values no container could run with.
    pub fn check(&self, service: &str) -> Result<()> {
        if let Some(cpus) = self.cpus
            && !(cpus.is_finite() && cpus >= MIN_CPUS)
        {
            return Err(Error::Invalid(format!(
                "{service}: {cpus} CPUs is too few; use at least {MIN_CPUS}"
            )));
        }
        if let Some(memory) = self.memory
            && memory.bytes() < MIN_MEMORY
        {
            return Err(Error::Invalid(format!(
                "{service}: {memory} of memory is too little; use at least {}, and give it a unit, as in 512m",
                Memory(MIN_MEMORY)
            )));
        }
        Ok(())
    }
}

/// A change to one service's limit, as the command line writes it.
#[derive(Debug, Clone, PartialEq)]
pub struct LimitChange {
    /// The service in the compose file.
    pub service: String,
    /// The values to set; `None` removes the service's limit.
    pub limit: Option<Limit>,
}

impl FromStr for LimitChange {
    type Err = Error;

    /// Reads `api=cpus:1,mem:512m`, or `api=none` to remove a limit.
    fn from_str(text: &str) -> Result<Self> {
        let invalid = || {
            Error::Invalid(format!(
                "{text:?} should look like api=cpus:1,mem:512m, or api=none"
            ))
        };
        let (service, values) = text.split_once('=').ok_or_else(invalid)?;
        let service = service.trim();
        if service.is_empty() {
            return Err(invalid());
        }
        if values.trim() == "none" {
            return Ok(Self {
                service: service.to_owned(),
                limit: None,
            });
        }
        let mut limit = Limit::default();
        for part in values.split(',') {
            let (name, value) = part.split_once(':').ok_or_else(invalid)?;
            match name.trim() {
                "cpus" | "cpu" => {
                    limit.cpus = Some(value.trim().parse().map_err(|_| invalid())?);
                }
                "mem" | "memory" => limit.memory = Some(value.parse()?),
                _ => return Err(invalid()),
            }
        }
        limit.check(service)?;
        Ok(Self {
            service: service.to_owned(),
            limit: Some(limit),
        })
    }
}

/// A workspace's stack settings.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct StackConfig {
    /// Compose files, relative to the workspace, in the order compose reads
    /// them. Left empty, Getman looks for them.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub compose: Vec<String>,
    /// Limits per service.
    #[serde(skip_serializing_if = "IndexMap::is_empty")]
    pub services: IndexMap<String, Limit>,
    /// An address on this machine that answers once the stack is ready.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub ready: String,
}

impl StackConfig {
    /// Applies a change: values it names are set and the others kept.
    pub fn apply(&mut self, change: &LimitChange) {
        let Some(new) = change.limit else {
            self.services.shift_remove(&change.service);
            return;
        };
        let limit = self.services.entry(change.service.clone()).or_default();
        limit.cpus = new.cpus.or(limit.cpus);
        limit.memory = new.memory.or(limit.memory);
    }

    /// Refuses limits no container could run with.
    pub fn check(&self) -> Result<()> {
        self.services
            .iter()
            .try_for_each(|(service, limit)| limit.check(service))
    }
}

/// The names compose looks for, the preferred one first, each with the
/// override file compose reads beside it.
const NAMES: [(&str, [&str; 2]); 4] = [
    (
        "compose.yaml",
        ["compose.override.yaml", "compose.override.yml"],
    ),
    (
        "compose.yml",
        ["compose.override.yml", "compose.override.yaml"],
    ),
    (
        "docker-compose.yaml",
        [
            "docker-compose.override.yaml",
            "docker-compose.override.yml",
        ],
    ),
    (
        "docker-compose.yml",
        [
            "docker-compose.override.yml",
            "docker-compose.override.yaml",
        ],
    ),
];

/// The directory compose files may come from: the root of the git
/// repository around `workspace`, or the workspace itself outside one.
pub(crate) fn boundary(workspace: &Path) -> PathBuf {
    workspace
        .ancestors()
        .find(|dir| dir.join(".git").exists())
        .unwrap_or(workspace)
        .to_path_buf()
}

/// Looks for a compose file from the workspace up to the repository's
/// root, and returns it with its override file, if there is one.
fn discover(workspace: &Path, boundary: &Path) -> Vec<PathBuf> {
    for dir in workspace.ancestors() {
        for (name, overrides) in NAMES {
            let file = dir.join(name);
            if file.is_file() {
                let extra = overrides.iter().map(|o| dir.join(o)).find(|p| p.is_file());
                return std::iter::once(file).chain(extra).collect();
            }
        }
        if dir == boundary {
            break;
        }
    }
    Vec::new()
}

/// The compose files a stack uses, as absolute paths. Files named in the
/// settings must stay inside the repository.
pub(crate) fn compose_files(workspace: &Path, config: &StackConfig) -> Result<Vec<PathBuf>> {
    let workspace = workspace
        .canonicalize()
        .map_err(|e| Error::io(workspace, e))?;
    let boundary = boundary(&workspace);
    if config.compose.is_empty() {
        let found = discover(&workspace, &boundary);
        if found.is_empty() {
            return Err(Error::Invalid(format!(
                "no compose file found in {} or above it; name one under `compose:` in .getman/{CONFIG_FILE}",
                workspace.display()
            )));
        }
        return Ok(found);
    }
    config
        .compose
        .iter()
        .map(|name| {
            let file = workspace
                .join(name)
                .canonicalize()
                .map_err(|e| Error::io(workspace.join(name), e))?;
            if file.starts_with(&boundary) {
                Ok(file)
            } else {
                Err(Error::Invalid(format!(
                    "{name} is outside {}; a stack only reads compose files of its own repository",
                    boundary.display()
                )))
            }
        })
        .collect()
}
