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
use serde::Deserialize;
use serde_json::{Value, json};

use super::AppState;
use super::api::{ApiError, ApiResult};
use crate::loads::{self, StoredLoad};
use crate::report::About;

type Shared = State<Arc<AppState>>;

/// The one load test that may run at a time.
#[derive(Debug, Default)]
pub(crate) struct Jobs {
    running: Arc<Mutex<Option<(String, Cancel)>>>,
}

impl Jobs {
    /// Stops a test that is running, as when the server stops.
    pub(crate) fn cancel_all(&self) {
        if let Some((_, cancel)) = self.running.lock().expect("load lock").as_ref() {
            cancel.cancel();
        }
    }
}

/// Frees the place of a test when it ends, however it ends.
struct Place {
    running: Arc<Mutex<Option<(String, Cancel)>>>,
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
        .route("/loads", get(list))
        .route("/loads/read", post(read))
        .route("/loads/delete", post(delete))
        .route("/loads/label", post(label))
        .route("/loads/baseline", post(baseline))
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
fn claim(state: &AppState, id: &str, cancel: &Cancel) -> Result<Place, ApiError> {
    let mut running = state.load.running.lock().expect("load lock");
    if running.is_some() {
        return Err(ApiError(
            StatusCode::CONFLICT,
            "a load test is already running".into(),
        ));
    }
    *running = Some((id.to_owned(), cancel.clone()));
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
    let _place = claim(&state, &getman_core::dynamic::uuid_v4(), &cancel)?;
    let secrets = state.secrets(options.environment.as_deref());
    let mut report = load::run(&state.executor, options, cancel, |_| {}).await?;
    secrets.mask_load_report(&mut report);
    Ok(Json(json!(report)))
}

/// Starts a test and streams its events as JSON lines. The test stops if
/// the page stops listening: load nobody watches is load nobody can stop.
async fn start(State(state): Shared, Json(arg): Json<LoadArg>) -> ApiResult<Response> {
    let watch_stack = arg.watch_stack;
    let mut options = options(&state, arg)?;
    // Fail as a normal error before the stream starts.
    agreed(&state, &options)?;

    let id = getman_core::dynamic::uuid_v4();
    let cancel = Cancel::new();
    let place = claim(&state, &id, &cancel)?;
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

    let (sender, receiver) = tokio::sync::mpsc::unbounded_channel::<Bytes>();
    let task_state = Arc::clone(&state);
    let task_id = id.clone();
    tokio::spawn(async move {
        let _place = place;
        // Watched for as long as the test runs.
        let _watch = watch;
        let line = |value: &Value| {
            let mut line = serde_json::to_vec(value).unwrap_or_default();
            line.push(b'\n');
            sender.send(Bytes::from(line)).is_ok()
        };
        let listener_gone = cancel.clone();
        let run = load::run(
            &task_state.executor,
            options,
            cancel.clone(),
            |mut event: LoadEvent| {
                secrets.mask_load_event(&mut event);
                if !line(&json!(event)) {
                    listener_gone.cancel();
                }
            },
        );
        tokio::pin!(run);
        let result = tokio::select! {
            result = &mut run => result,
            () = sender.closed() => {
                cancel.cancel();
                run.await
            }
        };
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
            Err(e) => {
                line(&json!({ "event": "error", "error": e.to_string() }));
            }
        }
    });

    let stream = futures_util::stream::unfold(receiver, |mut receiver| async move {
        receiver
            .recv()
            .await
            .map(|bytes| (Ok::<_, Infallible>(bytes), receiver))
    });
    Ok(Response::builder()
        .header(header::CONTENT_TYPE, "application/x-ndjson")
        .header(header::CACHE_CONTROL, "no-cache")
        .header("x-load-id", id)
        .body(Body::from_stream(stream))
        .unwrap_or_default())
}

#[derive(Deserialize)]
struct Id {
    id: String,
}

async fn cancel(State(state): Shared, Json(arg): Json<Id>) -> Json<Value> {
    if let Some((id, cancel)) = state.load.running.lock().expect("load lock").as_ref()
        && *id == arg.id
    {
        cancel.cancel();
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
