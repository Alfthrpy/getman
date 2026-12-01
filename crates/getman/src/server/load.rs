//! The Load test view's part of the API: look at what a test would send,
//! run it while streaming its figures, and keep its report.

use std::convert::Infallible;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::body::{Body, Bytes};
use axum::extract::State;
use axum::http::{StatusCode, header};
use axum::response::Response;
use axum::routing::{get, post};
use axum::{Json, Router};
use getman_core::execute::Cancel;
use getman_core::load::{self, LoadEvent, LoadOptions, Stage, Threshold};
use getman_core::workspace::slugify;
use serde::Deserialize;
use serde_json::{Value, json};

use super::AppState;
use super::api::{ApiError, ApiResult};
use crate::loads::{self, StoredLoad};
use crate::report::About;

type Shared = State<Arc<AppState>>;

/// What a page needs to follow a test it did not start, or to pick one up
/// again after it was away: the events so far, and those still to come.
#[derive(Debug, Default)]
struct Live {
    start: Option<Value>,
    points: Vec<Value>,
    last: Option<Value>,
    end: Option<Value>,
    listeners: Vec<tokio::sync::mpsc::UnboundedSender<Bytes>>,
}

fn line(event: &Value) -> Bytes {
    let mut line = serde_json::to_vec(event).unwrap_or_default();
    line.push(b'\n');
    Bytes::from(line)
}

impl Live {
    /// Remembers an event and hands it to every page that follows.
    fn publish(&mut self, event: &Value) {
        match event["event"].as_str() {
            Some("start") => self.start = Some(event.clone()),
            Some("tick") => {
                if let Some(point) = event.get("point") {
                    self.points.push(point.clone());
                }
                self.last = Some(event.clone());
            }
            Some("finish" | "error") => self.end = Some(event.clone()),
            _ => {}
        }
        let bytes = line(event);
        self.listeners.retain(|l| l.send(bytes.clone()).is_ok());
    }

    /// Lets go of those who follow, once what they were following is kept.
    fn close(&mut self) {
        self.listeners.clear();
    }

    /// The events so far, then those to come.
    fn follow(&mut self) -> tokio::sync::mpsc::UnboundedReceiver<Bytes> {
        let (sender, receiver) = tokio::sync::mpsc::unbounded_channel();
        let send = |event: &Value| {
            let _ = sender.send(line(event));
        };
        if let Some(start) = &self.start {
            send(start);
        }
        // Each second's point, with the figures so far on the last.
        let total = self.last.as_ref().and_then(|l| l.get("total")).cloned();
        for (i, point) in self.points.iter().enumerate() {
            match (&self.last, i + 1 == self.points.len()) {
                (Some(last), true) => send(last),
                _ => send(&json!({
                    "event": "tick",
                    "point": point,
                    "total": total,
                    "per_request": [],
                    "failures": [],
                })),
            }
        }
        if let Some(end) = &self.end {
            send(end);
        } else {
            self.listeners.push(sender);
        }
        receiver
    }
}

/// The test that is running.
#[derive(Debug)]
struct Running {
    id: String,
    cancel: Cancel,
    /// Absent for the single pass of Try one pass, which nobody follows.
    live: Option<(About, Arc<Mutex<Live>>)>,
}

type Slot = Arc<Mutex<Option<Running>>>;

/// The one load test that may run at a time.
#[derive(Debug, Default)]
pub(crate) struct Jobs {
    running: Slot,
}

impl Jobs {
    /// Stops a test that is running, as when the server stops.
    pub(crate) fn cancel_all(&self) {
        if let Some(running) = self.running.lock().expect("load lock").as_ref() {
            running.cancel.cancel();
        }
    }
}

/// Frees the place of a test when it ends, however it ends.
struct Place {
    running: Slot,
}

impl Drop for Place {
    fn drop(&mut self) {
        *self.running.lock().expect("load lock") = None;
    }
}

pub(super) fn routes() -> Router<Arc<AppState>> {
    Router::new()
        .route("/load", post(start))
        .route("/load/plan", post(plan))
        .route("/load/try", post(try_once))
        .route("/load/cancel", post(cancel))
        .route("/load/running", get(running))
        .route("/load/attach", post(attach))
        .route("/loads", get(list))
        .route("/loads/read", post(read))
        .route("/loads/delete", post(delete))
        .route("/loads/label", post(label))
        .route("/loads/baseline", post(baseline))
        .route("/load/profiles", get(profiles))
        .route("/load/profiles/read", post(read_profile))
        .route("/load/profiles/save", post(save_profile))
        .route("/load/profiles/delete", post(delete_profile))
}

