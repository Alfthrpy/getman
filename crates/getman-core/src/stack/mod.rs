//! A workspace's stack: the containers of its compose files, run by Podman
//! with the CPU and memory limits chosen for this machine.
//!
//! The repository's compose files are only read. Limits go in an override
//! file Getman writes in its state directory and passes to compose after
//! them. The stack is a compose project of its own, so starting and
//! stopping it leaves other copies of the same services alone.
//!
//! A compose file can reach well beyond its containers, so starting one
//! takes the fingerprint [`Inspection`] reported: whoever calls [`Stack::up`]
//! has been shown what they are about to start.

mod compose;
mod config;
mod engine;
mod stats;
#[cfg(test)]
mod tests;

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::Serialize;
use serde_json::Value;
use sha2::{Digest as _, Sha256};

use crate::error::{Error, Result};
use crate::workspace::Workspace;

pub use config::{CONFIG_FILE, LIMITS_FILE, Limit, LimitChange, Memory, StackConfig};
pub use engine::Engine;
pub use stats::Watch;

/// How long compose waits for services to be running and healthy.
const WAIT_SECONDS: &str = "120";

/// How long the `ready` address has to answer after that.
const READY_TIMEOUT: Duration = Duration::from_secs(60);

/// The label compose puts on the containers of a project.
const PROJECT_LABEL: &str = "com.docker.compose.project";
const SERVICE_LABEL: &str = "com.docker.compose.service";

/// Something to look at before starting.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Warning {
    /// The service it is about; `None` for the stack as a whole.
    pub service: Option<String>,
    /// What it is, as a phrase that follows the service's name.
    pub message: String,
}

impl Warning {
    fn new(service: Option<&str>, message: String) -> Self {
        Self {
            service: service.map(str::to_owned),
            message,
        }
    }
}

/// What this machine has to share out.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct Capacity {
    /// CPUs Podman can use; 0 if unknown.
    pub cpus: usize,
    /// Memory in bytes; 0 if unknown.
    pub memory_total: u64,
    /// Memory free for new containers, where the system says.
    pub memory_available: Option<u64>,
}

/// A service of the stack.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ServiceInfo {
    /// Its name in the compose file.
    pub name: String,
    /// The image it runs, if the file names one.
    pub image: Option<String>,
    /// Whether the image is built from the repository.
    pub build: bool,
    /// Containers it starts.
    pub replicas: u64,
    /// The CPU limit of the compose files.
    pub cpus: Option<f64>,
    /// The memory limit of the compose files.
    pub memory: Option<Memory>,
    /// The limit set in Getman, which wins.
    pub limit: Limit,
    /// TCP ports published on this machine.
    pub ports: Vec<u16>,
}

/// A container of the stack.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Container {
    /// Podman's id.
    pub id: String,
    /// The container's name.
    pub name: String,
    /// The service it belongs to.
    pub service: String,
    /// `running`, `exited` and so on.
    pub state: String,
    /// `healthy`, `starting` or `unhealthy`, for a container with a
    /// health check.
    pub health: Option<String>,
    /// The exit code, once it has stopped.
    pub exit_code: i64,
    /// Whether it was killed for running out of memory.
    pub oom_killed: bool,
    /// The CPU limit in force.
    pub cpus: Option<f64>,
    /// The memory limit in force.
    pub memory: Option<Memory>,
    /// Its control group, where its usage is read.
    #[serde(skip)]
    pub cgroup: String,
}

/// What a stack would start, and what is running of it.
#[derive(Debug, Clone, Serialize)]
pub struct Inspection {
    /// The compose project the stack runs as.
    pub project: String,
    /// The compose files, as paths from the repository's root.
    pub files: Vec<String>,
    /// The services, by name.
    pub services: Vec<ServiceInfo>,
    /// What to look at before starting.
    pub warnings: Vec<Warning>,
    /// What the machine has.
    pub capacity: Capacity,
    /// The stack's containers.
    pub containers: Vec<Container>,
    /// Changes when what the compose files describe changes. Limits set in
    /// Getman do not change it.
    pub fingerprint: String,
}

/// Why stacks cannot work here at all, if they cannot.
pub fn unsupported() -> Option<&'static str> {
    if cfg!(any(target_os = "android", target_os = "ios")) {
        Some("stacks need Podman, which phones do not have")
    } else if Path::new("/.flatpak-info").exists() {
        Some(
            "the Flatpak build cannot reach Podman from its sandbox; use another build of Getman for stacks",
        )
    } else {
        None
    }
}

