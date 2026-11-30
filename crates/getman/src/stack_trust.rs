//! Which stacks you have approved to start.
//!
//! Starting a compose file can run anything on this machine, so Getman asks
//! once for each version of a stack. The answers are kept in your
//! configuration directory: a file in the workspace could be committed to
//! the repository by whoever wants the question skipped.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

fn path() -> Option<PathBuf> {
    dirs::config_dir().map(|dir| dir.join("getman").join("trusted-stacks.json"))
}

fn read(path: &Path) -> BTreeMap<String, String> {
    fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

fn trusted_in(path: &Path, project: &str, fingerprint: &str) -> bool {
    read(path).get(project).is_some_and(|f| f == fingerprint)
}

fn trust_in(path: &Path, project: &str, fingerprint: &str) -> Result<(), String> {
    let mut all = read(path);
    all.insert(project.to_owned(), fingerprint.to_owned());
    let failed = |e: std::io::Error| format!("{}: {e}", path.display());
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(failed)?;
    }
    let text = serde_json::to_string_pretty(&all).map_err(|e| e.to_string())?;
    fs::write(path, text).map_err(failed)
}

/// Whether this version of the stack was approved before.
pub(crate) fn trusted(project: &str, fingerprint: &str) -> bool {
    path().is_some_and(|path| trusted_in(&path, project, fingerprint))
}

/// Remembers that this version of the stack was approved.
pub(crate) fn trust(project: &str, fingerprint: &str) -> Result<(), String> {
    let path = path().ok_or("there is no configuration directory to remember the approval in")?;
    trust_in(&path, project, fingerprint)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn approval_is_for_one_version_of_one_stack() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("getman/trusted.json");
        assert!(!trusted_in(&file, "a", "1"));
        trust_in(&file, "a", "1").unwrap();
        trust_in(&file, "b", "2").unwrap();
        assert!(trusted_in(&file, "a", "1"));
        assert!(trusted_in(&file, "b", "2"));
        assert!(!trusted_in(&file, "a", "2"));
        trust_in(&file, "a", "3").unwrap();
        assert!(!trusted_in(&file, "a", "1"));
        // A damaged file approves nothing.
        fs::write(&file, "{").unwrap();
        assert!(!trusted_in(&file, "a", "3"));
    }
}
