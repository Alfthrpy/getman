//! Reading everything a load test needs before it starts, so that nothing
//! is read from disk while requests are being timed.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use super::LoadOptions;
use crate::checks::Check;
use crate::error::{Error, Result};
use crate::execute::{Context, Executor, FileVars, var_stack};
use crate::http::{ProxyRoute, Transport};
use crate::model::{Auth, Folder, HttpVersion, Request, RequestKind, Settings};
use crate::prepare::{Effective, prepare, transport};
use crate::runner::{self, RunItem};

/// A server a test sends to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Target {
    /// `host:port`.
    pub address: String,
    /// Whether it is on this machine.
    pub local: bool,
}

/// What a test would do.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Plan {
    /// The requests of one iteration, in order.
    pub requests: Vec<RunItem>,
    /// The servers the requests go to, as far as that is known before the
    /// test: a request whose address a capture sets is checked when it is
    /// sent.
    pub targets: Vec<Target>,
    /// What will not work the way a run does.
    pub warnings: Vec<String>,
}

/// One request, ready to be repeated.
#[derive(Debug)]
pub(super) struct Step {
    pub(super) request: Request,
    pub(super) chain: Vec<Folder>,
    pub(super) effective: Effective,
    pub(super) settings: Settings,
    /// Transport settings that read certificate files, read once.
    pub(super) transport: Option<Transport>,
    /// Whether a check or capture reads the response body.
    pub(super) keep_body: bool,
    /// Whether a check says which status is expected.
    pub(super) checks_status: bool,
}

#[derive(Debug)]
pub(super) struct Loaded {
    pub(super) plan: Plan,
    pub(super) steps: Vec<Step>,
    pub(super) files: FileVars,
    pub(super) context: Context,
}

/// The host and port of a URL, as a [`Target`] names it.
pub(super) fn address(url: &url::Url) -> String {
    let host = url.host_str().unwrap_or_default().to_ascii_lowercase();
    match url.port_or_known_default() {
        Some(port) => format!("{host}:{port}"),
        None => host,
    }
}

/// Whether a URL names this machine.
pub(super) fn is_local(url: &url::Url) -> bool {
    match url.host() {
        Some(url::Host::Domain(name)) => {
            let name = name.trim_end_matches('.').to_ascii_lowercase();
            name == "localhost" || name.ends_with(".localhost")
        }
        Some(url::Host::Ipv4(ip)) => ip.is_loopback() || ip.is_unspecified(),
        Some(url::Host::Ipv6(ip)) => ip.is_loopback() || ip.is_unspecified(),
        None => false,
    }
}

/// Whether the test may send to `url`: this machine, or a server `allowed`
/// names as `host` or `host:port`.
pub(super) fn permitted(url: &url::Url, allowed: &BTreeSet<String>) -> bool {
    is_local(url)
        || allowed.contains(&address(url))
        || url
            .host_str()
            .is_some_and(|host| allowed.contains(&host.to_ascii_lowercase()))
}

fn add_target(targets: &mut Vec<Target>, url: &url::Url) {
    let address = address(url);
    if !targets.iter().any(|t| t.address == address) {
        targets.push(Target {
            address,
            local: is_local(url),
        });
    }
}

/// The proxy the settings name, if they name one.
pub(super) fn proxy_of(transport: &Transport) -> Option<url::Url> {
    match &transport.proxy {
        ProxyRoute::Url { url, .. } => url::Url::parse(url).ok(),
        ProxyRoute::System | ProxyRoute::Off => None,
    }
}

/// Whether checking this line needs the response body.
fn reads_body(check: &str) -> bool {
    Check::parse(check).is_ok_and(|check| {
        let head = check.target.split(['.', '[']).next().unwrap_or_default();
        !matches!(
            head,
            "status" | "time" | "size" | "url" | "header" | "headers" | "cookie" | "cookies"
        )
    })
}

fn listed(names: &[String]) -> String {
    const SHOWN: usize = 5;
    let mut text = names
        .iter()
        .take(SHOWN)
        .cloned()
        .collect::<Vec<_>>()
        .join(", ");
    if names.len() > SHOWN {
        text.push_str(&format!(" and {} more", names.len() - SHOWN));
    }
    text
}

