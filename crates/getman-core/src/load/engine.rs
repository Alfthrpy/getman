//! The users of a load test: each sends the requests in order, again and
//! again, with variables and cookies of its own.

use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use bytes::Bytes;
use tokio::time::Instant;

use super::LoadOptions;
use super::plan::{Loaded, Step, is_local, permitted, proxy_of};
use super::stats::{Collector, Failed, FailureKind, Outcome};
use crate::checks::{run_captures, run_checks};
use crate::execute::{Cancel, Context, Executor, var_stack};
use crate::http::{HttpClient, OutgoingBody, Payload, ProxyRoute, Transport};
use crate::model::Auth;
use crate::prepare::{prepare, transport};
use crate::script::{ChangeScope, VarChange};

/// How long requests under way may take after the test's time is up.
const GRACE: Duration = Duration::from_secs(30);

/// How much of a failed response's body is handed on. More than anyone
/// reads, so that whoever masks secrets can cut it shorter afterwards.
const EXCERPT: usize = 8 * 1024;

/// The pause after a request that was never sent, which would otherwise
/// fail as fast as the processor can go.
const NOT_SENT_PAUSE: Duration = Duration::from_millis(100);

/// How far past the end an iteration that was due before it may still
/// start: timers wake a moment late.
const TIMER_SLACK: Duration = Duration::from_millis(5);

/// The HTTP client of each user, built before the test starts so that no
/// request's time includes building one. Users who keep cookies have a
/// client, with its jar and connections, of their own; the rest share one.
pub(super) async fn clients(
    executor: &Executor,
    loaded: &Loaded,
    options: &LoadOptions,
    cancel: &Cancel,
) -> Vec<Arc<HttpClient>> {
    let root = executor.workspace.root();
    let transports: Vec<Transport> = loaded
        .steps
        .iter()
        .filter_map(|step| {
            let vars = var_stack(&loaded.files, &step.chain, &step.request, &loaded.context);
            let mut transport = match &step.transport {
                Some(transport) => transport.clone(),
                // Settings that need a captured value wait until it is set.
                None => transport(&step.settings, &vars, root).ok()?,
            };
            transport.cookies &= options.cookies;
            Some(transport)
        })
        // Requests to this machine go around the environment's proxy.
        .flat_map(|transport| {
            let direct = (transport.proxy == ProxyRoute::System).then(|| Transport {
                proxy: ProxyRoute::Off,
                ..transport.clone()
            });
            std::iter::once(transport).chain(direct)
        })
        .collect();
    let build = || {
        let client = HttpClient::new();
        for transport in &transports {
            // A client that cannot be built fails the requests that need
            // it, which report why.
            let _ = client.warm(transport);
        }
        Arc::new(client)
    };
    let users = options.vus as usize;
    if !options.cookies {
        return vec![build(); users];
    }
    let mut clients = Vec::with_capacity(users);
    for _ in 0..users {
        if cancel.is_cancelled() {
            // The users start only to find the test cancelled.
            clients.resize_with(users, || Arc::new(HttpClient::new()));
            break;
        }
        clients.push(build());
        tokio::task::yield_now().await;
    }
    clients
}

/// When the `k`th iteration (from 0) is due, in seconds from the start, at
/// `rate` iterations a second reached evenly over `ramp` seconds.
pub(super) fn due(k: u64, rate: f64, ramp: f64) -> f64 {
    #[allow(clippy::cast_precision_loss)]
    let k = k as f64;
    // Iterations due by the end of the ramp.
    let ramped = rate * ramp / 2.0;
    if k < ramped {
        (2.0 * ramp * k / rate).sqrt()
    } else {
        ramp + (k - ramped) / rate
    }
}

/// How many iterations are due before `seconds`.
pub(super) fn due_before(seconds: f64, rate: f64, ramp: f64) -> u64 {
    let count = if seconds < ramp {
        rate * seconds * seconds / (2.0 * ramp)
    } else {
        rate * ramp / 2.0 + rate * (seconds - ramp)
    };
    // Guard against 4.000000001 meaning a fifth iteration.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let count = (count - 1e-6).ceil().max(0.0) as u64;
    count
}