#[derive(Deserialize)]
struct LoadArg {
    #[serde(default)]
    targets: Vec<String>,
    #[serde(default)]
    environment: Option<String>,
    vus: u32,
    #[serde(default)]
    duration_s: Option<f64>,
    #[serde(default)]
    iterations: Option<u64>,
    #[serde(default)]
    ramp_up_s: f64,
    #[serde(default)]
    rate: Option<f64>,
    /// How the users change over the test, each as `30s:20`.
    #[serde(default)]
    stages: Vec<Stage>,
    #[serde(default = "yes")]
    cookies: bool,
    #[serde(default)]
    thresholds: Vec<Threshold>,
    /// Conditions on a second of the test that end it when they hold for
    /// `abort_for_s` in a row.
    #[serde(default)]
    abort_on: Vec<Threshold>,
    #[serde(default)]
    abort_for_s: Option<f64>,
    /// Whether to stop when no request has succeeded in the first seconds.
    #[serde(default = "yes")]
    fail_fast: bool,
    /// Servers beyond this machine the person agreed to test.
    #[serde(default)]
    allow_hosts: Vec<String>,
    /// Whether to report what the stack's containers use.
    #[serde(default)]
    watch_stack: bool,
}

fn yes() -> bool {
    true
}

fn bad(message: impl Into<String>) -> ApiError {
    ApiError(StatusCode::BAD_REQUEST, message.into())
}

fn seconds(value: f64) -> Result<Duration, ApiError> {
    Duration::try_from_secs_f64(value).map_err(|_| bad(format!("{value} is not a time")))
}

fn options(state: &AppState, arg: LoadArg) -> Result<LoadOptions, ApiError> {
    let environment = arg.environment.filter(|e| !e.is_empty());
    let secrets = state.secrets(environment.as_deref()).names().to_vec();
    Ok(LoadOptions {
        targets: arg.targets,
        environment,
        vus: arg.vus,
        duration: arg.duration_s.map(seconds).transpose()?,
        iterations: arg.iterations,
        ramp_up: seconds(arg.ramp_up_s)?,
        rate: arg.rate,
        stages: arg.stages,
        cookies: arg.cookies,
        thresholds: arg.thresholds,
        abort_on: arg.abort_on,
        abort_for: arg
            .abort_for_s
            .map(seconds)
            .transpose()?
            .unwrap_or(load::ABORT_FOR),
        fail_fast: arg.fail_fast.then_some(load::FAIL_FAST),
        allow_hosts: arg.allow_hosts,
        secrets,
        ..LoadOptions::default()
    })
}

/// What a test would send, and where. Sends nothing.
async fn plan(State(state): Shared, Json(arg): Json<LoadArg>) -> ApiResult {
    let options = options(&state, arg)?;
    Ok(Json(json!(load::plan(&state.executor, &options)?)))
}

/// Refuses a test that would send beyond this machine without the person
/// having agreed to it.
fn agreed(state: &AppState, options: &LoadOptions) -> Result<(), ApiError> {
    let planned = load::plan(&state.executor, options)?;
    if let Some(target) = planned.targets.iter().find(|t| {
        !t.local
            && !options.allow_hosts.iter().any(|h| {
                h == &t.address
                    || t.address
                        .rsplit_once(':')
                        .is_some_and(|(host, _)| host == h)
            })
    }) {
        return Err(ApiError(
            StatusCode::FORBIDDEN,
            format!(
                "{} is not on this machine and was not agreed to",
                target.address
            ),
        ));
    }
    Ok(())
}

/// Takes the place of the one test that may run, or says who has it.
fn claim(
    state: &AppState,
    id: &str,
    cancel: &Cancel,
    live: Option<(About, Arc<Mutex<Live>>)>,
) -> Result<Place, ApiError> {
    let mut running = state.load.running.lock().expect("load lock");
    if running.is_some() {
        return Err(ApiError(
            StatusCode::CONFLICT,
            "a load test is already running".into(),
        ));
    }
    *running = Some(Running {
        id: id.to_owned(),
        cancel: cancel.clone(),
        live,
    });
    Ok(Place {
        running: Arc::clone(&state.load.running),
    })
}

