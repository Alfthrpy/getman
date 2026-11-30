//! The Stack view's part of the API: look at the workspace's stack, set its
//! limits, start and stop it.

use std::convert::Infallible;
use std::sync::Arc;

use axum::body::{Body, Bytes};
use axum::extract::State;
use axum::http::{StatusCode, header};
use axum::response::Response;
use axum::routing::{get, post};
use axum::{Json, Router};
use getman_core::stack::{Engine, Limit, Stack, StackConfig, unsupported};
use indexmap::IndexMap;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::mpsc::UnboundedSender;
use tokio::sync::{Mutex, OwnedMutexGuard};

use super::AppState;
use super::api::{ApiError, ApiResult};
use crate::stack_trust;

type Shared = State<Arc<AppState>>;

/// What the server holds for the stack.
#[derive(Debug, Default)]
pub(crate) struct Jobs {
    /// The program stacks run with.
    pub(crate) engine: Engine,
    /// Held while the stack is being started or stopped.
    busy: Arc<Mutex<()>>,
}

pub(super) fn routes() -> Router<Arc<AppState>> {
    Router::new()
        .route("/stack/inspect", post(inspect))
        .route("/stack/config", post(save))
        .route("/stack/up", post(up))
        .route("/stack/down", post(down))
        .route("/stack/status", get(status))
        .route("/stack/logs", post(logs))
}

pub(super) fn stack(state: &AppState) -> Stack {
    Stack::new(state.workspace().clone()).with_engine(state.stack.engine.clone())
}

/// Everything the view shows. A stack that cannot be looked at, for want
/// of Podman or a compose file, is an answer with the reason, not a failed
/// call: the view explains it where the services would be.
async fn view(state: &AppState) -> Value {
    if let Some(reason) = unsupported() {
        return json!({ "unsupported": reason });
    }
    let stack = stack(state);
    let busy = state.stack.busy.try_lock().is_err();
    let config = match stack.config() {
        Ok(config) => config,
        Err(e) => return json!({ "busy": busy, "error": e.to_string() }),
    };
    match stack.inspect(&config).await {
        Ok(inspection) => {
            let approved = stack_trust::trusted(&inspection.project, &inspection.fingerprint);
            json!({
                "busy": busy,
                "config": config,
                "inspection": inspection,
                "approved": approved,
            })
        }
        Err(e) => json!({ "busy": busy, "config": config, "error": e.to_string() }),
    }
}

async fn inspect(State(state): Shared) -> Json<Value> {
    Json(view(&state).await)
}

#[derive(Deserialize)]
struct Settings {
    #[serde(default)]
    services: IndexMap<String, Limit>,
    #[serde(default)]
    ready: String,
}

/// Saves the limits and the ready address. Which compose files the stack
/// uses is left as the settings file has it.
async fn save(State(state): Shared, Json(arg): Json<Settings>) -> ApiResult {
    let stack = stack(&state);
    let mut config = stack.config()?;
    config.services = arg
        .services
        .into_iter()
        .filter(|(_, limit)| !limit.is_empty())
        .collect();
    arg.ready.trim().clone_into(&mut config.ready);
    stack.save_config(&config)?;
    Ok(Json(view(&state).await))
}

/// The one start or stop that may run at a time.
fn claim(state: &AppState) -> Result<OwnedMutexGuard<()>, ApiError> {
    Arc::clone(&state.stack.busy).try_lock_owned().map_err(|_| {
        ApiError(
            StatusCode::CONFLICT,
            "the stack is already being started or stopped".into(),
        )
    })
}

fn line(sender: &UnboundedSender<Bytes>, event: &Value) {
    let mut line = serde_json::to_vec(event).unwrap_or_default();
    line.push(b'\n');
    // Nobody listening is no reason to stop what compose is doing.
    let _ = sender.send(Bytes::from(line));
}

/// Runs `job` to its end, whether or not the page stays, and streams what
/// it prints as JSON lines.
fn stream<F>(job: impl FnOnce(UnboundedSender<Bytes>) -> F) -> Response
where
    F: Future<Output = Result<(), String>> + Send + 'static,
{
    let (sender, receiver) = tokio::sync::mpsc::unbounded_channel::<Bytes>();
    let done = job(sender.clone());
    tokio::spawn(async move {
        match done.await {
            Ok(()) => line(&sender, &json!({ "event": "done" })),
            Err(e) => line(&sender, &json!({ "event": "error", "error": e })),
        }
    });
    let stream = futures_util::stream::unfold(receiver, |mut receiver| async move {
        receiver
            .recv()
            .await
            .map(|bytes| (Ok::<_, Infallible>(bytes), receiver))
    });
    Response::builder()
        .header(header::CONTENT_TYPE, "application/x-ndjson")
        .header(header::CACHE_CONTROL, "no-cache")
        .body(Body::from_stream(stream))
        .unwrap_or_default()
}

#[derive(Deserialize)]
struct Up {
    /// The fingerprint of the inspection the page showed.
    fingerprint: String,
    /// Whether the person agreed to start this version of the stack.
    #[serde(default)]
    approve: bool,
}

