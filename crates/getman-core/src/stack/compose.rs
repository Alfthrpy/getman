//! Reading what `compose config` reports, writing the override that sets
//! limits, and pointing out what deserves a second look before starting.

use std::collections::BTreeSet;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener};

use indexmap::IndexMap;
use serde_json::{Map, Value, json};

use super::config::{Limit, Memory};
use super::{Capacity, Warning};
use crate::error::{Error, Result};

/// A service as the compose files describe it.
#[derive(Debug, Clone, Default)]
pub(crate) struct Service {
    pub(crate) name: String,
    pub(crate) image: Option<String>,
    pub(crate) build: bool,
    /// The CPU limit of the compose files.
    pub(crate) cpus: Option<f64>,
    /// The memory limit of the compose files.
    pub(crate) memory: Option<Memory>,
    pub(crate) replicas: u64,
    /// `deploy.resources.reservations.cpus`.
    reserved_cpus: Option<f64>,
    /// `deploy.resources.reservations.memory`.
    reserved_memory: Option<Memory>,
    /// `mem_reservation`.
    mem_reservation: Option<Memory>,
    pub(crate) container_name: Option<String>,
    /// Host ports the service publishes over TCP.
    pub(crate) ports: Vec<(IpAddr, u16)>,
    /// What reaches beyond the container, in words.
    reach: Vec<String>,
}

/// A named volume of the project.
#[derive(Debug, Clone)]
pub(crate) struct Volume {
    pub(crate) key: String,
    pub(crate) name: String,
    pub(crate) external: bool,
}

/// What the compose files describe.
#[derive(Debug, Clone, Default)]
pub(crate) struct Model {
    pub(crate) services: Vec<Service>,
    pub(crate) volumes: Vec<Volume>,
}

/// A number compose writes either as a number or as text.
fn number(value: &Value) -> Option<f64> {
    value
        .as_f64()
        .or_else(|| value.as_str().and_then(|s| s.trim().parse().ok()))
        .filter(|n| *n > 0.0)
}

/// An amount of memory, which compose writes as bytes in text.
fn memory(value: &Value) -> Option<Memory> {
    value
        .as_u64()
        .map(Memory::from_bytes)
        .or_else(|| value.as_str().and_then(|s| s.parse().ok()))
        .filter(|m| m.bytes() > 0)
}

fn text(value: &Value) -> Option<String> {
    value.as_str().filter(|s| !s.is_empty()).map(str::to_owned)
}

fn list(value: &Value) -> impl Iterator<Item = &Value> {
    value.as_array().into_iter().flatten()
}

impl Model {
    /// Reads the output of `compose config --format json`. Only what Getman
    /// shows is taken: the output also holds every environment value.
    pub(crate) fn parse(config: &str) -> Result<Self> {
        let config: Value = serde_json::from_str(config).map_err(|e| {
            Error::Invalid(format!(
                "compose described the stack in a way Getman cannot read: {e}"
            ))
        })?;
        let mut services: Vec<Service> = config["services"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(name, service)| Service::parse(name, service))
            .collect();
        services.sort_by(|a, b| a.name.cmp(&b.name));
        let volumes = config["volumes"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(key, volume)| Volume {
                key: key.clone(),
                name: text(&volume["name"]).unwrap_or_else(|| key.clone()),
                external: volume["external"].as_bool().unwrap_or(false),
            })
            .collect();
        Ok(Self { services, volumes })
    }

    pub(crate) fn service(&self, name: &str) -> Option<&Service> {
        self.services.iter().find(|s| s.name == name)
    }
}