/// What the users share.
pub(super) struct Shared {
    pub(super) executor: Executor,
    pub(super) loaded: Loaded,
    pub(super) options: LoadOptions,
    pub(super) allowed: BTreeSet<String>,
    pub(super) collector: Mutex<Collector>,
    pub(super) cancel: Cancel,
    pub(super) start: Instant,
    pub(super) deadline: Instant,
    /// The next iteration to claim.
    next: AtomicU64,
    /// Iterations started.
    pub(super) started: AtomicU64,
    /// Users busy with an iteration.
    pub(super) busy: AtomicUsize,
    /// Lets one user at a time fetch an OAuth 2.0 token.
    token: tokio::sync::Mutex<()>,
    /// Body files, each read once.
    files: Mutex<HashMap<PathBuf, Bytes>>,
}

impl Shared {
    pub(super) fn new(
        executor: Executor,
        loaded: Loaded,
        options: LoadOptions,
        cancel: Cancel,
    ) -> Self {
        let start = Instant::now();
        let items = loaded.plan.requests.clone();
        Self {
            allowed: options
                .allow_hosts
                .iter()
                .map(|h| h.trim().to_ascii_lowercase())
                .collect(),
            deadline: start + options.time_limit(),
            executor,
            loaded,
            options,
            collector: Mutex::new(Collector::new(items)),
            cancel,
            start,
            next: AtomicU64::new(0),
            started: AtomicU64::new(0),
            busy: AtomicUsize::new(0),
            token: tokio::sync::Mutex::new(()),
            files: Mutex::new(HashMap::new()),
        }
    }

    pub(super) fn collector(&self) -> std::sync::MutexGuard<'_, Collector> {
        self.collector.lock().expect("collector lock")
    }

    fn stopping(&self) -> bool {
        self.cancel.is_cancelled() || Instant::now() >= self.deadline
    }

    /// Waits until `when`; false if the test was cancelled meanwhile.
    async fn wait_until(&self, when: Instant) -> bool {
        tokio::select! {
            () = tokio::time::sleep_until(when) => true,
            () = self.cancel.cancelled() => false,
        }
    }

    async fn file(&self, path: &PathBuf) -> std::io::Result<Bytes> {
        if let Some(data) = self.files.lock().expect("files lock").get(path) {
            return Ok(data.clone());
        }
        let data = Bytes::from(tokio::fs::read(path).await?);
        self.files
            .lock()
            .expect("files lock")
            .insert(path.clone(), data.clone());
        Ok(data)
    }
}

/// One virtual user.
pub(super) async fn user(shared: Arc<Shared>, number: u32, http: Arc<HttpClient>) {
    let options = &shared.options;
    // With a rate, the schedule ramps up; otherwise the users do.
    if options.rate.is_none() && !options.ramp_up.is_zero() {
        let delay = options
            .ramp_up
            .mul_f64(f64::from(number) / f64::from(options.vus));
        if !shared.wait_until(shared.start + delay).await {
            return;
        }
    }
    let mut context = shared.loaded.context.clone();
    while !shared.stopping() {
        // With stages, a user rests while there are fewer users than its number.
        if !options.stages.is_empty() {
            let now = shared.start.elapsed().as_secs_f64();
            match super::stages::next_wanted(&options.stages, number, now) {
                None => break,
                Some(at) if at > now + 1e-3 => {
                    if !shared
                        .wait_until(shared.start + Duration::from_secs_f64(at))
                        .await
                    {
                        break;
                    }
                    continue;
                }
                Some(_) => {}
            }
        }
        let k = shared.next.fetch_add(1, Ordering::Relaxed);
        if options.iterations.is_some_and(|limit| k >= limit) {
            break;
        }
        let scheduled = options.rate.map(|rate| {
            shared.start + Duration::from_secs_f64(due(k, rate, options.ramp_up.as_secs_f64()))
        });
        if let Some(when) = scheduled
            && (when >= shared.deadline
                || !shared.wait_until(when).await
                || Instant::now() >= shared.deadline + TIMER_SLACK)
        {
            break;
        }
        shared.started.fetch_add(1, Ordering::Relaxed);
        shared.busy.fetch_add(1, Ordering::Relaxed);
        context.iteration = usize::try_from(k).unwrap_or(usize::MAX);
        let complete = iteration(&shared, &http, &mut context, scheduled).await;
        shared.busy.fetch_sub(1, Ordering::Relaxed);
        if complete {
            shared.collector().iteration_done();
        }
    }
}

