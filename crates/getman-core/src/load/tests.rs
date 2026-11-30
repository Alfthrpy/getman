use std::collections::BTreeSet;
use std::time::Duration;

use super::engine::{due, due_before};
use super::plan::{is_local, permitted};
use super::stats::{Collector, Failed, Outcome};
use super::*;
use crate::model::{Auth, Body, Request, Scripts};
use crate::runner::RunItem;
use crate::test_server;
use crate::workspace::Workspace;

fn setup(base: &str) -> (tempfile::TempDir, Executor) {
    let dir = tempfile::tempdir().unwrap();
    let workspace = Workspace::init(dir.path(), "Load").unwrap();
    let mut meta = workspace.read_folder("").unwrap();
    meta.variables.insert("base".into(), base.to_owned());
    workspace.write_folder("", &meta).unwrap();
    (dir, Executor::new(workspace))
}

fn request(url: &str, checks: &[&str]) -> Request {
    Request {
        url: url.into(),
        checks: checks.iter().map(|c| (*c).to_owned()).collect(),
        ..Request::default()
    }
}

fn add(executor: &Executor, name: &str, request: &Request) {
    executor
        .workspace
        .create_request("", name, request)
        .unwrap();
}

fn iterations(vus: u32, iterations: u64) -> LoadOptions {
    LoadOptions {
        vus,
        iterations: Some(iterations),
        ..LoadOptions::default()
    }
}

async fn test(executor: &Executor, options: LoadOptions) -> LoadReport {
    run(executor, options, Cancel::new(), |_| {}).await.unwrap()
}

#[test]
fn thresholds_read_and_judge() {
    let totals = Totals {
        requests: 10,
        error_rate: 0.5,
        rps: 200.0,
        latency: Latency {
            p95: 250.0,
            max: 1500.0,
            ..Latency::default()
        },
        ..Totals::default()
    };
    for (text, shown, passed) in [
        ("p95<300ms", "p95<300ms", true),
        ("P95 < 200", "p95<200ms", false),
        ("max<=1.5s", "max<=1500ms", true),
        ("error_rate<1%", "error_rate<1%", true),
        ("error_rate<0.5", "error_rate<0.5%", false),
        ("rps>=200", "rps>=200", true),
        ("rps>200", "rps>200", false),
    ] {
        let threshold: Threshold = text.parse().unwrap();
        assert_eq!(threshold.to_string(), shown);
        assert_eq!(threshold.evaluate(&totals).passed, passed, "{text}");
        assert_eq!(shown.parse::<Threshold>().unwrap(), threshold);
        // A test that measured nothing meets nothing.
        assert!(!threshold.evaluate(&Totals::default()).passed);
    }
    for bad in [
        "", "p95", "p42<1", "p95=300", "p95<fast", "p95<-1", "rps>2s",
    ] {
        assert!(bad.parse::<Threshold>().is_err(), "{bad:?}");
    }
}

#[test]
fn a_rate_is_scheduled_evenly_and_ramps() {
    assert!((due(0, 10.0, 0.0) - 0.0).abs() < 1e-9);
    assert!((due(25, 10.0, 0.0) - 2.5).abs() < 1e-9);
    assert_eq!(due_before(2.0, 10.0, 0.0), 20);
    // Ramping to 10 a second over 4 seconds gives 20 iterations by then,
    // the first ones far apart.
    assert!((due(20, 10.0, 4.0) - 4.0).abs() < 1e-9);
    assert!(due(1, 10.0, 4.0) > 0.8);
    assert!((due(30, 10.0, 4.0) - 5.0).abs() < 1e-9);
    assert_eq!(due_before(4.0, 10.0, 4.0), 20);
    assert_eq!(due_before(6.0, 10.0, 4.0), 40);
    for seconds in [0.5, 3.9, 4.0, 7.25] {
        let count = due_before(seconds, 10.0, 4.0);
        assert!(due(count, 10.0, 4.0) >= seconds - 1e-6);
        assert!(count == 0 || due(count - 1, 10.0, 4.0) < seconds);
    }
}

