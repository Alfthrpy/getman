//! `getman load`: load test requests of the workspace.

use std::collections::BTreeMap;
use std::io::Write as _;
use std::process::ExitCode;

use getman_core::execute::{Cancel, Executor};
use getman_core::load::{self, LoadEvent, LoadOptions, LoadReport, Point, Shape};

use super::Outcome;
use crate::cli::{LoadArgs, LoadReporterKind};
use crate::loads::{self, StoredLoad};
use crate::mask::Secrets;
use crate::report::About;
use crate::style::{self, BOLD, CYAN, DIM, GREEN, RED, paint};
use crate::workspaces;

/// A load profile: by the name of its file in load-profiles/, or as a path.
fn read_profile(
    workspace: &getman_core::Workspace,
    given: &str,
) -> Result<getman_core::load::Profile, String> {
    let path = std::path::Path::new(given);
    if path.is_file() {
        let text = std::fs::read_to_string(path).map_err(|e| format!("{given}: {e}"))?;
        return serde_yaml_ng::from_str(&text).map_err(|e| format!("{given}: {e}"));
    }
    workspace.read_load_profile(given).map_err(|e| {
        format!("there is no load profile {given:?} ({e}); profiles are files in load-profiles/")
    })
}

pub(crate) async fn load(args: LoadArgs) -> Outcome {
    let workspace = workspaces::find(args.workspace.workspace.as_deref())?;
    let profile = args
        .profile
        .as_deref()
        .map(|given| read_profile(&workspace, given))
        .transpose()?;
    // What the profile sets is the default; what is given here wins.
    let base = profile
        .as_ref()
        .map(getman_core::load::Profile::options)
        .unwrap_or_default();
    let wanted = if args.targets.is_empty() {
        profile
            .as_ref()
            .map(|p| p.targets.clone())
            .unwrap_or_default()
    } else {
        args.targets.clone()
    };
    let targets = wanted
        .iter()
        .map(|target| workspaces::item_path(&workspace, target))
        .collect::<Result<Vec<_>, _>>()?;
    let given_env = args
        .env
        .clone()
        .or_else(|| profile.as_ref().and_then(|p| p.environment.clone()));
    let environment = workspaces::environment(&workspace, given_env.as_deref())?;
    let mut secrets = Secrets::of(&workspace, environment.as_deref());
    secrets.learn(
        args.vars
            .iter()
            .map(|(name, value)| (name.as_str(), value.as_str())),
    );
    let options = LoadOptions {
        targets: targets.clone(),
        environment: environment.clone(),
        vars: args.vars.iter().cloned().collect(),
        vus: args.vus.unwrap_or(base.vus),
        duration: args.duration.or(base.duration),
        iterations: args.iterations.or(base.iterations),
        ramp_up: args.ramp_up.unwrap_or(base.ramp_up),
        rate: args.rate.or(base.rate),
        stages: if args.stages.is_empty() {
            base.stages
        } else {
            args.stages.clone()
        },
        cookies: !args.no_cookies && base.cookies,
        thresholds: [base.thresholds, args.thresholds.clone()].concat(),
        fail_fast: if args.no_fail_fast {
            None
        } else {
            base.fail_fast
        },
        abort_on: [base.abort_on, args.abort_on.clone()].concat(),
        abort_for: args.abort_for.unwrap_or(base.abort_for),
        settings: args.net.settings(),
        allow_hosts: args.allow_hosts.clone(),
        secrets: secrets.names().to_vec(),
        samples: None,
        notes: Vec::new(),
    };
    let show_cli = args.reporters.is_empty()
        || args
            .reporters
            .iter()
            .any(|r| r.kind == LoadReporterKind::Cli);
    let environment_name = environment.as_ref().map(|id| {
        workspace
            .read_environment(id)
            .map_or_else(|_| id.clone(), |files| files.shared.name)
    });
    let about = About {
        workspace: workspace.name(),
        targets,
        environment: environment_name,
        started: getman_core::time::now_millis(),
    };

    let executor = Executor::new(workspace.clone());
    let planned = load::plan(&executor, &options).map_err(|e| e.to_string())?;
    // The core refuses what was not allowed; this says how to allow it.
    if let Some(target) = planned
        .targets
        .iter()
        .find(|t| !t.local && !args.allow_hosts.iter().any(|h| allows(h, &t.address)))
    {
        return Err(format!(
            "{} is not on this machine. Load test only servers you may; then add --allow-host {}",
            target.address, target.address
        ));
    }

    // The stack comes up before the test and goes down after it, unless it
    // was already running.
    let mut options = options;
    let session = if args.stack {
        let session = super::stack::Session::open(&workspace, args.yes).await?;
        match session.stack.watch().await {
            Ok(watch) => {
                options.samples = Some(watch.samples());
                Some((session, Some(watch)))
            }
            Err(e) => {
                options.notes.push(e.to_string());
                Some((session, None))
            }
        }
    } else {
        None
    };

    let cancel = Cancel::new();
    {
        let cancel = cancel.clone();
        tokio::spawn(async move {
            if tokio::signal::ctrl_c().await.is_ok() {
                cancel.cancel();
            }
        });
    }
    let title = workspace.name();
    let environment_name = about.environment.clone();
    let ran = load::run(&executor, options, cancel, |mut event| {
        secrets.mask_load_event(&mut event);
        if show_cli {
            progress(&title, environment_name.as_deref(), &event);
        }
    })
    .await;
    // Stopped also when the test could not run.
    if let Some((session, watch)) = session {
        drop(watch);
        session.close().await?;
    }
    let mut report = ran.map_err(|e| e.to_string())?;
    secrets.mask_load_report(&mut report);

    if show_cli {
        summary(&report);
    }
    for reporter in &args.reporters {
        if reporter.kind != LoadReporterKind::Json {
            continue;
        }
        let stored = StoredLoad {
            id: getman_core::dynamic::uuid_v4(),
            about: about.clone(),
            report: report.clone(),
            ..StoredLoad::default()
        }
        .without_bodies();
        let text = serde_json::to_string_pretty(&stored).map_err(|e| e.to_string())?;
        match &reporter.path {
            Some(path) => {
                if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
                    std::fs::create_dir_all(parent)
                        .map_err(|e| format!("{}: {e}", parent.display()))?;
                }
                std::fs::write(path, text).map_err(|e| format!("{}: {e}", path.display()))?;
                style::note(&format!("Wrote the JSON report to {}", path.display()));
            }
            None => {
                writeln!(std::io::stdout().lock(), "{text}").map_err(|e| e.to_string())?;
            }
        }
    }
    let passed = report.passed;
    if args.save {
        let stored = StoredLoad {
            id: getman_core::dynamic::uuid_v4(),
            about,
            report,
            ..StoredLoad::default()
        };
        match loads::save(&workspace, &stored) {
            Ok(()) => {
                style::note(
                    "Kept the test in .getman/loads; the Load test view in the UI lists it",
                );
            }
            Err(e) => style::warn(&format!("the test could not be kept: {e}")),
        }
    }
    Ok(if passed {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}

/// Whether `--allow-host allowed` covers `address` (`host:port`).
fn allows(allowed: &str, address: &str) -> bool {
    let allowed = allowed.trim().to_ascii_lowercase();
    allowed == address
        || address
            .rsplit_once(':')
            .is_some_and(|(host, _)| allowed == host)
}

/// A number with thousands separated: `12,480`.
fn grouped(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

/// A latency in a narrow column.
fn latency(ms: f64) -> String {
    if ms < 10.0 {
        format!("{ms:.1} ms")
    } else {
        style::duration(ms)
    }
}

fn plural(n: u64, one: &str) -> String {
    format!("{} {one}{}", grouped(n), if n == 1 { "" } else { "s" })
}

fn describe(shape: &Shape) -> String {
    if !shape.stages.is_empty() {
        let stages = shape
            .stages
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(" ");
        return format!(
            "up to {} in {} stages: {stages}",
            plural(u64::from(shape.vus), "user"),
            shape.stages.len()
        );
    }
    let mut text = plural(u64::from(shape.vus), "user");
    if let Some(iterations) = shape.iterations {
        text.push_str(&format!(", {}", plural(iterations, "iteration")));
    }
    if let Some(duration) = shape.duration_s {
        text.push_str(&format!(" for {duration} s"));
    }
    if shape.ramp_up_s > 0.0 {
        text.push_str(&format!(", ramp-up {} s", shape.ramp_up_s));
    }
    if let Some(rate) = shape.rate {
        text.push_str(&format!(", {rate} iterations a second"));
    }
    if !shape.cookies {
        text.push_str(", no cookies");
    }
    text
}

fn row(point: &Point) {
    let failed = format!("{:>7}", grouped(point.failed));
    anstream::println!(
        "  {:>6} {:>6} {:>9} {:>9} {:>9} {:>9} {}",
        format!("{:.0} s", point.at),
        point.vus,
        format!("{:.0}", point.rps),
        latency(point.latency.p50),
        latency(point.latency.p95),
        latency(point.latency.p99),
        if point.failed > 0 {
            paint(RED, &failed)
        } else {
            failed
        }
    );
}

fn progress(title: &str, environment: Option<&str>, event: &LoadEvent) {
    match event {
        LoadEvent::Start {
            shape,
            requests,
            warnings,
        } => {
            anstream::println!(
                "{} {}{}: {} · {}",
                paint(CYAN.bold(), "getman load"),
                paint(BOLD, title),
                environment
                    .map(|e| format!(" with the {e} environment"))
                    .unwrap_or_default(),
                describe(shape),
                plural(requests.len() as u64, "request"),
            );
            for warning in warnings {
                style::warn(warning);
            }
            anstream::println!();
            anstream::println!(
                "  {}",
                paint(
                    DIM,
                    &format!(
                        "{:>6} {:>6} {:>9} {:>9} {:>9} {:>9} {:>7}",
                        "Time", "Users", "Req/s", "p50", "p95", "p99", "Failed"
                    )
                )
            );
        }
        LoadEvent::Tick { point, .. } => row(point),
        LoadEvent::Finish { .. } => {}
    }
}

fn summary(report: &LoadReport) {
    let total = &report.total;
    anstream::println!();
    for warning in report
        .warnings
        .iter()
        .filter(|w| w.contains("due but not started") || w.contains("fault"))
    {
        style::warn(warning);
    }
    anstream::println!(
        "  Requests    {} in {} · {:.1}/s · {} failed ({}%)",
        grouped(total.requests),
        style::duration(report.elapsed_s * 1000.0),
        total.rps,
        grouped(total.failed),
        total.error_rate,
    );
    let l = total.latency;
    anstream::println!(
        "  Latency     p50 {} · p90 {} · p95 {} · p99 {} · max {}",
        latency(l.p50),
        latency(l.p90),
        latency(l.p95),
        latency(l.p99),
        latency(l.max),
    );
    if !total.statuses.is_empty() {
        let statuses: Vec<String> = total
            .statuses
            .iter()
            .map(|(status, count)| {
                format!(
                    "{} × {}",
                    paint(style::status(*status), &status.to_string()),
                    grouped(*count)
                )
            })
            .collect();
        anstream::println!("  Statuses    {}", statuses.join(" · "));
    }
    let f = total.failures;
    if total.failed > 0 {
        let reasons: Vec<String> = [
            ("status", f.status),
            ("check", f.check),
            ("timeout", f.timeout),
            ("connect", f.connect),
            ("send", f.send),
            ("request", f.request),
            ("blocked", f.blocked),
        ]
        .into_iter()
        .filter(|(_, n)| *n > 0)
        .map(|(name, n)| format!("{name} {}", grouped(n)))
        .collect();
        anstream::println!("  Failures    {}", reasons.join(" · "));
    }
    anstream::println!(
        "  Received    {} over {}",
        style::size(total.bytes),
        plural(total.connections, "new connection"),
    );
    if report.per_request.len() > 1 {
        anstream::println!();
        let width = report
            .per_request
            .iter()
            .map(|r| r.name.chars().count())
            .max()
            .unwrap_or(0)
            .clamp(7, 40);
        anstream::println!(
            "  {}",
            paint(
                DIM,
                &format!(
                    "{:<width$} {:>9} {:>7} {:>9} {:>9} {:>9}",
                    "Request", "Count", "Failed", "p50", "p95", "p99"
                )
            )
        );
        for request in &report.per_request {
            anstream::println!(
                "  {:<width$} {:>9} {:>7} {:>9} {:>9} {:>9}",
                request.name,
                grouped(request.requests),
                grouped(request.failed),
                latency(request.latency.p50),
                latency(request.latency.p95),
                latency(request.latency.p99),
            );
        }
    }
    usage(report);
    failures(report);
    if !report.thresholds.is_empty() {
        anstream::println!();
        for threshold in &report.thresholds {
            let mark = if threshold.passed {
                paint(GREEN, "✓")
            } else {
                paint(RED, "✗")
            };
            let actual = threshold
                .actual
                .map_or_else(|| "nothing measured".into(), |a| format!("was {a}"));
            anstream::println!("  {mark} {}  {}", threshold.threshold, paint(DIM, &actual));
        }
    }
    if let Some(broke) = &report.breakpoint {
        anstream::println!();
        anstream::println!(
            "  {}",
            paint(
                RED,
                &format!(
                    "Went past {} from {:.0} s, with {} busy.",
                    broke.threshold,
                    broke.at_s,
                    plural(broke.vus as u64, "user")
                )
            )
        );
    }
    anstream::println!();
    if let Some(stopped) = &report.stopped {
        anstream::println!("  {}", paint(RED.bold(), &format!("Stopped: {stopped}.")));
    } else if report.passed {
        anstream::println!("  {}", paint(GREEN.bold(), "Passed."));
    } else {
        anstream::println!("  {}", paint(RED.bold(), "Failed."));
    }
}

/// One line of a response's body, short enough to read.
fn one_line(body: &str) -> String {
    const SHOWN: usize = 160;
    let line = body.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.chars().count() > SHOWN {
        format!("{}…", line.chars().take(SHOWN).collect::<String>())
    } else {
        line
    }
}

/// Each sort of failure, how often it happened and an example.
fn failures(report: &LoadReport) {
    const SHOWN: usize = 8;
    if report.failures.is_empty() {
        return;
    }
    anstream::println!();
    for failure in report.failures.iter().take(SHOWN) {
        anstream::println!(
            "  {} {} × {}: {}",
            paint(RED, "✗"),
            grouped(failure.count),
            failure.request,
            failure.message
        );
        if !failure.url.is_empty() {
            anstream::println!(
                "      {}",
                paint(DIM, &format!("{} {}", failure.method, failure.url))
            );
        }
        if let Some(body) = &failure.body {
            anstream::println!("      {}", paint(DIM, &one_line(body)));
        }
    }
    let more = report.failures.len().saturating_sub(SHOWN);
    if more > 0 || report.other_failures > 0 {
        style::note(&format!(
            "  {more} more sorts of failure are in the report; {} failures are of sorts not told apart.",
            grouped(report.other_failures)
        ));
    }
}

/// What a service used over a test.
#[derive(Debug, Default, PartialEq)]
struct Usage {
    cpu_peak: f64,
    cpu_limit: Option<f64>,
    memory_peak: u64,
    memory_limit: Option<u64>,
    /// The average share of time the CPU limit held it back.
    throttled: Option<f64>,
    oom_killed: bool,
}

fn usage_of(series: &[Point]) -> BTreeMap<&str, Usage> {
    let mut services: BTreeMap<&str, (Usage, Vec<f64>)> = BTreeMap::new();
    for sample in series.iter().flat_map(|p| &p.containers) {
        let (usage, throttled) = services.entry(&sample.service).or_default();
        usage.cpu_peak = usage.cpu_peak.max(sample.cpus);
        usage.memory_peak = usage.memory_peak.max(sample.memory);
        usage.cpu_limit = sample.cpu_limit.or(usage.cpu_limit);
        usage.memory_limit = sample.memory_limit.or(usage.memory_limit);
        usage.oom_killed |= sample.oom_killed;
        throttled.extend(sample.throttled);
    }
    services
        .into_iter()
        .map(|(name, (mut usage, throttled))| {
            #[allow(clippy::cast_precision_loss)]
            let count = throttled.len() as f64;
            usage.throttled = (count > 0.0).then(|| throttled.iter().sum::<f64>() / count);
            (name, usage)
        })
        .collect()
}

/// Memory counted as limits are written: `256 MB` is `256m`.
#[allow(clippy::cast_precision_loss)]
fn memory(bytes: u64) -> String {
    let mib = bytes as f64 / f64::from(1 << 20);
    if mib < 1024.0 {
        format!("{mib:.0} MB")
    } else {
        format!("{:.1} GB", mib / 1024.0)
    }
}

fn usage(report: &LoadReport) {
    let services = usage_of(&report.series);
    if services.is_empty() {
        return;
    }
    anstream::println!();
    let width = services
        .keys()
        .map(|n| n.chars().count())
        .max()
        .unwrap_or(0);
    for (name, used) in services {
        let of = |limit: Option<String>| limit.map(|l| format!(" of {l}")).unwrap_or_default();
        let mut line = format!(
            "  {name:<width$}  CPU peak {:.2}{} · memory peak {}{}",
            used.cpu_peak,
            of(used.cpu_limit.map(|l| l.to_string())),
            memory(used.memory_peak),
            of(used.memory_limit.map(memory)),
        );
        if let Some(throttled) = used.throttled {
            line.push_str(&format!(" · held back {throttled:.0}% of the time"));
        }
        if used.oom_killed {
            line.push_str(&format!(" · {}", paint(RED, "killed: out of memory")));
        }
        anstream::println!("{line}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn usage_is_summed_up_by_service() {
        use getman_core::load::ServiceSample;
        let point = |cpus: f64, memory: u64, throttled: f64| Point {
            containers: vec![ServiceSample {
                service: "api".into(),
                cpus,
                cpu_limit: Some(0.5),
                memory,
                memory_limit: None,
                throttled: Some(throttled),
                oom_killed: false,
            }],
            ..Point::default()
        };
        let series = [
            point(0.2, 300, 0.0),
            point(0.5, 200, 60.0),
            Point::default(),
        ];
        assert_eq!(
            usage_of(&series)["api"],
            Usage {
                cpu_peak: 0.5,
                cpu_limit: Some(0.5),
                memory_peak: 300,
                memory_limit: None,
                throttled: Some(30.0),
                oom_killed: false,
            }
        );
        assert!(usage_of(&[]).is_empty());
    }

    #[test]
    fn figures_read_well() {
        assert_eq!(grouped(7), "7");
        assert_eq!(grouped(12_480), "12,480");
        assert_eq!(grouped(1_000_000), "1,000,000");
        assert_eq!(latency(1.25), "1.2 ms");
        assert_eq!(one_line("{\n  \"a\": 1\n}"), "{ \"a\": 1 }");
        assert_eq!(one_line(&"x".repeat(200)).chars().count(), 161);
        assert_eq!(memory(256 << 20), "256 MB");
        assert_eq!(memory(3 << 29), "1.5 GB");
        assert_eq!(latency(214.4), "214 ms");
        assert_eq!(plural(1, "user"), "1 user");
        assert!(allows("API.test", "api.test:443"));
        assert!(allows("api.test:443", "api.test:443"));
        assert!(!allows("api.test:80", "api.test:443"));
    }
}