impl Service {
    fn parse(name: &str, service: &Value) -> Self {
        let resources = &service["deploy"]["resources"];
        let ports = list(&service["ports"])
            .filter(|p| p["protocol"].as_str().is_none_or(|p| p == "tcp"))
            .filter_map(|p| {
                let published = &p["published"];
                let port = published
                    .as_u64()
                    .or_else(|| published.as_str().and_then(|s| s.parse().ok()))
                    .and_then(|n| u16::try_from(n).ok())
                    .filter(|n| *n > 0)?;
                let ip = p["host_ip"]
                    .as_str()
                    .and_then(|ip| ip.parse().ok())
                    .unwrap_or(IpAddr::V4(Ipv4Addr::UNSPECIFIED));
                Some((ip, port))
            })
            .collect();

        let mut reach = Vec::new();
        if service["privileged"].as_bool() == Some(true) {
            reach.push("runs privileged".to_owned());
        }
        if service["network_mode"].as_str() == Some("host") {
            reach.push("uses the host's network".to_owned());
        }
        if service["pid"].as_str() == Some("host") {
            reach.push("sees the host's processes".to_owned());
        }
        for capability in list(&service["cap_add"]).filter_map(Value::as_str) {
            reach.push(format!("adds the capability {capability}"));
        }
        for device in list(&service["devices"]) {
            if let Some(source) = device.as_str().or_else(|| device["source"].as_str()) {
                reach.push(format!("uses the device {source}"));
            }
        }
        for mount in list(&service["volumes"]) {
            if mount["type"].as_str() == Some("bind")
                && let Some(source) = mount["source"].as_str()
            {
                let access = if mount["read_only"].as_bool() == Some(true) {
                    "read"
                } else {
                    "read and write"
                };
                reach.push(format!("can {access} {source} on this machine"));
            }
        }

        Self {
            name: name.to_owned(),
            image: text(&service["image"]),
            build: !service["build"].is_null(),
            cpus: number(&service["cpus"]).or_else(|| number(&resources["limits"]["cpus"])),
            memory: memory(&service["mem_limit"])
                .or_else(|| memory(&resources["limits"]["memory"])),
            replicas: service["deploy"]["replicas"]
                .as_u64()
                .or_else(|| service["scale"].as_u64())
                .unwrap_or(1),
            reserved_cpus: number(&resources["reservations"]["cpus"]),
            reserved_memory: memory(&resources["reservations"]["memory"]),
            mem_reservation: memory(&service["mem_reservation"]),
            container_name: text(&service["container_name"]),
            ports,
            reach,
        }
    }

    /// The part of the override that holds this service to `limit`.
    ///
    /// Compose refuses a project where the two ways of writing a limit
    /// disagree (`cpus` and `deploy.resources.limits.cpus`), and which of
    /// them the repository uses is its own choice, so both are written. A
    /// reservation above the new limit would be refused too, so it is
    /// lowered to the limit.
    fn override_for(&self, limit: &Limit) -> Value {
        let mut service = Map::new();
        let mut limits = Map::new();
        let mut reservations = Map::new();
        if let Some(cpus) = limit.cpus {
            service.insert("cpus".into(), json!(cpus));
            limits.insert("cpus".into(), json!(cpus.to_string()));
            if self.reserved_cpus.is_some_and(|r| r > cpus) {
                reservations.insert("cpus".into(), json!(cpus.to_string()));
            }
        }
        if let Some(amount) = limit.memory {
            let written = json!(amount.to_string());
            service.insert("mem_limit".into(), written.clone());
            // Without this a container swaps instead of running out, and
            // the limit measures the disk.
            service.insert("memswap_limit".into(), written.clone());
            limits.insert("memory".into(), written.clone());
            if self.reserved_memory.is_some_and(|r| r > amount) {
                reservations.insert("memory".into(), written.clone());
            }
            if self.mem_reservation.is_some_and(|r| r > amount) {
                service.insert("mem_reservation".into(), written);
            }
        }
        let mut resources = Map::new();
        resources.insert("limits".into(), Value::Object(limits));
        if !reservations.is_empty() {
            resources.insert("reservations".into(), Value::Object(reservations));
        }
        service.insert("deploy".into(), json!({ "resources": resources }));
        Value::Object(service)
    }
}