/// Sends every request once, as one user, and answers with what came back.
/// Nothing is kept: it is a look before the test, not a test.
async fn try_once(State(state): Shared, Json(arg): Json<LoadArg>) -> ApiResult {
    let mut options = options(&state, arg)?;
    options.vus = 1;
    options.iterations = Some(1);
    options.duration = None;
    options.ramp_up = Duration::ZERO;
    options.rate = None;
    options.thresholds.clear();
    options.abort_on.clear();
    options.fail_fast = None;
    agreed(&state, &options)?;
    let cancel = Cancel::new();
    let _place = claim(&state, &getman_core::dynamic::uuid_v4(), &cancel, None)?;
    let secrets = state.secrets(options.environment.as_deref());
    let mut report = load::run(&state.executor, options, cancel, |_| {}).await?;
    secrets.mask_load_report(&mut report);
    Ok(Json(json!(report)))
}

/// Starts a test and streams its events as JSON lines. The test goes on if
/// the page goes: it can be followed again with `/load/attach`, and stopped
/// with `/load/cancel`.
async fn start(State(state): Shared, Json(arg): Json<LoadArg>) -> ApiResult<Response> {
    let watch_stack = arg.watch_stack;
    let mut options = options(&state, arg)?;
    // Fail as a normal error before the stream starts.
    agreed(&state, &options)?;

    let id = getman_core::dynamic::uuid_v4();
    let cancel = Cancel::new();
    let about = About {
        workspace: state.workspace().name(),
        targets: options.targets.clone(),
        environment: options.environment.as_ref().map(|id| {
            state
                .workspace()
                .read_environment(id)
                .map_or_else(|_| id.clone(), |files| files.shared.name)
        }),
        started: getman_core::time::now_millis(),
    };
    let live = Arc::new(Mutex::new(Live::default()));
    let place = claim(
        &state,
        &id,
        &cancel,
        Some((about.clone(), Arc::clone(&live))),
    )?;
    let secrets = state.secrets(options.environment.as_deref());
    let watch = if watch_stack {
        let stack = super::stack::stack(&state);
        match stack.watch().await {
            Ok(watch) => {
                options.samples = Some(watch.samples());
                Some(watch)
            }
            Err(e) => {
                options.notes.push(e.to_string());
                None
            }
        }
    } else {
        None
    };

    // The page that started the test follows it like any other: the test
    // goes on if the page goes, and a page that comes back follows it again.
    let receiver = live.lock().expect("live lock").follow();
    let task_state = Arc::clone(&state);
    let task_id = id.clone();
    tokio::spawn(async move {
        let _place = place;
        // Watched for as long as the test runs.
        let _watch = watch;
        let publish = |value: &Value| live.lock().expect("live lock").publish(value);
        let result = load::run(
            &task_state.executor,
            options,
            cancel.clone(),
            |mut event: LoadEvent| {
                secrets.mask_load_event(&mut event);
                publish(&json!(event));
            },
        )
        .await;
        match result {
            Ok(mut report) => {
                secrets.mask_load_report(&mut report);
                let stored = StoredLoad {
                    id: task_id,
                    about,
                    report,
                    ..StoredLoad::default()
                };
                if let Err(e) = loads::save(task_state.workspace(), &stored) {
                    crate::style::warn(&format!("the load test could not be kept: {e}"));
                }
            }
            Err(e) => publish(&json!({ "event": "error", "error": e.to_string() })),
        }
        // Only now, so that a page which sees the end finds the report listed.
        live.lock().expect("live lock").close();
    });

    Ok(ndjson(receiver, &id))
}

/// A stream of the events a test sends, as JSON lines.
fn ndjson(receiver: tokio::sync::mpsc::UnboundedReceiver<Bytes>, id: &str) -> Response {
    let stream = futures_util::stream::unfold(receiver, |mut receiver| async move {
        receiver
            .recv()
            .await
            .map(|bytes| (Ok::<_, Infallible>(bytes), receiver))
    });
    Response::builder()
        .header(header::CONTENT_TYPE, "application/x-ndjson")
        .header(header::CACHE_CONTROL, "no-cache")
        .header("x-load-id", id)
        .body(Body::from_stream(stream))
        .unwrap_or_default()
}

