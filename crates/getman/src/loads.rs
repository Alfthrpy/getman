//! Load tests kept in the workspace's git-ignored `.getman/loads`, so the
//! Load test view can list past ones and show them again. A report holds
//! figures and one message for each sort of failure, no bodies or headers,
//! as kept runs do.

use std::fs;
use std::path::PathBuf;

use getman_core::Workspace;
use getman_core::load::{LoadReport, ThresholdResult};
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
    /// A name the person gave it, such as `before the cache`.
    pub(crate) label: String,
    /// The test others of the same requests are compared with; it is never
    /// deleted to make room.
    pub(crate) baseline: bool,
}

/// The longest a label may be.
const LABEL_LIMIT: usize = 80;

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
    pub(crate) label: String,
    pub(crate) baseline: bool,
    pub(crate) duration_s: Option<f64>,
    pub(crate) ramp_up_s: f64,
    pub(crate) rate: Option<f64>,
    /// How many stages the users went through; 0 for a steady test.
    pub(crate) stages: usize,
    /// Why it ended early, if it did.
    pub(crate) stopped: Option<String>,
    /// The thresholds it missed.
    pub(crate) misses: Vec<ThresholdResult>,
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
            label: self.label.clone(),
            baseline: self.baseline,
            duration_s: report.shape.duration_s,
            ramp_up_s: report.shape.ramp_up_s,
            rate: report.shape.rate,
            stages: report.shape.stages.len(),
            stopped: report.stopped.clone(),
            misses: report
                .thresholds
                .iter()
                .filter(|t| !t.passed)
                .cloned()
                .collect(),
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

fn write(workspace: &Workspace, load: &StoredLoad) -> Result<(), String> {
    let path = file(workspace, &load.id)?;
    let folder = dir(workspace);
    workspace.ensure_state_dir().map_err(|e| e.to_string())?;
    fs::create_dir_all(&folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    let text = serde_json::to_string(&load.clone().without_bodies()).map_err(|e| e.to_string())?;
    fs::write(&path, text).map_err(|e| format!("{}: {e}", path.display()))
}

/// Keeps a test, and deletes the oldest beyond the newest [`LIMIT`]. A
/// baseline is not counted and not deleted.
pub(crate) fn save(workspace: &Workspace, load: &StoredLoad) -> Result<(), String> {
    write(workspace, load)?;
    let folder = dir(workspace);
    let mut kept = 0;
    for old in stored(workspace) {
        if old.baseline {
            continue;
        }
        kept += 1;
        if kept > LIMIT {
            let _ = fs::remove_file(folder.join(format!("{}.json", old.id)));
        }
    }
    Ok(())
}

/// Names a kept test, or takes its name away with an empty label.
pub(crate) fn set_label(workspace: &Workspace, id: &str, label: &str) -> Result<(), String> {
    let mut load = read(workspace, id)?;
    load.label = label.trim().chars().take(LABEL_LIMIT).collect();
    write(workspace, &load)
}

/// Makes a kept test the one others of the same requests and environment
/// are compared with, or stops it being so. There is one for each.
pub(crate) fn set_baseline(workspace: &Workspace, id: &str, on: bool) -> Result<(), String> {
    let mut load = read(workspace, id)?;
    if on {
        for mut other in stored(workspace) {
            if other.baseline
                && other.id != load.id
                && other.about.targets == load.about.targets
                && other.about.environment == load.about.environment
            {
                other.baseline = false;
                write(workspace, &other)?;
            }
        }
    }
    load.baseline = on;
    write(workspace, &load)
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

    fn stored_test(id: &str, targets: &[&str], started: i64) -> StoredLoad {
        StoredLoad {
            id: id.into(),
            about: About {
                targets: targets.iter().map(|t| (*t).to_owned()).collect(),
                started,
                ..About::default()
            },
            ..StoredLoad::default()
        }
    }

    #[test]
    fn a_test_can_be_named_and_made_the_baseline() {
        let dir = tempfile::tempdir().unwrap();
        let workspace = Workspace::init(dir.path(), "Loads").unwrap();
        for (id, targets, at) in [
            ("a", &["shop"][..], 1),
            ("b", &["shop"][..], 2),
            ("c", &["cart"][..], 3),
        ] {
            save(&workspace, &stored_test(id, targets, at)).unwrap();
        }
        set_label(&workspace, "a", "  before the cache  ").unwrap();
        assert_eq!(read(&workspace, "a").unwrap().label, "before the cache");
        set_label(&workspace, "a", &"x".repeat(500)).unwrap();
        assert_eq!(read(&workspace, "a").unwrap().label.len(), LABEL_LIMIT);

        set_baseline(&workspace, "c", true).unwrap();
        set_baseline(&workspace, "a", true).unwrap();
        // One baseline for each set of requests: b takes it from a, c keeps its own.
        set_baseline(&workspace, "b", true).unwrap();
        let flags: Vec<(String, bool)> = list(&workspace)
            .into_iter()
            .map(|l| (l.id, l.baseline))
            .collect();
        assert_eq!(
            flags,
            [("c".into(), true), ("b".into(), true), ("a".into(), false)]
        );
        set_baseline(&workspace, "b", false).unwrap();
        assert!(!read(&workspace, "b").unwrap().baseline);
        assert!(set_label(&workspace, "../x", "no").is_err());
    }

    #[test]
    fn a_baseline_is_not_deleted_to_make_room() {
        let dir = tempfile::tempdir().unwrap();
        let workspace = Workspace::init(dir.path(), "Loads").unwrap();
        save(&workspace, &stored_test("old", &["shop"], 0)).unwrap();
        set_baseline(&workspace, "old", true).unwrap();
        for n in 1..=LIMIT + 2 {
            let at = i64::try_from(n).unwrap();
            save(
                &workspace,
                &stored_test(&format!("id-{n:02}"), &["shop"], at),
            )
            .unwrap();
        }
        assert!(read(&workspace, "old").is_ok());
        // The baseline and the newest LIMIT others.
        assert_eq!(list(&workspace).len(), LIMIT + 1);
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