/// The override file for the limits, or `None` if they limit none of the
/// stack's services.
pub(crate) fn override_yaml(
    model: &Model,
    limits: &IndexMap<String, Limit>,
) -> Result<Option<String>> {
    let services: Map<String, Value> = model
        .services
        .iter()
        .filter_map(|service| {
            let limit = limits.get(&service.name).filter(|l| !l.is_empty())?;
            Some((service.name.clone(), service.override_for(limit)))
        })
        .collect();
    if services.is_empty() {
        return Ok(None);
    }
    let body = serde_yaml_ng::to_string(&json!({ "services": services }))
        .map_err(|e| Error::Invalid(format!("the limits could not be written: {e}")))?;
    Ok(Some(format!(
        "# Written by Getman from stack.yaml each time the stack starts.\n{body}"
    )))
}

/// Whether something already listens where a service wants to publish.
fn taken(ip: IpAddr, port: u16) -> bool {
    matches!(
        TcpListener::bind(SocketAddr::new(ip, port)),
        Err(e) if e.kind() == std::io::ErrorKind::AddrInUse
    )
}

/// What to look at before starting the stack.
pub(crate) fn warnings(
    model: &Model,
    project: &str,
    limits: &IndexMap<String, Limit>,
    capacity: &Capacity,
    running: bool,
) -> Vec<Warning> {
    let mut found = Vec::new();
    let mut warn =
        |service: Option<&str>, message: String| found.push(Warning::new(service, message));

    for name in limits.keys() {
        if model.service(name).is_none() {
            warn(
                Some(name),
                "has a limit but is not a service of this stack, so the limit is ignored".into(),
            );
        }
    }
    for service in &model.services {
        let name = Some(service.name.as_str());
        if let Some(container) = &service.container_name {
            warn(
                name,
                format!(
                    "has the fixed container name {container}, so it cannot run beside another copy of this stack"
                ),
            );
        }
        // The stack's own containers hold its ports while it runs.
        if !running {
            for (ip, port) in &service.ports {
                if taken(*ip, *port) {
                    warn(
                        name,
                        format!("publishes port {port}, which something else is already using"),
                    );
                }
            }
        }
        for reach in &service.reach {
            warn(name, reach.clone());
        }
    }
    for volume in &model.volumes {
        if volume.external || volume.name != format!("{project}_{}", volume.key) {
            warn(
                None,
                format!(
                    "the volume {} is shared: other stacks that use it see the same data",
                    volume.name
                ),
            );
        }
    }

    let mut cpus = 0.0;
    let mut bytes = 0_u64;
    for service in &model.services {
        let limit = limits.get(&service.name).copied().unwrap_or_default();
        #[allow(clippy::cast_precision_loss)]
        let replicas = service.replicas as f64;
        cpus += limit.cpus.or(service.cpus).unwrap_or(0.0) * replicas;
        bytes = bytes.saturating_add(
            limit
                .memory
                .or(service.memory)
                .map_or(0, Memory::bytes)
                .saturating_mul(service.replicas),
        );
    }
    #[allow(clippy::cast_precision_loss)]
    let host_cpus = capacity.cpus as f64;
    if capacity.cpus > 0 && cpus >= host_cpus {
        warn(
            None,
            format!(
                "the limits add up to {cpus} of {host_cpus} CPUs, which leaves none for the load generator"
            ),
        );
    }
    let room = capacity.memory_available.unwrap_or(capacity.memory_total);
    // Memory the running stack holds is not counted as available.
    if !running && room > 0 && bytes > room {
        warn(
            None,
            format!(
                "the limits add up to {} MB of memory, but only {} MB are available",
                bytes / 1_048_576,
                room / 1_048_576
            ),
        );
    }
    let unlimited: BTreeSet<&str> = model
        .services
        .iter()
        .filter(|s| {
            let limit = limits.get(&s.name).copied().unwrap_or_default();
            limit.cpus.or(s.cpus).is_none() || limit.memory.or(s.memory).is_none()
        })
        .map(|s| s.name.as_str())
        .collect();
    if !unlimited.is_empty() && unlimited.len() < model.services.len() {
        warn(
            None,
            format!(
                "without a CPU or memory limit: {}",
                unlimited.into_iter().collect::<Vec<_>>().join(", ")
            ),
        );
    }
    found
}