/// The test that is running, if a page could follow it.
async fn running(State(state): Shared) -> Json<Value> {
    let running = state.load.running.lock().expect("load lock");
    Json(match running.as_ref() {
        Some(Running {
            id,
            live: Some((about, _)),
            ..
        }) => json!({ "id": id, "about": about }),
        _ => Value::Null,
    })
}

/// Follows the running test from its start: the events so far, then those
/// to come.
async fn attach(State(state): Shared, Json(arg): Json<Id>) -> ApiResult<Response> {
    let live = {
        let running = state.load.running.lock().expect("load lock");
        match running.as_ref() {
            Some(Running {
                id,
                live: Some((_, live)),
                ..
            }) if *id == arg.id => Arc::clone(live),
            _ => {
                return Err(ApiError(
                    StatusCode::NOT_FOUND,
                    "that load test is not running".into(),
                ));
            }
        }
    };
    let receiver = live.lock().expect("live lock").follow();
    Ok(ndjson(receiver, &arg.id))
}

#[derive(Deserialize)]
struct Id {
    id: String,
}

async fn cancel(State(state): Shared, Json(arg): Json<Id>) -> Json<Value> {
    if let Some(running) = state.load.running.lock().expect("load lock").as_ref()
        && running.id == arg.id
    {
        running.cancel.cancel();
    }
    Json(json!({}))
}

async fn list(State(state): Shared) -> Json<Value> {
    Json(json!(loads::list(state.workspace())))
}

async fn read(State(state): Shared, Json(arg): Json<Id>) -> ApiResult {
    let stored =
        loads::read(state.workspace(), &arg.id).map_err(|e| ApiError(StatusCode::NOT_FOUND, e))?;
    Ok(Json(json!(stored)))
}

/// The load profiles in the workspace's `load-profiles/`.
async fn profiles(State(state): Shared) -> ApiResult {
    Ok(Json(json!(state.workspace().load_profiles()?)))
}

async fn read_profile(State(state): Shared, Json(arg): Json<Id>) -> ApiResult {
    Ok(Json(json!(state.workspace().read_load_profile(&arg.id)?)))
}

#[derive(Deserialize)]
struct SaveProfile {
    /// The file to write; made from the profile's name when left out.
    #[serde(default)]
    id: Option<String>,
    /// Set when the person agreed to replace the file `id` names.
    #[serde(default)]
    replace: Option<bool>,
    profile: load::Profile,
}

/// Writes a profile to a file of the workspace, to be committed.
async fn save_profile(State(state): Shared, Json(arg): Json<SaveProfile>) -> ApiResult {
    let id = arg
        .id
        .filter(|id| !id.is_empty())
        .unwrap_or_else(|| slugify(&arg.profile.name));
    let id = if id.is_empty() { "load".to_owned() } else { id };
    // A name that makes the file of another profile does not replace it.
    if arg.replace != Some(true) && state.workspace().read_load_profile(&id).is_ok() {
        return Err(ApiError(
            StatusCode::CONFLICT,
            format!("load-profiles/{id}.yaml already exists: name the profile differently"),
        ));
    }
    state.workspace().write_load_profile(&id, &arg.profile)?;
    Ok(Json(json!({ "id": id })))
}

async fn delete_profile(State(state): Shared, Json(arg): Json<Id>) -> ApiResult {
    state.workspace().delete_load_profile(&arg.id)?;
    Ok(Json(json!({})))
}

#[derive(Deserialize)]
struct Label {
    id: String,
    label: String,
}

async fn label(State(state): Shared, Json(arg): Json<Label>) -> ApiResult {
    loads::set_label(state.workspace(), &arg.id, &arg.label).map_err(bad)?;
    Ok(Json(json!({})))
}

#[derive(Deserialize)]
struct Baseline {
    id: String,
    baseline: bool,
}

async fn baseline(State(state): Shared, Json(arg): Json<Baseline>) -> ApiResult {
    loads::set_baseline(state.workspace(), &arg.id, arg.baseline).map_err(bad)?;
    Ok(Json(json!({})))
}

async fn delete(State(state): Shared, Json(arg): Json<Id>) -> ApiResult {
    loads::delete(state.workspace(), &arg.id).map_err(bad)?;
    Ok(Json(json!({})))
}