async fn up(State(state): Shared, Json(arg): Json<Up>) -> ApiResult<Response> {
    let stack = stack(&state);
    let config = stack.config()?;
    if !stack_trust::trusted(stack.project(), &arg.fingerprint) {
        if !arg.approve {
            return Err(ApiError(
                StatusCode::FORBIDDEN,
                "this stack has not been approved on this machine".into(),
            ));
        }
        stack_trust::trust(stack.project(), &arg.fingerprint)
            .map_err(|e| ApiError(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    }
    let guard = claim(&state)?;
    Ok(stream(|sender| async move {
        let _guard = guard;
        stack
            .up(&config, &arg.fingerprint, &mut |text| {
                line(&sender, &json!({ "event": "line", "line": text }));
            })
            .await
            .map_err(|e| e.to_string())
    }))
}

#[derive(Deserialize)]
struct Down {
    #[serde(default)]
    volumes: bool,
}

async fn down(State(state): Shared, Json(arg): Json<Down>) -> ApiResult<Response> {
    let stack = stack(&state);
    // Settings that cannot be read must not keep a stack running.
    let config = stack.config().unwrap_or_else(|_| StackConfig::default());
    let guard = claim(&state)?;
    Ok(stream(|sender| async move {
        let _guard = guard;
        stack
            .down(&config, arg.volumes, &mut |text| {
                line(&sender, &json!({ "event": "line", "line": text }));
            })
            .await
            .map_err(|e| e.to_string())
    }))
}

async fn status(State(state): Shared) -> ApiResult {
    let containers = stack(&state).containers().await?;
    Ok(Json(json!({
        "busy": state.stack.busy.try_lock().is_err(),
        "containers": containers,
    })))
}

#[derive(Deserialize)]
struct Logs {
    #[serde(default)]
    service: Option<String>,
    #[serde(default)]
    tail: Option<usize>,
}

async fn logs(State(state): Shared, Json(arg): Json<Logs>) -> ApiResult {
    let stack = stack(&state);
    let config = stack.config()?;
    let service = arg.service.as_deref().filter(|s| !s.is_empty());
    let text = stack
        .logs(&config, service, arg.tail.unwrap_or(200).min(2000))
        .await?;
    Ok(Json(json!({ "text": text })))
}

#[cfg(all(test, unix))]
mod tests {
    use std::path::Path;

    use axum::http::Request;
    use getman_core::Workspace;
    use getman_core::execute::Executor;
    use tower::ServiceExt as _;

    use super::*;

    fn app() -> (tempfile::TempDir, Router) {
        let dir = tempfile::tempdir().unwrap();
        let workspace = Workspace::init(dir.path(), "Stack").unwrap();
        std::fs::write(dir.path().join("compose.yaml"), "services: {}\n").unwrap();
        std::fs::write(
            dir.path().join("config.json"),
            r#"{"services": {"api": {"image": "x", "environment": {"KEY": "hunter2"}}}}"#,
        )
        .unwrap();
        let script =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../getman-core/src/stack/fake-podman.sh");
        let state = Arc::new(AppState {
            history: super::super::history::History::open(&workspace),
            executor: Executor::new(workspace),
            token: "t".into(),
            port: 7878,
            runs: std::sync::Mutex::default(),
            mocks: std::sync::Mutex::default(),
            sends: std::sync::Mutex::default(),
            realtime: super::super::realtime::Hub::default(),
            grpc: super::super::grpc::Calls::default(),
            load: crate::server::load::Jobs::default(),
            stack: Jobs {
                engine: Engine::new(script),
                ..Jobs::default()
            },
        });
        (dir, routes().with_state(state))
    }

    async fn call(app: &Router, path: &str, body: &str) -> (StatusCode, Value) {
        let request = Request::post(path)
            .header("content-type", "application/json")
            .body(Body::from(body.to_owned()))
            .unwrap();
        let response = app.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        )
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn limits_are_saved_and_shown_without_the_environment() {
        let (dir, app) = app();
        let (status, shown) = call(
            &app,
            "/stack/config",
            r#"{"services": {"api": {"cpus": 1.5, "memory": "512m"}, "none": {}}}"#,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{shown}");
        assert_eq!(shown["inspection"]["services"][0]["limit"]["cpus"], 1.5);
        assert_eq!(
            shown["config"]["services"],
            json!({"api": {"cpus": 1.5, "memory": "512m"}})
        );
        assert!(!shown.to_string().contains("hunter2"), "{shown}");
        let saved = std::fs::read_to_string(dir.path().join(".getman/stack.yaml")).unwrap();
        assert!(saved.contains("memory: 512m"), "{saved}");

        let (status, said) = call(
            &app,
            "/stack/config",
            r#"{"services": {"api": {"memory": "512"}}}"#,
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{said}");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn an_unapproved_stack_does_not_start() {
        let (dir, app) = app();
        let (_, shown) = call(&app, "/stack/inspect", "{}").await;
        assert_eq!(shown["approved"], false, "{shown}");
        let fingerprint = shown["inspection"]["fingerprint"].as_str().unwrap();
        let (status, _) = call(
            &app,
            "/stack/up",
            &json!({ "fingerprint": fingerprint }).to_string(),
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        let calls = std::fs::read_to_string(dir.path().join("calls.log")).unwrap();
        assert!(!calls.contains(" up "), "{calls}");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_missing_compose_file_is_explained() {
        let (dir, app) = app();
        std::fs::remove_file(dir.path().join("compose.yaml")).unwrap();
        let (status, shown) = call(&app, "/stack/inspect", "{}").await;
        assert_eq!(status, StatusCode::OK);
        assert!(
            shown["error"].as_str().unwrap().contains("no compose file"),
            "{shown}"
        );
    }
}