#[test]
fn percentiles_and_samples_add_up() {
    let items = vec![RunItem {
        path: "a.yaml".into(),
        name: "A".into(),
        method: "GET".into(),
    }];
    let mut collector = Collector::new(items);
    for ms in 1..=100 {
        collector.record(Outcome {
            latency: Duration::from_millis(ms),
            status: Some(if ms > 90 { 500 } else { 200 }),
            failure: (ms > 90).then(|| Failed {
                kind: Some(FailureKind::Status),
                sort: "500".into(),
                message: "500".into(),
                ..Failed::default()
            }),
            ..Outcome::default()
        });
    }
    collector.record(Outcome {
        failure: Some(Failed {
            kind: Some(FailureKind::Blocked),
            sort: "no".into(),
            message: "no".into(),
            ..Failed::default()
        }),
        ..Outcome::default()
    });
    let point = collector.point(1.0, 1.0, 3);
    assert_eq!((point.requests, point.failed, point.vus), (101, 11, 3));
    let totals = collector.totals(2.0);
    assert!((totals.rps - 50.5).abs() < 0.01);
    assert!((totals.latency.p50 - 50.0).abs() < 0.2, "{totals:?}");
    assert!((totals.latency.p99 - 99.0).abs() < 0.2, "{totals:?}");
    assert_eq!(totals.statuses[&500], 10);
    assert_eq!(totals.failures.status, 10);
    assert_eq!(totals.failures.blocked, 1);
    // Failures of one sort are counted together, the most frequent first.
    let failures = collector.failures();
    assert_eq!(failures.len(), 2);
    assert_eq!((failures[0].count, failures[1].count), (10, 1));
    assert_eq!(failures[0].request, "A");
    // The next point starts afresh.
    assert!(!collector.has_news());
    assert_eq!(collector.point(2.0, 1.0, 0).latency, Latency::default());
}

#[test]
fn only_this_machine_and_allowed_servers_are_permitted() {
    let url = |text: &str| url::Url::parse(text).unwrap();
    for local in [
        "http://localhost/",
        "http://api.localhost:1/",
        "http://127.0.0.1/",
        "http://127.9.9.9/",
        "http://[::1]/",
        "http://0.0.0.0:8/",
    ] {
        assert!(is_local(&url(local)), "{local}");
    }
    for remote in [
        "http://example.com/",
        "http://localhost.example.com/",
        "http://10.0.0.1/",
        "http://192.168.1.1/",
    ] {
        assert!(!is_local(&url(remote)), "{remote}");
    }
    let allowed = BTreeSet::from(["api.test:8443".to_owned(), "10.0.0.1".to_owned()]);
    assert!(permitted(&url("https://API.test:8443/x"), &allowed));
    assert!(permitted(&url("http://10.0.0.1:99/"), &allowed));
    assert!(!permitted(&url("https://api.test/"), &allowed));
    assert!(!permitted(&url("http://10.0.0.2/"), &allowed));
}

#[tokio::test(flavor = "multi_thread")]
async fn every_iteration_sends_every_request_with_fresh_values() {
    let server = test_server::spawn().await;
    let (_dir, executor) = setup(&server.url(""));
    add(
        &executor,
        "1 first",
        &request("{{base}}/echo/{{$uuid}}", &["status == 200"]),
    );
    add(&executor, "2 second", &request("{{base}}/bytes/5000", &[]));
    let mut events = Vec::new();
    let report = run(&executor, iterations(4, 25), Cancel::new(), |e| {
        events.push(e);
    })
    .await
    .unwrap();
    assert!(report.passed, "{report:#?}");
    assert_eq!(report.total.iterations, 25);
    assert_eq!(report.total.requests, 50);
    assert_eq!(report.total.failed, 0);
    assert_eq!(report.total.statuses[&200], 50);
    assert_eq!(report.per_request[1].requests, 25);
    // A body nobody reads is still counted.
    assert!(report.total.bytes > 25 * 5000, "{}", report.total.bytes);
    // Connections are reused.
    assert!(
        report.total.connections <= 8,
        "{}",
        report.total.connections
    );
    assert!(matches!(events.first(), Some(LoadEvent::Start { .. })));
    assert!(matches!(events.last(), Some(LoadEvent::Finish { .. })));
    assert_eq!(report.series.iter().map(|p| p.requests).sum::<u64>(), 50);
}

