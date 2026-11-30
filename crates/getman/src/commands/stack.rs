//! `getman stack`: run the repository's compose file with Podman, within
//! limits set for this machine.

use std::io::{BufRead as _, IsTerminal as _, Write as _};
use std::process::ExitCode;

use getman_core::Workspace;
use getman_core::stack::{Container, Inspection, Memory, ServiceInfo, Stack, StackConfig};

use super::Outcome;
use crate::cli::{StackArgs, StackCommand, StackUpArgs};
use crate::stack_trust;
use crate::style::{self, BOLD, CYAN, DIM, GREEN, RED, YELLOW, paint};
use crate::workspaces;

pub(crate) async fn stack(args: StackArgs) -> Outcome {
    let workspace = workspaces::find(args.workspace.workspace.as_deref())?;
    let stack = Stack::new(workspace);
    let config = stack.config().map_err(|e| e.to_string())?;
    match args.command {
        StackCommand::Status => {
            let inspection = stack.inspect(&config).await.map_err(|e| e.to_string())?;
            print_status(&inspection);
        }
        StackCommand::Limit(args) => {
            let mut config = config;
            for change in &args.changes {
                config.apply(change);
            }
            if let Some(ready) = args.ready {
                config.ready = ready;
            }
            let inspection = stack.inspect(&config).await.map_err(|e| e.to_string())?;
            known_services(
                &inspection,
                args.changes.iter().filter(|c| c.limit.is_some()),
            )?;
            stack.save_config(&config).map_err(|e| e.to_string())?;
            print_status(&inspection);
        }
        StackCommand::Up(args) => {
            up(&stack, config, args).await?;
            style::note("The stack runs until `getman stack down`.");
        }
        StackCommand::Down { volumes } => {
            stack
                .down(&config, volumes, &mut progress)
                .await
                .map_err(|e| e.to_string())?;
            style::note(if volumes {
                "The stack is stopped and its volumes are removed."
            } else {
                "The stack is stopped. Its volumes are kept; --volumes removes them."
            });
        }
        StackCommand::Logs { service, tail } => {
            let logs = stack
                .logs(&config, service.as_deref(), tail)
                .await
                .map_err(|e| e.to_string())?;
            print!("{logs}");
        }
    }
    Ok(ExitCode::SUCCESS)
}

/// The stack for the length of one load test.
pub(super) struct Session {
    pub(super) stack: Stack,
    config: StackConfig,
    /// Whether it was started here, and so is stopped here.
    started: bool,
}

impl Session {
    /// Starts the workspace's stack, unless it is already running, in which
    /// case it is used as it is.
    pub(super) async fn open(workspace: &Workspace, yes: bool) -> Result<Self, String> {
        let stack = Stack::new(workspace.clone());
        let config = stack.config().map_err(|e| e.to_string())?;
        let running = stack
            .containers()
            .await
            .map_err(|e| e.to_string())?
            .iter()
            .any(|c| c.state == "running");
        if running {
            style::note("The stack is already running; it is tested as it is and left running.");
        } else {
            let args = StackUpArgs {
                limits: Vec::new(),
                yes,
            };
            up(&stack, config.clone(), args).await?;
        }
        Ok(Self {
            stack,
            config,
            started: !running,
        })
    }

    /// Stops the stack if this session started it.
    pub(super) async fn close(self) -> Result<(), String> {
        if self.started {
            self.stack
                .down(&self.config, false, &mut progress)
                .await
                .map_err(|e| e.to_string())?;
        }
        Ok(())
    }
}

async fn up(stack: &Stack, mut config: StackConfig, args: StackUpArgs) -> Result<(), String> {
    // Limits given here are for this start only.
    for change in &args.limits {
        config.apply(change);
    }
    let inspection = stack.inspect(&config).await.map_err(|e| e.to_string())?;
    known_services(&inspection, args.limits.iter())?;
    let approved = stack_trust::trusted(&inspection.project, &inspection.fingerprint);
    if approved {
        print_warnings(&inspection);
    } else {
        print_status(&inspection);
        if !args.yes && !confirm("Start this stack?")? {
            return Err("the stack was not started".into());
        }
        if let Err(e) = stack_trust::trust(&inspection.project, &inspection.fingerprint) {
            style::warn(&e);
        }
    }
    stack
        .up(&config, &inspection.fingerprint, &mut progress)
        .await
        .map_err(|e| e.to_string())?;
    let now = stack.inspect(&config).await.map_err(|e| e.to_string())?;
    anstream::println!();
    print_services(&now);
    Ok(())
}

/// Asks a yes or no question on the terminal.
fn confirm(question: &str) -> Result<bool, String> {
    if !std::io::stdin().is_terminal() {
        return Err(
            "this stack has not been approved on this machine; review it with `getman stack status`, then start it with --yes"
                .into(),
        );
    }
    anstream::eprint!("{} [y/N] ", paint(BOLD, question));
    std::io::stderr().flush().map_err(|e| e.to_string())?;
    let mut answer = String::new();
    std::io::stdin()
        .lock()
        .read_line(&mut answer)
        .map_err(|e| e.to_string())?;
    Ok(matches!(
        answer.trim().to_ascii_lowercase().as_str(),
        "y" | "yes"
    ))
}

/// Refuses a limit for a service the stack does not have: a misspelled
/// name would leave the real one without its limit.
fn known_services<'a>(
    inspection: &Inspection,
    changes: impl Iterator<Item = &'a getman_core::stack::LimitChange>,
) -> Result<(), String> {
    let names: Vec<&str> = inspection
        .services
        .iter()
        .map(|s| s.name.as_str())
        .collect();
    for change in changes {
        if !names.contains(&change.service.as_str()) {
            return Err(format!(
                "{} is not a service of this stack; it has {}",
                change.service,
                names.join(", ")
            ));
        }
    }
    Ok(())
}

