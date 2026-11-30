//! Running Podman. Arguments are passed as a list, never through a shell.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::process::Stdio;

use tokio::io::{AsyncBufReadExt as _, AsyncRead, BufReader};
use tokio::process::Command;
use tokio::sync::mpsc;

use crate::error::{Error, Result};

/// How many closing lines of a failed command its error repeats.
const TAIL: usize = 12;

/// The container engine.
#[derive(Debug, Clone)]
pub struct Engine {
    program: PathBuf,
}

impl Default for Engine {
    fn default() -> Self {
        Self::new("podman")
    }
}

impl Engine {
    /// The engine started as `program`.
    pub fn new(program: impl Into<PathBuf>) -> Self {
        Self {
            program: program.into(),
        }
    }

    fn command(&self, args: &[OsString], dir: &Path) -> Command {
        let mut command = Command::new(&self.program);
        command
            .args(args)
            .current_dir(dir)
            // Podman announces on every call which compose provider it
            // hands over to.
            .env("PODMAN_COMPOSE_WARNING_LOGS", "false")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        command
    }

    fn start_error(&self, error: &std::io::Error) -> Error {
        if error.kind() == std::io::ErrorKind::NotFound {
            Error::Invalid(format!(
                "{} was not found; install Podman to use stacks",
                self.program.display()
            ))
        } else {
            Error::Invalid(format!("{}: {error}", self.program.display()))
        }
    }

    /// Runs a command and returns what it printed on standard output.
    pub(crate) async fn output<S: AsRef<OsStr>>(&self, args: &[S], dir: &Path) -> Result<String> {
        let args = owned(args);
        let done = self
            .command(&args, dir)
            .output()
            .await
            .map_err(|e| self.start_error(&e))?;
        if done.status.success() {
            return Ok(String::from_utf8_lossy(&done.stdout).into_owned());
        }
        let said = String::from_utf8_lossy(&done.stderr);
        let said: Vec<&str> = said.lines().filter(|l| !l.trim().is_empty()).collect();
        Err(failure(&args, &said[said.len().saturating_sub(TAIL)..]))
    }

    /// Runs a command, handing over each line it prints as it prints it.
    pub(crate) async fn stream<S: AsRef<OsStr>>(
        &self,
        args: &[S],
        dir: &Path,
        on_line: &mut (dyn FnMut(&str) + Send),
    ) -> Result<()> {
        let args = owned(args);
        let mut child = self
            .command(&args, dir)
            .spawn()
            .map_err(|e| self.start_error(&e))?;
        let (sender, mut lines) = mpsc::unbounded_channel();
        if let Some(out) = child.stdout.take() {
            tokio::spawn(forward(out, sender.clone()));
        }
        if let Some(err) = child.stderr.take() {
            tokio::spawn(forward(err, sender.clone()));
        }
        drop(sender);
        let mut tail: Vec<String> = Vec::new();
        while let Some(line) = lines.recv().await {
            on_line(&line);
            if !line.trim().is_empty() {
                if tail.len() == TAIL {
                    tail.remove(0);
                }
                tail.push(line);
            }
        }
        let status = child.wait().await.map_err(|e| self.start_error(&e))?;
        if status.success() {
            Ok(())
        } else {
            let tail: Vec<&str> = tail.iter().map(String::as_str).collect();
            Err(failure(&args, &tail))
        }
    }
}

async fn forward(from: impl AsyncRead + Unpin, to: mpsc::UnboundedSender<String>) {
    let mut reader = BufReader::new(from);
    let mut line = Vec::new();
    // Read as bytes: container logs need not be UTF-8.
    while matches!(reader.read_until(b'\n', &mut line).await, Ok(n) if n > 0) {
        let text = String::from_utf8_lossy(&line);
        if to.send(text.trim_end().to_owned()).is_err() {
            break;
        }
        line.clear();
    }
}

fn owned<S: AsRef<OsStr>>(args: &[S]) -> Vec<OsString> {
    args.iter().map(|a| a.as_ref().to_owned()).collect()
}

/// The error of a command that ran and failed.
fn failure(args: &[OsString], said: &[&str]) -> Error {
    // Name the subcommand, not the long list of files and flags.
    let what = args
        .iter()
        .filter_map(|a| a.to_str())
        .find(|a| ["config", "up", "down", "logs", "ps", "inspect", "info"].contains(a))
        .unwrap_or("command");
    let said = if said.is_empty() {
        "it printed nothing".to_owned()
    } else {
        said.join("\n")
    };
    Error::Invalid(format!("podman {what} failed:\n{said}"))
}