/// The compose project of the workspace at `root`: readable, and different
/// for two workspaces in directories of the same name.
fn project_name(root: &Path) -> String {
    let slug: String = root
        .file_name()
        .map(|n| n.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .take(30)
        .collect();
    let slug = slug.trim_matches('-');
    let digest = hex::encode(Sha256::digest(root.as_os_str().as_encoded_bytes()));
    let hash = &digest[..8];
    if slug.is_empty() {
        format!("getman-{hash}")
    } else {
        format!("getman-{slug}-{hash}")
    }
}

/// Refuses a `ready` address that is not on this machine.
fn ready_url(text: &str) -> Result<url::Url> {
    let invalid = || {
        Error::Invalid(format!(
            "ready: {text:?} should be an http address on this machine, such as http://localhost:8080/health"
        ))
    };
    let url = url::Url::parse(text).map_err(|_| invalid())?;
    let local = match url.host() {
        Some(url::Host::Domain(name)) => name.eq_ignore_ascii_case("localhost"),
        Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
        Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
        None => false,
    };
    if local && matches!(url.scheme(), "http" | "https") {
        Ok(url)
    } else {
        Err(invalid())
    }
}

/// Everything one look at the stack learns.
struct Look {
    inspection: Inspection,
    model: compose::Model,
    files: Vec<PathBuf>,
}

/// The stack of a workspace.
#[derive(Debug, Clone)]
pub struct Stack {
    workspace: Workspace,
    engine: Engine,
    project: String,
}

impl Stack {
    /// The stack of `workspace`, run with `podman`.
    pub fn new(workspace: Workspace) -> Self {
        let root = workspace
            .root()
            .canonicalize()
            .unwrap_or_else(|_| workspace.root().to_path_buf());
        Self {
            project: project_name(&root),
            workspace,
            engine: Engine::default(),
        }
    }

    /// The same stack run with another program.
    #[must_use]
    pub fn with_engine(mut self, engine: Engine) -> Self {
        self.engine = engine;
        self
    }

    /// The compose project the stack runs as.
    pub fn project(&self) -> &str {
        &self.project
    }

    fn config_path(&self) -> PathBuf {
        self.workspace.state_dir().join(CONFIG_FILE)
    }

    /// The saved settings; the defaults if none are saved.
    pub fn config(&self) -> Result<StackConfig> {
        let path = self.config_path();
        let text = match fs::read_to_string(&path) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(e) => return Err(Error::io(path, e)),
        };
        if text.trim().is_empty() {
            return Ok(StackConfig::default());
        }
        let config: StackConfig =
            serde_yaml_ng::from_str(&text).map_err(|source| Error::Yaml { path, source })?;
        config.check()?;
        Ok(config)
    }

    /// Saves the settings.
    pub fn save_config(&self, config: &StackConfig) -> Result<()> {
        config.check()?;
        self.workspace.ensure_state_dir()?;
        crate::workspace::write_yaml(&self.config_path(), config)
    }

    /// Fails with the reason if stacks cannot run here.
    pub async fn check(&self) -> Result<()> {
        if let Some(reason) = unsupported() {
            return Err(Error::Invalid(reason.into()));
        }
        let version = self
            .engine
            .output(&["compose", "version"], self.workspace.root())
            .await?;
        if version.contains("Docker Compose") {
            Ok(())
        } else {
            Err(Error::Invalid(format!(
                "stacks need `podman compose` to use Docker Compose as its provider; it reports {:?}",
                version.lines().next().unwrap_or_default()
            )))
        }
    }

    fn compose_args(&self, files: &[PathBuf]) -> Vec<OsString> {
        let mut args: Vec<OsString> = ["compose", "--project-name", &self.project]
            .iter()
            .map(OsString::from)
            .collect();
        for file in files {
            args.push("--file".into());
            args.push(file.into());
        }
        args
    }

    async fn capacity(&self) -> Capacity {
        let info = self
            .engine
            .output(&["info", "--format", "json"], self.workspace.root())
            .await
            .ok()
            .and_then(|text| serde_json::from_str::<Value>(&text).ok())
            .unwrap_or_default();
        Capacity {
            cpus: info["host"]["cpus"]
                .as_u64()
                .and_then(|n| usize::try_from(n).ok())
                .unwrap_or_default(),
            memory_total: info["host"]["memTotal"].as_u64().unwrap_or_default(),
            memory_available: memory_available(),
        }
    }

    /// The stack's containers, running or not.
    pub async fn containers(&self) -> Result<Vec<Container>> {
        let filter = format!("label={PROJECT_LABEL}={}", self.project);
        let root = self.workspace.root();
        let ids = self
            .engine
            .output(
                &["ps", "--all", "--quiet", "--no-trunc", "--filter", &filter],
                root,
            )
            .await?;
        let ids: Vec<&str> = ids.split_whitespace().collect();
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let mut args = vec!["inspect", "--type", "container"];
        args.extend(ids);
        let text = self.engine.output(&args, root).await?;
        parse_containers(&text)
    }

    async fn look(&self, config: &StackConfig) -> Result<Look> {
        config.check()?;
        self.check().await?;
        if !config.ready.is_empty() {
            ready_url(&config.ready)?;
        }
        let root = self.workspace.root();
        let files = config::compose_files(root, config)?;
        let mut args = self.compose_args(&files);
        args.extend(["config", "--format", "json"].map(OsString::from));
        let described = self.engine.output(&args, root).await?;
        let model = compose::Model::parse(&described)?;
        let containers = self.containers().await?;
        let capacity = self.capacity().await;
        let running = containers.iter().any(|c| c.state == "running");

        let mut digest = Sha256::new();
        digest.update(described.as_bytes());
        digest.update([0]);
        digest.update(config.ready.as_bytes());

        let boundary = config::boundary(&root.canonicalize().map_err(|e| Error::io(root, e))?);
        let inspection = Inspection {
            project: self.project.clone(),
            files: files
                .iter()
                .map(|f| f.strip_prefix(&boundary).unwrap_or(f).display().to_string())
                .collect(),
            services: model
                .services
                .iter()
                .map(|s| ServiceInfo {
                    name: s.name.clone(),
                    image: s.image.clone(),
                    build: s.build,
                    replicas: s.replicas,
                    cpus: s.cpus,
                    memory: s.memory,
                    limit: config.services.get(&s.name).copied().unwrap_or_default(),
                    ports: s.ports.iter().map(|(_, port)| *port).collect(),
                })
                .collect(),
            warnings: compose::warnings(
                &model,
                &self.project,
                &config.services,
                &capacity,
                running,
            ),
            capacity,
            containers,
            fingerprint: hex::encode(digest.finalize()),
        };
        Ok(Look {
            inspection,
            model,
            files,
        })
    }

    /// What the stack would start with these settings, and what runs now.
    /// Starts nothing.
    pub async fn inspect(&self, config: &StackConfig) -> Result<Inspection> {
        Ok(self.look(config).await?.inspection)
    }

    /// Starts the stack, or brings a running one in line with the settings,
    /// and waits until its services are up. `fingerprint` is the one of
    /// the inspection that was approved; the stack does not start if the
    /// compose files describe something else by now.
    pub async fn up(
        &self,
        config: &StackConfig,
        fingerprint: &str,
        on_line: &mut (dyn FnMut(&str) + Send),
    ) -> Result<()> {
        let Look {
            inspection,
            model,
            mut files,
        } = self.look(config).await?;
        if inspection.fingerprint != fingerprint {
            return Err(Error::Invalid(
                "the compose files changed since the stack was reviewed; look at it again before starting"
                    .into(),
            ));
        }
        let limits = self.workspace.state_dir().join(LIMITS_FILE);
        if let Some(text) = compose::override_yaml(&model, &config.services)? {
            self.workspace.ensure_state_dir()?;
            fs::write(&limits, text).map_err(|e| Error::io(&limits, e))?;
            files.push(limits.canonicalize().map_err(|e| Error::io(&limits, e))?);
        } else if limits.exists() {
            fs::remove_file(&limits).map_err(|e| Error::io(&limits, e))?;
        }
        let mut args = self.compose_args(&files);
        args.extend(
            ["up", "--detach", "--wait", "--wait-timeout", WAIT_SECONDS].map(OsString::from),
        );
        self.engine
            .stream(&args, self.workspace.root(), on_line)
            .await?;
        if !config.ready.is_empty() {
            on_line(&format!("Waiting for {}", config.ready));
            wait_for(&ready_url(&config.ready)?, READY_TIMEOUT).await?;
        }
        Ok(())
    }

    /// Stops the stack and removes its containers and networks. Volumes are
    /// kept unless `volumes` is set.
    pub async fn down(
        &self,
        config: &StackConfig,
        volumes: bool,
        on_line: &mut (dyn FnMut(&str) + Send),
    ) -> Result<()> {
        self.check().await?;
        // Compose finds a project's containers by their labels, so a stack
        // whose files have since gone can still be stopped.
        let files = config::compose_files(self.workspace.root(), config).unwrap_or_default();
        let mut args = self.compose_args(&files);
        args.extend(["down", "--remove-orphans"].map(OsString::from));
        if volumes {
            args.push("--volumes".into());
        }
        self.engine
            .stream(&args, self.workspace.root(), on_line)
            .await
    }

    /// The last `tail` lines each service logged, or one service.
    pub async fn logs(
        &self,
        config: &StackConfig,
        service: Option<&str>,
        tail: usize,
    ) -> Result<String> {
        self.check().await?;
        let files = config::compose_files(self.workspace.root(), config).unwrap_or_default();
        let mut args = self.compose_args(&files);
        args.extend(["logs", "--no-color", "--tail"].map(OsString::from));
        args.push(tail.to_string().into());
        if let Some(service) = service {
            if service.starts_with('-') {
                return Err(Error::Invalid(format!("{service:?} is not a service")));
            }
            args.push(service.into());
        }
        self.engine.output(&args, self.workspace.root()).await
    }
}