fn progress(line: &str) {
    anstream::println!("{}", paint(DIM, line));
}

#[allow(clippy::cast_precision_loss)]
fn gigabytes(bytes: u64) -> String {
    format!("{:.1} GB", bytes as f64 / f64::from(1 << 30))
}

fn print_status(inspection: &Inspection) {
    anstream::println!(
        "{} {}",
        paint(CYAN.bold(), "getman stack"),
        paint(BOLD, &inspection.project)
    );
    let capacity = inspection.capacity;
    let mut about = inspection.files.join(", ");
    if capacity.cpus > 0 {
        about.push_str(&format!(
            " · {} CPUs, {} memory",
            capacity.cpus,
            gigabytes(capacity.memory_total)
        ));
        if let Some(free) = capacity.memory_available {
            about.push_str(&format!(" ({} free)", gigabytes(free)));
        }
    }
    style::note(&about);
    anstream::println!();
    print_services(inspection);
    print_warnings(inspection);
}

/// A limit as the table shows it: Getman's, else the compose file's.
fn shown(set: Option<String>, from_file: Option<String>) -> String {
    match (set, from_file) {
        (Some(set), _) => set,
        (None, Some(file)) => format!("{file}*"),
        (None, None) => "-".into(),
    }
}

/// Whether the running containers hold other limits than the settings ask.
fn outdated(service: &ServiceInfo, containers: &[&Container]) -> bool {
    let cpus = service.limit.cpus.or(service.cpus);
    let memory = service.limit.memory.or(service.memory);
    containers.iter().any(|c| {
        let cpus_differ = match (cpus, c.cpus) {
            (Some(want), Some(have)) => (want - have).abs() > 0.001,
            (want, have) => want.is_some() != have.is_some(),
        };
        cpus_differ || memory != c.memory
    })
}

fn state(containers: &[&Container]) -> (anstyle::Style, String) {
    let Some(first) = containers.first() else {
        return (DIM, "not running".into());
    };
    if containers.iter().any(|c| c.oom_killed) {
        return (RED, "killed: out of memory".into());
    }
    let running = containers.iter().filter(|c| c.state == "running").count();
    let mut text = if first.state == "running" || running > 0 {
        "running".to_owned()
    } else if first.exit_code != 0 {
        format!("{} ({})", first.state, first.exit_code)
    } else {
        first.state.clone()
    };
    if let Some(health) = &first.health {
        text.push_str(&format!(", {health}"));
    }
    if containers.len() > 1 {
        text.push_str(&format!(" ({running} of {})", containers.len()));
    }
    let style = if running < containers.len() {
        RED
    } else if first.health.as_deref().is_some_and(|h| h != "healthy") {
        YELLOW
    } else {
        GREEN
    };
    (style, text)
}

fn print_services(inspection: &Inspection) {
    let width = inspection
        .services
        .iter()
        .map(|s| s.name.chars().count())
        .chain(["Service".len()])
        .max()
        .unwrap_or_default();
    anstream::println!(
        "  {}",
        paint(
            DIM,
            &format!(
                "{:<width$}  {:>6}  {:>8}  State",
                "Service", "CPUs", "Memory"
            )
        )
    );
    let mut from_file = false;
    for service in &inspection.services {
        let containers: Vec<&Container> = inspection
            .containers
            .iter()
            .filter(|c| c.service == service.name)
            .collect();
        let cpus = shown(
            service.limit.cpus.map(|c| c.to_string()),
            service.cpus.map(|c| c.to_string()),
        );
        let memory = shown(
            service.limit.memory.as_ref().map(Memory::to_string),
            service.memory.as_ref().map(Memory::to_string),
        );
        from_file |= cpus.ends_with('*') || memory.ends_with('*');
        let (style, mut text) = state(&containers);
        if outdated(service, &containers) {
            text.push_str(" · limits change at the next `stack up`");
        }
        anstream::println!(
            "  {:<width$}  {cpus:>6}  {memory:>8}  {}",
            service.name,
            paint(style, &text)
        );
    }
    if from_file {
        style::note("  * from the compose file");
    }
}

fn print_warnings(inspection: &Inspection) {
    for warning in &inspection.warnings {
        match &warning.service {
            Some(service) => style::warn(&format!("{service} {}", warning.message)),
            None => style::warn(&warning.message),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use getman_core::stack::Limit;

    #[test]
    fn containers_that_differ_from_the_settings_are_outdated() {
        let service = ServiceInfo {
            name: "api".into(),
            image: None,
            build: false,
            replicas: 1,
            cpus: Some(2.0),
            memory: None,
            limit: Limit {
                cpus: Some(0.5),
                memory: None,
            },
            ports: Vec::new(),
        };
        let mut container = Container {
            id: String::new(),
            name: String::new(),
            service: "api".into(),
            state: "running".into(),
            health: None,
            exit_code: 0,
            oom_killed: false,
            cpus: Some(0.5),
            memory: None,
            cgroup: String::new(),
        };
        assert!(!outdated(&service, &[&container]));
        container.cpus = Some(2.0);
        assert!(outdated(&service, &[&container]));
        container.cpus = Some(0.5);
        container.memory = Some(Memory::from_bytes(1 << 30));
        assert!(outdated(&service, &[&container]));
        assert!(!outdated(&service, &[]));
    }
}
