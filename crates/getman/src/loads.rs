//! Load tests kept in the workspace's git-ignored `.getman/loads`, so the
//! Load test view can list past ones and show them again. A report holds
//! figures and one message for each sort of failure, no bodies or headers,
//! as kept runs do.

use std::fs;
use std::path::PathBuf;

use getman_core::Workspace;
use getman_core::load::LoadReport;
use serde::{Deserialize, Serialize};

use crate::report::About;

/// How many tests are kept; older ones are deleted.
pub(crate) const LIMIT: usize = 20;

/// A finished test as kept on disk.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct StoredLoad {
    pub(crate) id: String,
    pub(crate) about: About,
    pub(crate) report: LoadReport,
}

/// A stored test in brief, for lists.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct Listing {
    pub(crate) id: String,
    pub(crate) about: About,
    pub(crate) vus: u32,
    pub(crate) elapsed_s: f64,
    pub(crate) requests: u64,
    pub(crate) rps: f64,
    pub(crate) p95: f64,
    pub(crate) error_rate: f64,
    pub(crate) passed: bool,
}

impl StoredLoad {
    /// Without the response bodies, which are for whoever watched the test:
    /// a file keeps tokens that a body may hold.
    pub(crate) fn without_bodies(mut self) -> Self {
        for failure in &mut self.report.failures {
            failure.body = None;
        }
        self
    }

    fn listing(&self) -> Listing {
        let report = &self.report;
        Listing {
            id: self.id.clone(),
            about: self.about.clone(),
            vus: report.shape.vus,
            elapsed_s: report.elapsed_s,
            requests: report.total.requests,
            rps: report.total.rps,
            p95: report.total.latency.p95,
            error_rate: report.total.error_rate,
            passed: report.passed,
        }
    }
}

fn dir(workspace: &Workspace) -> PathBuf {
    workspace.state_dir().join("loads")
}

/// Ids are made by Getman; anything else could name a file elsewhere.
fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

fn file(workspace: &Workspace, id: &str) -> Result<PathBuf, String> {
    if valid_id(id) {
        Ok(dir(workspace).join(format!("{id}.json")))
    } else {
        Err(format!("{id:?} is not a load test id"))
    }
}

/// Keeps a test, and deletes the oldest beyond the newest [`LIMIT`].
pub(crate) fn save(workspace: &Workspace, load: &StoredLoad) -> Result<(), String> {
    let path = file(workspace, &load.id)?;
    let folder = dir(workspace);
    workspace.ensure_state_dir().map_err(|e| e.to_string())?;
    fs::create_dir_all(&folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    let text = serde_json::to_string(&load.clone().without_bodies()).map_err(|e| e.to_string())?;
    fs::write(&path, text).map_err(|e| format!("{}: {e}", path.display()))?;
    for old in stored(workspace).into_iter().skip(LIMIT) {
        let _ = fs::remove_file(folder.join(format!("{}.json", old.id)));
    }
    Ok(())
}

/// Every kept test, newest first.
fn stored(workspace: &Workspace) -> Vec<StoredLoad> {
    let Ok(entries) = fs::read_dir(dir(workspace)) else {
        return Vec::new();
    };
    let mut loads: Vec<StoredLoad> = entries
        .flatten()
        .filter(|entry| entry.path().extension().is_some_and(|ext| ext == "json"))
        .filter_map(|entry| {
            let text = fs::read_to_string(entry.path()).ok()?;
            let load: StoredLoad = serde_json::from_str(&text).ok()?;
            valid_id(&load.id).then_some(load)
        })
        .collect();
    loads.sort_by(|a, b| {
        b.about
            .started
            .cmp(&a.about.started)
            .then_with(|| b.id.cmp(&a.id))
    });
    loads
}

/// The kept tests, newest first, in brief.
pub(crate) fn list(workspace: &Workspace) -> Vec<Listing> {
    stored(workspace).iter().map(StoredLoad::listing).collect()
}

/// A kept test.
pub(crate) fn read(workspace: &Workspace, id: &str) -> Result<StoredLoad, String> {
    let path = file(workspace, id)?;
    let text = fs::read_to_string(&path).map_err(|_| format!("there is no load test {id}"))?;
    serde_json::from_str(&text).map_err(|e| format!("the load test {id} cannot be read: {e}"))
}

/// Forgets a kept test.
pub(crate) fn delete(workspace: &Workspace, id: &str) -> Result<(), String> {
    let path = file(workspace, id)?;
    match fs::remove_file(&path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bodies_are_not_written_to_disk() {
        let dir = tempfile::tempdir().unwrap();
        let workspace = Workspace::init(dir.path(), "Loads").unwrap();
        let mut load = StoredLoad {
            id: "a".into(),
            ..StoredLoad::default()
        };
        load.report.failures.push(getman_core::load::FailureGroup {
            message: "500 Internal Server Error".into(),
            body: Some("token=hunter2".into()),
            count: 3,
            ..getman_core::load::FailureGroup::default()
        });
        save(&workspace, &load).unwrap();
        let kept = read(&workspace, "a").unwrap();
        assert_eq!(kept.report.failures[0].count, 3);
        assert_eq!(kept.report.failures[0].body, None);
        let text = fs::read_to_string(file(&workspace, "a").unwrap()).unwrap();
        assert!(!text.contains("hunter2"), "{text}");
    }

    #[test]
    fn the_newest_tests_are_kept() {
        let dir = tempfile::tempdir().unwrap();
        let workspace = Workspace::init(dir.path(), "Loads").unwrap();
        for n in 0..LIMIT + 3 {
            let load = StoredLoad {
                id: format!("id-{n:02}"),
                about: About {
                    started: i64::try_from(n).unwrap(),
                    ..About::default()
                },
                ..StoredLoad::default()
            };
            save(&workspace, &load).unwrap();
        }
        let kept = list(&workspace);
        assert_eq!(kept.len(), LIMIT);
        assert_eq!(kept[0].id, "id-22");
        assert!(read(&workspace, "id-00").is_err());
        assert!(read(&workspace, "id-22").is_ok());
        assert!(read(&workspace, "../x").is_err());
        delete(&workspace, "id-22").unwrap();
        delete(&workspace, "id-22").unwrap();
        assert_eq!(list(&workspace).len(), LIMIT - 1);
    }
}