pub(super) fn load(executor: &Executor, options: &LoadOptions) -> Result<Loaded> {
    let workspace = &executor.workspace;
    let tree = workspace.tree()?;
    let items = if options.targets.is_empty() {
        runner::requests_in(&tree, "")?
    } else {
        runner::requests_in_all(&tree, &options.targets)?
    };
    if items.is_empty() {
        return Err(Error::Invalid("there are no requests to test".into()));
    }

    let files = executor.file_vars(options.environment.as_deref())?;
    let mut context = Context {
        environment: options.environment.clone(),
        settings: options.settings.clone(),
        no_scripts: true,
        ..Context::default()
    };
    for (name, value) in &options.vars {
        context
            .overlay
            .local
            .insert(name.clone(), Some(value.clone()));
    }
    executor.load_session(&mut context);

    let mut steps = Vec::with_capacity(items.len());
    let mut targets: Vec<Target> = Vec::new();
    let mut scripted = Vec::new();
    let mut unresolved = Vec::new();
    let mut missing = BTreeSet::new();
    // Names a capture gives a value while the test runs.
    let mut captured = BTreeSet::new();
    for item in &items {
        let request = workspace.read_request(&item.path)?;
        if request.kind != RequestKind::Http {
            return Err(Error::Invalid(format!(
                "{} is a {} request; load tests send HTTP requests only",
                item.name,
                request.kind.as_str()
            )));
        }
        let chain = workspace.folder_chain(&item.path)?;
        let effective = Effective::new(&chain, &request);
        let settings = context.settings.clone().or(effective.settings.clone());
        if settings.http_version == Some(HttpVersion::Http3) {
            return Err(Error::Invalid(format!(
                "{} uses HTTP/3, which load tests do not support; set its HTTP version to auto",
                item.name
            )));
        }
        if !effective.pre_request.is_empty() || !effective.post_response.is_empty() {
            scripted.push(item.name.clone());
        }

        let vars = var_stack(&files, &chain, &request, &context);
        let preview = prepare(
            &request,
            &effective.headers,
            &effective.auth,
            &vars,
            workspace.root(),
        );
        match preview {
            Ok(preview) => {
                missing.extend(
                    preview
                        .missing
                        .into_iter()
                        .filter(|name| !captured.contains(name)),
                );
                match url::Url::parse(&preview.outgoing.url) {
                    Ok(url) if url.host_str().is_some_and(|h| !h.contains(['{', '%'])) => {
                        add_target(&mut targets, &url);
                    }
                    _ => unresolved.push(item.name.clone()),
                }
            }
            Err(_) => unresolved.push(item.name.clone()),
        }
        // What goes through a proxy lands on it, wherever it is headed.
        let through = settings
            .proxy
            .as_ref()
            .filter(|p| !p.is_system() && !p.is_off())
            .and_then(|_| transport(&settings, &vars, workspace.root()).ok())
            .and_then(|t| proxy_of(&t));
        if let Some(proxy) = through {
            add_target(&mut targets, &proxy);
        }
        captured.extend(request.captures.keys().cloned());

        let reads_files = settings.client_cert.is_some() || settings.ca_certs.is_some();
        let transport = reads_files
            .then(|| transport(&settings, &vars, workspace.root()))
            .transpose()?;
        let keep_body =
            !request.captures.is_empty() || request.checks.iter().any(|c| reads_body(c));
        let checks_status = request
            .checks
            .iter()
            .any(|c| Check::parse(c).is_ok_and(|c| c.target == "status"));
        steps.push(Step {
            request,
            chain,
            effective,
            settings,
            transport,
            keep_body,
            checks_status,
        });
    }

    let mut warnings = Vec::new();
    if !scripted.is_empty() {
        warnings.push(format!(
            "Scripts do not run in a load test, so what they set is missing: {}. Use captures to pass values between requests.",
            listed(&scripted)
        ));
    }
    if !missing.is_empty() {
        let missing: Vec<String> = missing.into_iter().collect();
        warnings.push(format!(
            "No value for {}; it is sent as written.",
            listed(&missing)
        ));
    }
    if !unresolved.is_empty() {
        warnings.push(format!(
            "The server is not known before the test for: {}. It must be on this machine or allowed.",
            listed(&unresolved)
        ));
    }
    if steps
        .iter()
        .any(|s| matches!(s.effective.auth, Auth::Digest { .. }))
    {
        warnings
            .push("Digest authentication sends each request twice; both are timed as one.".into());
    }

    Ok(Loaded {
        plan: Plan {
            requests: items,
            targets,
            warnings,
        },
        steps,
        files,
        context,
    })
}