/// Reads the output of `podman inspect` for containers.
fn parse_containers(text: &str) -> Result<Vec<Container>> {
    let found: Vec<Value> = serde_json::from_str(text).map_err(|e| {
        Error::Invalid(format!(
            "podman described the containers in a way Getman cannot read: {e}"
        ))
    })?;
    let string = |value: &Value| value.as_str().unwrap_or_default().to_owned();
    let mut containers: Vec<Container> = found
        .iter()
        .map(|c| {
            let state = &c["State"];
            let health = state["Health"]["Status"]
                .as_str()
                .or_else(|| state["Healthcheck"]["Status"].as_str())
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            #[allow(clippy::cast_precision_loss)]
            let cpus = c["HostConfig"]["NanoCpus"]
                .as_u64()
                .filter(|n| *n > 0)
                .map(|n| n as f64 / 1e9);
            Container {
                id: string(&c["Id"]),
                name: string(&c["Name"]).trim_start_matches('/').to_owned(),
                service: string(&c["Config"]["Labels"][SERVICE_LABEL]),
                state: string(&state["Status"]),
                health,
                exit_code: state["ExitCode"].as_i64().unwrap_or_default(),
                oom_killed: state["OOMKilled"].as_bool().unwrap_or(false),
                cpus,
                memory: c["HostConfig"]["Memory"]
                    .as_u64()
                    .filter(|n| *n > 0)
                    .map(Memory::from_bytes),
                cgroup: string(&state["CgroupPath"]),
            }
        })
        .collect();
    containers.sort_by(|a, b| (&a.service, &a.name).cmp(&(&b.service, &b.name)));
    Ok(containers)
}

/// The memory the system could give to new programs, on Linux.
fn memory_available() -> Option<u64> {
    let text = fs::read_to_string("/proc/meminfo").ok()?;
    let line = text.lines().find_map(|l| l.strip_prefix("MemAvailable:"))?;
    let kib: u64 = line.split_whitespace().next()?.parse().ok()?;
    Some(kib * 1024)
}

/// Asks `url` until it answers with success or a redirect.
async fn wait_for(url: &url::Url, timeout: Duration) -> Result<()> {
    // Making Getman's client first installs the TLS provider reqwest needs.
    drop(crate::http::HttpClient::new());
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(5))
        .build()
        .map_err(|e| Error::Http(e.to_string()))?;
    let deadline = Instant::now() + timeout;
    loop {
        let said = match client.get(url.clone()).send().await {
            Ok(response) => {
                let status = response.status();
                if status.is_success() || status.is_redirection() {
                    return Ok(());
                }
                format!("it answers {status}")
            }
            Err(_) => "nothing answers".to_owned(),
        };
        if Instant::now() >= deadline {
            return Err(Error::Invalid(format!(
                "the stack started, but {url} was not ready after {} seconds: {said}",
                timeout.as_secs()
            )));
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
}