#[cfg(test)]
mod tests {
    use axum::http::Request;
    use getman_core::Workspace;
    use getman_core::execute::Executor;
    use tower::ServiceExt as _;

    use super::*;

    fn app(url: &str) -> (tempfile::TempDir, Router) {
        let dir = tempfile::tempdir().unwrap();
        let workspace = Workspace::init(dir.path(), "Load").unwrap();
        std::fs::write(dir.path().join("a.yaml"), format!("url: {url}\n")).unwrap();
        let state = Arc::new(AppState {
            history: super::super::history::History::open(&workspace),
            executor: Executor::new(workspace),
            token: "t".into(),
            port: 7878,
            runs: Mutex::default(),
            mocks: Mutex::default(),
            sends: Mutex::default(),
            realtime: super::super::realtime::Hub::default(),
            grpc: super::super::grpc::Calls::default(),
            stack: super::super::stack::Jobs::default(),
            load: Jobs::default(),
        });
        (dir, routes().with_state(state))
    }

    async fn call(app: &Router, path: &str, body: &str) -> (StatusCode, String) {
        let request = Request::post(path)
            .header("content-type", "application/json")
            .body(Body::from(body.to_owned()))
            .unwrap();
        let response = app.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        (status, String::from_utf8_lossy(&bytes).into_owned())
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_test_streams_and_is_kept() {
        // Nothing listens on port 1, so every request fails fast.
        let (dir, app) = app("http://127.0.0.1:1/");
        let (status, text) = call(&app, "/load", r#"{"vus": 2, "iterations": 4}"#).await;
        assert_eq!(status, StatusCode::OK, "{text}");
        let events: Vec<Value> = text
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert_eq!(events[0]["event"], "start", "{text}");
        let report = &events.last().unwrap()["report"];
        assert_eq!(report["total"]["requests"], 4, "{text}");
        assert_eq!(report["total"]["failures"]["connect"], 4);
        assert_eq!(report["passed"], false);
        let kept: Vec<_> = std::fs::read_dir(dir.path().join(".getman/loads"))
            .unwrap()
            .collect();
        assert_eq!(kept.len(), 1);
    }

    async fn get(app: &Router, path: &str) -> (StatusCode, String) {
        let response = app
            .clone()
            .oneshot(Request::get(path).body(Body::empty()).unwrap())
            .await
            .unwrap();
        let status = response.status();
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        (status, String::from_utf8_lossy(&bytes).into_owned())
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_test_goes_on_without_its_page_and_can_be_followed_again() {
        // Nothing listens on port 1; without fail-fast the test runs its time.
        let (dir, app) = app("http://127.0.0.1:1/");
        let request = Request::post("/load")
            .header("content-type", "application/json")
            .body(Body::from(
                r#"{"vus": 2, "duration_s": 3, "fail_fast": false}"#,
            ))
            .unwrap();
        let response = app.clone().oneshot(request).await.unwrap();
        let id = response.headers()["x-load-id"].to_str().unwrap().to_owned();
        // The page goes away.
        drop(response);
        tokio::time::sleep(std::time::Duration::from_millis(1500)).await;

        // The test is still running, and says which.
        let (status, text) = get(&app, "/load/running").await;
        assert_eq!(status, StatusCode::OK);
        let running: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(running["id"], id.as_str(), "{text}");
        // Another test cannot start meanwhile.
        let (status, _) = call(&app, "/load", r#"{"vus": 1, "iterations": 1}"#).await;
        assert_eq!(status, StatusCode::CONFLICT);

        // A page that comes back sees it from the start, to the end.
        let (status, text) = call(&app, "/load/attach", &format!(r#"{{"id": "{id}"}}"#)).await;
        assert_eq!(status, StatusCode::OK, "{text}");
        let events: Vec<Value> = text
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert_eq!(events[0]["event"], "start", "{text}");
        let ticks = events.iter().filter(|e| e["event"] == "tick").count();
        assert!(ticks >= 2, "the seconds it missed come again: {text}");
        let report = &events.last().unwrap()["report"];
        assert_eq!(events.last().unwrap()["event"], "finish", "{text}");
        assert_eq!(report["series"].as_array().unwrap().len(), ticks);

        // Once it has ended there is nothing to follow, and the report is kept.
        let mut gone = false;
        for _ in 0..40 {
            let (_, text) = get(&app, "/load/running").await;
            if text.trim() == "null" {
                gone = true;
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        assert!(gone);
        let (status, _) = call(&app, "/load/attach", &format!(r#"{{"id": "{id}"}}"#)).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(
            std::fs::read_dir(dir.path().join(".getman/loads"))
                .unwrap()
                .count(),
            1
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn profiles_are_saved_listed_read_and_deleted() {
        let (dir, app) = app("http://127.0.0.1:1/");
        let (status, text) = get(&app, "/load/profiles").await;
        assert_eq!((status, text.trim()), (StatusCode::OK, "[]"));
        let body = r#"{"profile": {"name": "Shop at 50 users", "targets": ["a.yaml"], "vus": 50,
            "duration": "2m", "thresholds": ["p95<300ms"]}}"#;
        let (status, text) = call(&app, "/load/profiles/save", body).await;
        assert_eq!(status, StatusCode::OK, "{text}");
        assert_eq!(text.trim(), r#"{"id":"shop-at-50-users"}"#);
        // The same name does not replace it by accident, only when asked to.
        let (status, _) = call(&app, "/load/profiles/save", body).await;
        assert_eq!(status, StatusCode::CONFLICT);
        let again = body.replace(
            r#"{"profile""#,
            r#"{"id": "shop-at-50-users", "replace": true, "profile""#,
        );
        let (status, text) = call(&app, "/load/profiles/save", &again).await;
        assert_eq!(status, StatusCode::OK, "{text}");
        let file = dir.path().join("load-profiles/shop-at-50-users.yaml");
        let written = std::fs::read_to_string(&file).unwrap();
        assert!(written.contains("duration: 2m"), "{written}");
        let (_, text) = get(&app, "/load/profiles").await;
        assert!(text.contains(r#""name":"Shop at 50 users""#), "{text}");
        let (status, text) =
            call(&app, "/load/profiles/read", r#"{"id": "shop-at-50-users"}"#).await;
        assert_eq!(status, StatusCode::OK, "{text}");
        let profile: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(profile["vus"], 50);
        assert_eq!(profile["duration"], "2m");
        // A mistake in a profile is said, not saved.
        let (status, _) = call(
            &app,
            "/load/profiles/save",
            r#"{"profile": {"vus": "lots"}}"#,
        )
        .await;
        assert!(status.is_client_error());
        let (status, _) = call(&app, "/load/profiles/read", r#"{"id": "../x"}"#).await;
        assert!(status.is_client_error());
        let (status, _) = call(
            &app,
            "/load/profiles/delete",
            r#"{"id": "shop-at-50-users"}"#,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert!(!file.exists());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn trying_once_sends_one_iteration_and_keeps_nothing() {
        let (dir, router) = app("http://127.0.0.1:1/");
        // Whatever the form says, it is one user and one pass.
        let (status, text) = call(&router, "/load/try", r#"{"vus": 50, "duration_s": 60}"#).await;
        assert_eq!(status, StatusCode::OK, "{text}");
        let report: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(report["total"]["requests"], 1, "{text}");
        assert_eq!(report["total"]["failures"]["connect"], 1);
        assert_eq!(report["shape"]["vus"], 1);
        assert!(!dir.path().join(".getman/loads").exists());
        // It does not leave the place taken.
        let (status, _) = call(&router, "/load/try", r#"{"vus": 1}"#).await;
        assert_eq!(status, StatusCode::OK);
        // Other servers still need agreement.
        let (_dir, remote) = app("http://api.getman.invalid/");
        let (status, said) = call(&remote, "/load/try", r#"{"vus": 1}"#).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{said}");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn other_servers_need_agreement() {
        let (_dir, app) = app("http://api.getman.invalid/");
        let body = r#"{"vus": 1, "iterations": 1}"#;
        let (status, plan) = call(&app, "/load/plan", body).await;
        assert_eq!(status, StatusCode::OK);
        assert!(
            plan.contains(r#""address":"api.getman.invalid:80","local":false"#),
            "{plan}"
        );
        let (status, said) = call(&app, "/load", body).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{said}");
        let (status, said) = call(&app, "/load", r#"{"vus": 0}"#).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{said}");
    }
}