/// Sends every request once. Returns whether it got to the end.
async fn iteration(
    shared: &Shared,
    http: &HttpClient,
    context: &mut Context,
    scheduled: Option<Instant>,
) -> bool {
    for (index, step) in shared.loaded.steps.iter().enumerate() {
        if index > 0 && shared.stopping() {
            return false;
        }
        // A request that waited for a free user waited from the moment it
        // was due: a server that slows down must not look faster for it.
        let lag = match scheduled {
            Some(when) if index == 0 => Instant::now().saturating_duration_since(when),
            _ => Duration::ZERO,
        };
        let Some(mut outcome) = send(shared, http, context, step).await else {
            return false;
        };
        outcome.index = index;
        outcome.lag = lag;
        outcome.latency += lag;
        outcome.at = shared.start.elapsed();
        let not_sent = outcome.not_sent();
        shared.collector().record(outcome);
        if not_sent && !shared.wait_until(Instant::now() + NOT_SENT_PAUSE).await {
            return false;
        }
    }
    true
}

/// A failure without a response, which messages tell apart.
fn failed(kind: FailureKind, message: impl Into<String>) -> Outcome {
    let message = message.into();
    Outcome {
        failure: Some(Failed {
            kind: Some(kind),
            sort: message.clone(),
            message,
            ..Failed::default()
        }),
        ..Outcome::default()
    }
}

/// The start of a body as text, or a word on what it is.
fn excerpt(body: &[u8]) -> Option<String> {
    if body.is_empty() {
        return None;
    }
    let cut = &body[..body.len().min(EXCERPT)];
    if cut.contains(&0) {
        return Some(format!("(binary, {} bytes)", body.len()));
    }
    Some(String::from_utf8_lossy(cut).into_owned())
}

/// What kind of failure a send error is.
fn kind_of(message: &str) -> FailureKind {
    if message.starts_with("The request timed out") {
        FailureKind::Timeout
    } else if message.starts_with("Could not connect") {
        FailureKind::Connect
    } else {
        FailureKind::Send
    }
}

/// Removes from `text` the values captures gave the secret variables.
fn blank_secrets(text: &mut String, secrets: &[String], context: &Context) {
    let overlay = &context.overlay;
    for name in secrets {
        for scope in [&overlay.environment, &overlay.collection] {
            if let Some(Some(value)) = scope.get(name)
                && !value.trim().is_empty()
                && text.contains(value.as_str())
            {
                *text = text.replace(value.as_str(), "[secret]");
            }
        }
    }
}