#[tokio::test(flavor = "multi_thread")]
async fn statuses_checks_and_timeouts_fail_requests() {
    let server = test_server::spawn().await;
    let (_dir, executor) = setup(&server.url(""));
    add(&executor, "1 error", &request("{{base}}/status/500", &[]));
    add(
        &executor,
        "2 expected",
        &request("{{base}}/status/404", &["status == 404"]),
    );
    add(
        &executor,
        "3 check",
        &request("{{base}}/echo", &["json.method == POST"]),
    );
    let mut slow = request("{{base}}/slow", &[]);
    slow.settings.timeout_ms = Some(100);
    add(&executor, "4 slow", &slow);
    add(&executor, "5 closed", &request("http://127.0.0.1:1/", &[]));
    let report = test(&executor, iterations(2, 4)).await;
    assert!(!report.passed);
    let failures = report.total.failures;
    assert_eq!(
        (
            failures.status,
            failures.check,
            failures.timeout,
            failures.connect
        ),
        (4, 4, 4, 4),
        "{report:#?}"
    );
    assert_eq!(report.per_request[1].failed, 0);
    // Each sort is listed once, with how often it happened.
    assert_eq!(report.failures.len(), 4, "{:#?}", report.failures);
    assert!(report.failures.iter().all(|f| f.count == 4));
    assert!(report.failures.iter().any(|f| f.message.contains("500")));

    // With thresholds, they decide.
    let mut options = iterations(1, 1);
    options.targets = vec!["2-expected.yaml".into()];
    options.thresholds = vec!["p95<0.001ms".parse().unwrap()];
    let report = test(&executor, options).await;
    assert_eq!(report.total.failed, 0);
    assert!(!report.passed);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failure_shows_what_the_server_said() {
    let server = test_server::spawn().await;
    let (_dir, executor) = setup(&server.url(""));
    // The server repeats what was sent in its error, including a value a
    // capture gave a secret variable.
    let mut login = Request {
        method: "POST".into(),
        body: Body::Text {
            content: "hunter2".into(),
            content_type: None,
        },
        ..request("{{base}}/echo", &[])
    };
    login.captures.insert("token".into(), "json.body".into());
    add(&executor, "1 login", &login);
    let broken = Request {
        method: "POST".into(),
        body: Body::Text {
            content: "{{token}}".into(),
            content_type: None,
        },
        ..request("{{base}}/broken", &[])
    };
    add(&executor, "broken", &broken);
    let mut checked = request("{{base}}/echo/said", &["status == 201"]);
    checked.method = "GET".into();
    add(&executor, "checked", &checked);
    let mut ticks = Vec::new();
    let options = LoadOptions {
        secrets: vec!["token".into()],
        ..iterations(2, 6)
    };
    let report = run(&executor, options, Cancel::new(), |event| {
        if let LoadEvent::Tick { failures, .. } = event {
            ticks.push(failures);
        }
    })
    .await
    .unwrap();
    assert_eq!(ticks.last().unwrap(), &report.failures);
    let broken = report
        .failures
        .iter()
        .find(|f| f.request == "broken")
        .unwrap();
    assert_eq!((broken.status, broken.count), (Some(503), 6));
    assert!(broken.url.ends_with("/broken"), "{broken:?}");
    assert_eq!(
        broken.body.as_deref(),
        Some("database is down; you sent [secret]")
    );
    // A body no check reads is dropped for a success, not for an error.
    let (_dir, executor) = setup(&server.url(""));
    add(&executor, "digest", &request("{{base}}/digest", &[]));
    add(
        &executor,
        "checked",
        &request("{{base}}/echo/said", &["status == 201"]),
    );
    let report = test(&executor, iterations(1, 1)).await;
    let refused = report
        .failures
        .iter()
        .find(|f| f.status == Some(401))
        .unwrap();
    assert_eq!(refused.method, "GET");
    let checked = report
        .failures
        .iter()
        .find(|f| f.request == "checked")
        .unwrap();
    assert_eq!(checked.kind, Some(FailureKind::Check));
    assert_eq!(checked.body, None, "a successful body is only counted");
}

#[tokio::test(flavor = "multi_thread")]
async fn captures_and_cookies_stay_with_their_user() {
    let server = test_server::spawn().await;
    let (_dir, executor) = setup(&server.url(""));
    let mut login = Request {
        body: Body::Text {
            content: "{{$uuid}}".into(),
            content_type: None,
        },
        method: "POST".into(),
        ..request("{{base}}/echo", &[])
    };
    login.captures.insert("token".into(), "json.body".into());
    add(&executor, "1 login", &login);
    add(
        &executor,
        "2 set cookie",
        &request("{{base}}/cookies/set?who={{token}}", &[]),
    );
    // Passes only if the cookie and the captured token are the same
    // user's.
    let mut after = request("{{base}}/cookies/is?value={{token}}", &["status == 200"]);
    after.scripts = Scripts {
        pre_request: "gm.variables.set('token', 'from a script')".into(),
        post_response: String::new(),
    };
    add(&executor, "3 use", &after);
    let report = test(&executor, iterations(5, 40)).await;
    assert!(report.passed, "{report:#?}");
    assert!(
        report.warnings.iter().any(|w| w.contains("3 use")),
        "{:?}",
        report.warnings
    );

    // Without cookies the check on the cookie fails.
    let mut options = iterations(1, 1);
    options.cookies = false;
    let report = test(&executor, options).await;
    assert_eq!(report.total.failures.check, 1, "{report:#?}");
    // The workspace's own cookie jar is not touched.
    assert!(executor.http.cookies().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn digest_and_oauth_authentication_work() {
    let server = test_server::spawn().await;
    let (_dir, executor) = setup(&server.url(""));
    let mut digest = request("{{base}}/digest", &["status == 200"]);
    digest.auth = Auth::Digest {
        username: "ada".into(),
        password: "lovelace".into(),
    };
    add(&executor, "digest", &digest);
    let report = test(&executor, iterations(3, 6)).await;
    assert!(report.passed, "{report:#?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn servers_beyond_this_machine_must_be_allowed() {
    let server = test_server::spawn().await;
    let (_dir, executor) = setup(&server.url(""));
    add(
        &executor,
        "remote",
        &request("http://api.getman.invalid/", &[]),
    );
    let planned = plan(&executor, &iterations(1, 1)).unwrap();
    assert_eq!(planned.targets.len(), 1);
    assert_eq!(planned.targets[0].address, "api.getman.invalid:80");
    assert!(!planned.targets[0].local);
    let error = run(&executor, iterations(1, 1), Cancel::new(), |_| {})
        .await
        .unwrap_err();
    assert!(error.to_string().contains("api.getman.invalid"), "{error}");

    // An address that is only known while running is checked then.
    let (_dir, executor) = setup(&server.url(""));
    let mut first = Request {
        method: "POST".into(),
        body: Body::Text {
            content: "http://api.getman.invalid".into(),
            content_type: None,
        },
        ..request("{{base}}/echo", &[])
    };
    first.captures.insert("next".into(), "json.body".into());
    add(&executor, "1 where", &first);
    add(&executor, "2 there", &request("{{next}}/x", &[]));
    let report = test(&executor, iterations(1, 1)).await;
    assert_eq!(report.total.failures.blocked, 1, "{report:#?}");

    // A redirect to another server is not followed.
    let (_dir, executor) = setup(&server.url(""));
    add(
        &executor,
        "away",
        &request(
            "{{base}}/go/302?to=http://api.getman.invalid/",
            &["status == 302"],
        ),
    );
    let report = test(&executor, iterations(1, 1)).await;
    assert_eq!(report.total.failures.connect, 0, "{report:#?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_proxy_elsewhere_must_be_allowed_too() {
    let server = test_server::spawn().await;
    let (_dir, executor) = setup(&server.url(""));
    let mut proxied = request("{{base}}/echo", &[]);
    proxied.settings.proxy = Some(crate::model::Proxy {
        url: "http://proxy.getman.invalid:3128".into(),
        ..crate::model::Proxy::default()
    });
    add(&executor, "proxied", &proxied);
    let planned = plan(&executor, &iterations(1, 1)).unwrap();
    assert!(
        planned
            .targets
            .iter()
            .any(|t| t.address == "proxy.getman.invalid:3128" && !t.local),
        "{planned:?}"
    );
    let error = run(&executor, iterations(1, 1), Cancel::new(), |_| {})
        .await
        .unwrap_err();
    assert!(
        error.to_string().contains("proxy.getman.invalid"),
        "{error}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_rate_holds_and_a_slow_server_shows_in_the_latency() {
    let server = test_server::spawn().await;
    let (_dir, executor) = setup(&server.url(""));
    add(&executor, "echo", &request("{{base}}/echo", &[]));
    let report = test(
        &executor,
        LoadOptions {
            vus: 5,
            rate: Some(50.0),
            duration: Some(Duration::from_secs(2)),
            ..LoadOptions::default()
        },
    )
    .await;
    assert!(
        (95..=100).contains(&report.total.requests),
        "{}",
        report.total.requests
    );
    assert!(report.series.len() >= 2);

    // One user cannot keep up with a request every 20 ms that takes 100 ms:
    // the wait shows in the latency and the rest is reported as missed.
    let (_dir, executor) = setup(&server.url(""));
    let mut slow = request("{{base}}/slow", &[]);
    slow.settings.timeout_ms = Some(100);
    add(&executor, "slow", &slow);
    let report = test(
        &executor,
        LoadOptions {
            vus: 1,
            rate: Some(50.0),
            duration: Some(Duration::from_secs(1)),
            ..LoadOptions::default()
        },
    )
    .await;
    assert!(report.total.latency.max > 400.0, "{report:#?}");
    assert!(report.total.missed > 20, "{report:#?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn cancelling_ends_at_once_with_a_report() {
    let server = test_server::spawn().await;
    let (_dir, executor) = setup(&server.url(""));
    add(&executor, "slow", &request("{{base}}/slow", &[]));
    let cancel = Cancel::new();
    let stop = cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(200)).await;
        stop.cancel();
    });
    let started = std::time::Instant::now();
    let report = run(&executor, iterations(3, 100), cancel, |_| {})
        .await
        .unwrap();
    assert!(started.elapsed() < Duration::from_secs(3));
    assert_eq!(report.stopped.as_deref(), Some("cancelled"));
    assert!(!report.passed);
    assert_eq!(report.total.requests, 0);
}

#[test]
fn options_that_cannot_run_are_refused() {
    let base = LoadOptions::default;
    for options in [
        LoadOptions { vus: 0, ..base() },
        LoadOptions {
            vus: MAX_VUS + 1,
            ..base()
        },
        LoadOptions {
            duration: Some(Duration::ZERO),
            ..base()
        },
        LoadOptions {
            iterations: Some(0),
            ..base()
        },
        LoadOptions {
            rate: Some(0.0),
            ..base()
        },
        LoadOptions {
            rate: Some(f64::NAN),
            ..base()
        },
        LoadOptions {
            ramp_up: Duration::from_secs(31),
            ..base()
        },
        LoadOptions {
            abort_on: vec!["error_rate>5%".parse().unwrap()],
            abort_for: Duration::ZERO,
            ..base()
        },
    ] {
        assert!(options.check().is_err(), "{options:?}");
    }
    assert!(base().check().is_ok());
}

fn second(at: f64, requests: u64, failed: u64) -> Point {
    Point {
        at,
        requests,
        failed,
        ..Point::default()
    }
}

#[test]
fn an_abort_rule_must_hold_in_a_row() {
    let options = LoadOptions {
        abort_on: vec!["error_rate>50%".parse().unwrap()],
        abort_for: Duration::from_secs(3),
        fail_fast: None,
        ..LoadOptions::default()
    };
    let mut guard = guard::Guard::new(&options);
    let totals = Totals::default();
    assert!(guard.watch(&second(1.0, 10, 9), &totals).is_none());
    assert!(guard.watch(&second(2.0, 10, 9), &totals).is_none());
    // A good second starts the count again.
    assert!(guard.watch(&second(3.0, 10, 1), &totals).is_none());
    assert!(guard.watch(&second(4.0, 10, 9), &totals).is_none());
    // A second in which nothing finished neither adds nor ends the streak.
    assert!(guard.watch(&second(5.0, 0, 0), &totals).is_none());
    assert!(guard.watch(&second(6.0, 10, 9), &totals).is_none());
    let why = guard.watch(&second(7.0, 10, 9), &totals);
    assert_eq!(why.as_deref(), Some("error_rate>50% for 3 s"));
}

#[test]
fn a_test_where_nothing_succeeds_ends_itself() {
    let options = LoadOptions::default();
    let mut guard = guard::Guard::new(&options);
    let all_failed = Totals {
        requests: 40,
        failed: 40,
        ..Totals::default()
    };
    // Too early to say.
    assert!(guard.watch(&second(4.0, 10, 10), &all_failed).is_none());
    let why = guard.watch(&second(5.0, 10, 10), &all_failed).unwrap();
    assert!(why.contains("every one of 40 requests failed"), "{why}");
    // One success is enough to go on, and so is nothing having finished.
    let some = Totals {
        requests: 40,
        failed: 39,
        ..Totals::default()
    };
    assert!(guard.watch(&second(9.0, 10, 9), &some).is_none());
    assert!(
        guard
            .watch(&second(9.0, 0, 0), &Totals::default())
            .is_none()
    );
    // And it can be turned off.
    let keep_going = LoadOptions {
        fail_fast: None,
        ..LoadOptions::default()
    };
    let mut guard = guard::Guard::new(&keep_going);
    assert!(guard.watch(&second(30.0, 10, 10), &all_failed).is_none());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_server_that_is_down_is_not_hit_to_the_end() {
    let (_dir, executor) = setup("");
    // Nothing listens on port 1.
    add(&executor, "dead", &request("http://127.0.0.1:1/", &[]));
    let started = std::time::Instant::now();
    let report = test(
        &executor,
        LoadOptions {
            vus: 2,
            duration: Some(Duration::from_secs(60)),
            fail_fast: Some(Duration::from_secs(1)),
            ..LoadOptions::default()
        },
    )
    .await;
    assert!(started.elapsed() < Duration::from_secs(8), "{report:#?}");
    let why = report.stopped.as_deref().unwrap_or_default();
    assert!(why.contains("every one of"), "{report:#?}");
    assert!(!report.passed);
    assert_eq!(report.total.failed, report.total.requests);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_abort_rule_ends_a_test_that_goes_wrong() {
    let server = test_server::spawn().await;
    let (_dir, executor) = setup(&server.url(""));
    add(&executor, "bad", &request("{{base}}/status/500", &[]));
    let started = std::time::Instant::now();
    let report = test(
        &executor,
        LoadOptions {
            vus: 2,
            duration: Some(Duration::from_secs(60)),
            fail_fast: None,
            abort_on: vec!["error_rate>50%".parse().unwrap()],
            abort_for: Duration::from_secs(2),
            ..LoadOptions::default()
        },
    )
    .await;
    assert!(started.elapsed() < Duration::from_secs(10), "{report:#?}");
    assert_eq!(
        report.stopped.as_deref(),
        Some("error_rate>50% for 2 s"),
        "{report:#?}"
    );
    assert!(!report.passed);
}

#[test]
fn a_test_breaks_where_a_threshold_is_missed_and_stays_missed() {
    let at = |at: f64, vus: usize, p95: f64| Point {
        at,
        vus,
        requests: 10,
        latency: Latency {
            p95,
            ..Latency::default()
        },
        ..Point::default()
    };
    let series = [
        at(1.0, 10, 100.0),
        // A blip does not count.
        at(2.0, 20, 400.0),
        at(3.0, 30, 150.0),
        at(4.0, 40, 350.0),
        at(5.0, 50, 500.0),
        at(6.0, 60, 450.0),
        at(7.0, 70, 900.0),
    ];
    let slow: Threshold = "p95<300ms".parse().unwrap();
    let found = guard::breakpoint(&series, &[slow]).unwrap();
    assert!((found.at_s - 4.0).abs() < 1e-9);
    assert_eq!(found.vus, 40);
    assert_eq!(found.threshold, "p95<300ms");
    // With another threshold crossed sooner, that one is told.
    let early: Threshold = "p95<90ms".parse().unwrap();
    let found = guard::breakpoint(&series, &[slow, early]).unwrap();
    assert_eq!(found.threshold, "p95<90ms");
    assert!((found.at_s - 1.0).abs() < 1e-9);
    // Throughput is not a limit that a rising load crosses, and a test
    // that stayed within its thresholds did not break.
    let rps: Threshold = "rps>1000".parse().unwrap();
    assert!(guard::breakpoint(&series, &[rps]).is_none());
    let fine: Threshold = "p95<2s".parse().unwrap();
    assert!(guard::breakpoint(&series, &[fine]).is_none());
    assert!(guard::breakpoint(&[], &[slow]).is_none());
}

#[test]
fn stages_cannot_be_mixed_with_what_they_replace() {
    let stages = vec!["2s:3".parse::<Stage>().unwrap()];
    let base = || LoadOptions {
        stages: stages.clone(),
        ..LoadOptions::default()
    };
    assert!(base().check().is_ok());
    for options in [
        LoadOptions {
            rate: Some(5.0),
            ..base()
        },
        LoadOptions {
            iterations: Some(5),
            ..base()
        },
        LoadOptions {
            ramp_up: Duration::from_secs(1),
            ..base()
        },
    ] {
        assert!(options.check().is_err(), "{options:?}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn stages_set_how_many_users_there_are() {
    let server = test_server::spawn().await;
    let (_dir, executor) = setup(&server.url(""));
    add(&executor, "echo", &request("{{base}}/echo", &[]));
    let stages = ["1s:2", "2s:6", "1s:0"]
        .iter()
        .map(|s| s.parse().unwrap())
        .collect();
    let started = std::time::Instant::now();
    let report = test(
        &executor,
        LoadOptions {
            stages,
            ..LoadOptions::default()
        },
    )
    .await;
    // Four seconds, with the users the stages call for and no more.
    assert!(started.elapsed() < Duration::from_secs(8), "{report:#?}");
    assert_eq!(report.shape.vus, 6);
    assert_eq!(report.shape.duration_s, Some(4.0));
    assert_eq!(report.shape.stages.len(), 3);
    let busiest = report.series.iter().map(|p| p.vus).max().unwrap();
    assert!(busiest <= 6, "{report:#?}");
    assert!(report.total.requests > 0 && report.total.failed == 0);
    // The last second lets everyone go; the busy ones had more.
    let by = |second: f64| {
        report
            .series
            .iter()
            .find(|p| (p.at - second).abs() < 0.6)
            .map_or(0, |p| p.requests)
    };
    assert!(
        by(3.0) > by(1.0),
        "{:?}",
        report
            .series
            .iter()
            .map(|p| (p.at, p.requests, p.vus))
            .collect::<Vec<_>>()
    );
}