/// Sends one request and judges the answer. `None` if the test was
/// cancelled while it was under way.
async fn send(
    shared: &Shared,
    http: &HttpClient,
    context: &mut Context,
    step: &Step,
) -> Option<Outcome> {
    let root = shared.executor.workspace.root();
    let vars = var_stack(&shared.loaded.files, &step.chain, &step.request, context);
    let prepared = match prepare(
        &step.request,
        &step.effective.headers,
        &step.effective.auth,
        &vars,
        root,
    ) {
        Ok(prepared) => prepared,
        Err(e) => return Some(failed(FailureKind::Request, e.to_string())),
    };
    let mut outgoing = prepared.outgoing;
    let url = match url::Url::parse(&outgoing.url) {
        Ok(url) => url,
        Err(e) => {
            let message = format!("{:?} is not a valid URL: {e}", outgoing.url);
            return Some(failed(FailureKind::Request, message));
        }
    };
    if !permitted(&url, &shared.allowed) {
        let message = format!(
            "{} is not on this machine and was not allowed",
            super::plan::address(&url)
        );
        return Some(failed(FailureKind::Blocked, message));
    }
    if let OutgoingBody::File { path } = &outgoing.body {
        match shared.file(path).await {
            Ok(data) => {
                outgoing.body = OutgoingBody::Bytes {
                    data: Payload(data.to_vec()),
                };
            }
            Err(e) => {
                let message = format!("{}: {e}", path.display());
                return Some(failed(FailureKind::Request, message));
            }
        }
    }
    let mut transport = match &step.transport {
        Some(transport) => transport.clone(),
        None => match transport(&step.settings, &vars, root) {
            Ok(transport) => transport,
            Err(e) => return Some(failed(FailureKind::Request, e.to_string())),
        },
    };
    transport.cookies &= shared.options.cookies;
    if transport.proxy == ProxyRoute::System && is_local(&url) {
        // A proxy from the environment must not carry this machine's
        // requests to another one.
        transport.proxy = ProxyRoute::Off;
    }
    if let Some(proxy) = proxy_of(&transport)
        && !permitted(&proxy, &shared.allowed)
    {
        let message = format!(
            "the proxy {} is not on this machine and was not allowed",
            super::plan::address(&proxy)
        );
        return Some(failed(FailureKind::Blocked, message));
    }

    let authenticator = &shared.executor.authenticator;
    // Fetched one user at a time, so that they share the first one's token
    // rather than all asking at once. Not part of the request's time.
    if let Auth::Oauth2(settings) = &step.effective.auth {
        let _turn = shared.token.lock().await;
        if let Err(e) = authenticator
            .token(http, settings, &vars, transport.clone(), false)
            .await
        {
            return Some(failed(FailureKind::Request, e.to_string()));
        }
    }

    let allow = |url: &url::Url| permitted(url, &shared.allowed);
    let started = Instant::now();
    let sent = tokio::select! {
        sent = authenticator.measured(
            http,
            &step.effective.auth,
            &vars,
            &mut outgoing,
            transport,
            step.keep_body,
            &allow,
        ) => sent,
        () = shared.cancel.cancelled() => return None,
        () = tokio::time::sleep_until(shared.deadline + GRACE) => {
            return Some(Outcome {
                latency: started.elapsed(),
                ..failed(FailureKind::Timeout, "Still unanswered well after the test ended")
            });
        }
    };
    let latency = started.elapsed();
    let (response, connected) = match sent {
        Ok(sent) => sent,
        Err(e) => {
            let mut message = e.to_string();
            let mut url = outgoing.url.clone();
            for text in [&mut message, &mut url] {
                blank_secrets(text, &shared.options.secrets, context);
            }
            let mut outcome = failed(kind_of(&message), message);
            if let Some(failure) = &mut outcome.failure {
                failure.url = url;
            }
            return Some(Outcome { latency, ..outcome });
        }
    };

    let failed_check = run_checks(&step.request.checks, &response)
        .into_iter()
        .find(|c| !c.passed);
    let verdict = if let Some(check) = failed_check {
        let message = format!("{}: {}", check.name, check.message.unwrap_or_default());
        Some((FailureKind::Check, check.name, message))
    } else if response.status >= 400 && !step.checks_status {
        let message = format!("{} {}", response.status, response.status_text);
        Some((FailureKind::Status, message.clone(), message))
    } else {
        None
    };
    if !step.request.captures.is_empty() {
        let scope = if context.environment.is_some() {
            ChangeScope::Environment
        } else {
            ChangeScope::Collection
        };
        for (name, value) in run_captures(&step.request.captures, &response).values {
            context.overlay.apply(&VarChange {
                scope,
                name,
                value: Some(value),
            });
        }
    }
    let failure = verdict.map(|(kind, sort, mut message)| {
        let mut url = response.url.clone();
        // Blanked before it is cut, so no secret is cut in half.
        let mut body = String::from_utf8_lossy(&response.body.0).into_owned();
        let secrets = &shared.options.secrets;
        for text in [&mut message, &mut url, &mut body] {
            blank_secrets(text, secrets, context);
        }
        Failed {
            kind: Some(kind),
            sort,
            message,
            url,
            body: excerpt(body.as_bytes()),
        }
    });
    Some(Outcome {
        latency,
        status: Some(response.status),
        bytes: response.size.body,
        connected,
        failure,
        ..Outcome::default()
    })
}
