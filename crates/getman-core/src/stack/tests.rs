use std::fs;

use indexmap::IndexMap;
use serde_json::json;

use super::compose::{Model, override_yaml, warnings};
use super::config::{boundary, compose_files};
use super::stats::Meter;
use super::*;

fn memory(text: &str) -> Memory {
    text.parse().unwrap()
}

fn limit(cpus: Option<f64>, amount: Option<&str>) -> Limit {
    Limit {
        cpus,
        memory: amount.map(memory),
    }
}

#[test]
fn memory_reads_and_writes_as_compose_does() {
    for (written, bytes, shown) in [
        ("512m", 536_870_912, "512m"),
        ("512MB", 536_870_912, "512m"),
        ("1.5g", 1_610_612_736, "1536m"),
        ("2 GiB", 2_147_483_648, "2g"),
        ("268435456", 268_435_456, "256m"),
        ("1000", 1000, "1000b"),
    ] {
        let parsed = memory(written);
        assert_eq!(parsed.bytes(), bytes, "{written}");
        assert_eq!(parsed.to_string(), shown, "{written}");
        assert_eq!(memory(shown), parsed);
    }
    for bad in ["", "m", "12t", "-1g", "1..5g", "lots"] {
        assert!(bad.parse::<Memory>().is_err(), "{bad:?}");
    }
}

#[test]
fn limit_changes_parse_and_apply() {
    let change: LimitChange = "api=cpus:1.5,mem:512m".parse().unwrap();
    assert_eq!(change.service, "api");
    assert_eq!(change.limit, Some(limit(Some(1.5), Some("512m"))));

    let mut config = StackConfig::default();
    config.apply(&change);
    // A change keeps what it does not name.
    config.apply(&"api=memory:1g".parse().unwrap());
    assert_eq!(config.services["api"], limit(Some(1.5), Some("1g")));
    config.apply(&"api=none".parse().unwrap());
    assert!(config.services.is_empty());

    for bad in [
        "api",
        "=cpus:1",
        "api=",
        "api=cpus",
        "api=cpus:x",
        "api=disk:1g",
        "api=cpus:0",
        // A number without a unit is bytes, which is surely a mistake.
        "api=mem:512",
    ] {
        assert!(bad.parse::<LimitChange>().is_err(), "{bad:?}");
    }
}

#[test]
fn settings_are_saved_in_the_state_directory() {
    let dir = tempfile::tempdir().unwrap();
    let stack = Stack::new(Workspace::init(dir.path(), "Shop").unwrap());
    assert_eq!(stack.config().unwrap(), StackConfig::default());

    let mut config = StackConfig {
        ready: "http://localhost:8080/health".into(),
        ..StackConfig::default()
    };
    config.apply(&"api=cpus:1,mem:512m".parse().unwrap());
    stack.save_config(&config).unwrap();
    assert_eq!(stack.config().unwrap(), config);
    let text = fs::read_to_string(dir.path().join(".getman/stack.yaml")).unwrap();
    assert!(text.contains("memory: 512m"), "{text}");
    assert!(!text.contains("compose"), "defaults are left out: {text}");
    assert!(dir.path().join(".getman/.gitignore").exists());

    // A misspelled key is an error, not a limit silently left unset.
    fs::write(
        dir.path().join(".getman/stack.yaml"),
        "services:\n  api:\n    cpu: 1\n",
    )
    .unwrap();
    assert!(stack.config().is_err());
}

fn described(project: &str) -> String {
    json!({
        "name": project,
        "services": {
            "db": {
                "image": "postgres",
                "mem_reservation": "1073741824",
                "deploy": { "resources": {
                    "limits": { "cpus": 4, "memory": "2147483648" },
                    "reservations": { "cpus": "2", "memory": "1073741824" },
                } },
                "volumes": [
                    { "type": "volume", "source": "data", "target": "/data" },
                    { "type": "bind", "source": "/etc", "target": "/host", "read_only": true },
                ],
            },
            "api": {
                "build": { "context": "." },
                "cpus": 2,
                "container_name": "shop-api",
                "privileged": true,
                "environment": { "SECRET": "hunter2" },
                "ports": [ { "published": "18080", "target": 80, "protocol": "tcp" } ],
            },
        },
        "volumes": {
            "data": { "name": format!("{project}_data") },
            "cache": { "name": "shared-cache" },
        },
    })
    .to_string()
}

#[test]
fn what_compose_describes_is_read() {
    let model = Model::parse(&described("p")).unwrap();
    let api = model.service("api").unwrap();
    assert!(api.build);
    assert_eq!(api.cpus, Some(2.0));
    assert_eq!(api.memory, None);
    assert_eq!(api.ports.len(), 1);
    assert_eq!(api.ports[0].1, 18080);
    let db = model.service("db").unwrap();
    assert_eq!(db.cpus, Some(4.0));
    assert_eq!(db.memory, Some(memory("2g")));
    assert_eq!(db.replicas, 1);
}

#[test]
fn the_override_writes_both_forms_and_lowers_reservations() {
    let model = Model::parse(&described("p")).unwrap();
    let limits: IndexMap<String, Limit> = [
        ("db".to_owned(), limit(Some(0.5), Some("256m"))),
        ("gone".to_owned(), limit(Some(1.0), None)),
    ]
    .into_iter()
    .collect();
    let text = override_yaml(&model, &limits).unwrap().unwrap();
    let written: serde_json::Value = serde_yaml_ng::from_str(&text).unwrap();
    assert_eq!(
        written,
        json!({ "services": { "db": {
            "cpus": 0.5,
            "mem_limit": "256m",
            "memswap_limit": "256m",
            "mem_reservation": "256m",
            "deploy": { "resources": {
                "limits": { "cpus": "0.5", "memory": "256m" },
                "reservations": { "cpus": "0.5", "memory": "256m" },
            } },
        } } })
    );

    // A limit above the reservations leaves them alone, and a value left
    // out stays as the repository has it.
    let limits = [("db".to_owned(), limit(Some(3.0), None))]
        .into_iter()
        .collect();
    let text = override_yaml(&model, &limits).unwrap().unwrap();
    assert!(
        !text.contains("reservation") && !text.contains("mem"),
        "{text}"
    );

    for limits in [
        IndexMap::new(),
        [("api".to_owned(), Limit::default())].into_iter().collect(),
        [("gone".to_owned(), limit(Some(1.0), None))]
            .into_iter()
            .collect(),
    ] {
        assert_eq!(override_yaml(&model, &limits).unwrap(), None);
    }
}

#[test]
fn warnings_name_what_deserves_a_look() {
    let model = Model::parse(&described("p")).unwrap();
    let listener = std::net::TcpListener::bind("0.0.0.0:18080");
    let limits = [("gone".to_owned(), limit(Some(1.0), None))]
        .into_iter()
        .collect();
    let capacity = Capacity {
        cpus: 4,
        memory_total: 8 << 30,
        memory_available: Some(1 << 30),
    };
    let said: Vec<String> = warnings(&model, "p", &limits, &capacity, false)
        .into_iter()
        .map(|w| format!("{}: {}", w.service.unwrap_or_default(), w.message))
        .collect();
    let said = said.join("\n");
    for expected in [
        "gone: has a limit but is not a service",
        "api: has the fixed container name shop-api",
        "api: publishes port 18080",
        "api: runs privileged",
        "db: can read /etc on this machine",
        "the volume shared-cache is shared",
        "6 of 4 CPUs",
        "only 1024 MB are available",
        "without a CPU or memory limit: api",
    ] {
        assert!(said.contains(expected), "missing {expected:?} in\n{said}");
    }
    assert!(!said.contains("p_data"), "{said}");
    assert!(!said.contains("hunter2"), "{said}");
    drop(listener);
}

#[test]
fn compose_files_are_found_up_to_the_repository_root() {
    let dir = tempfile::tempdir().unwrap();
    let outside = dir.path().canonicalize().unwrap();
    let repo = outside.join("repo");
    let workspace = repo.join("api/getman");
    fs::create_dir_all(&workspace).unwrap();
    fs::create_dir_all(repo.join(".git")).unwrap();
    fs::write(outside.join("compose.yaml"), "").unwrap();
    assert_eq!(boundary(&workspace), repo);

    // The file outside the repository is not picked up.
    let defaults = StackConfig::default();
    assert!(compose_files(&workspace, &defaults).is_err());

    fs::write(repo.join("docker-compose.yml"), "").unwrap();
    fs::write(repo.join("docker-compose.override.yml"), "").unwrap();
    assert_eq!(
        compose_files(&workspace, &defaults).unwrap(),
        [
            repo.join("docker-compose.yml"),
            repo.join("docker-compose.override.yml")
        ]
    );
    // compose.yaml is preferred, and the nearest directory wins.
    fs::write(repo.join("api/compose.yaml"), "").unwrap();
    assert_eq!(
        compose_files(&workspace, &defaults).unwrap(),
        [repo.join("api/compose.yaml")]
    );

    let named = |name: &str| StackConfig {
        compose: vec![name.to_owned()],
        ..StackConfig::default()
    };
    assert_eq!(
        compose_files(&workspace, &named("../../docker-compose.yml")).unwrap(),
        [repo.join("docker-compose.yml")]
    );
    let error = compose_files(&workspace, &named("../../../compose.yaml")).unwrap_err();
    assert!(error.to_string().contains("outside"), "{error}");
}

#[test]
fn projects_are_named_after_the_directory_and_told_apart() {
    let a = project_name(Path::new("/code/My Shop"));
    let b = project_name(Path::new("/other/My Shop"));
    assert!(a.starts_with("getman-my-shop-"), "{a}");
    assert_ne!(a, b);
    assert_eq!(a, project_name(Path::new("/code/My Shop")));
    assert!(project_name(Path::new("/")).starts_with("getman-"));
}

#[test]
fn ready_addresses_stay_on_this_machine() {
    for good in [
        "http://localhost:8080/health",
        "https://127.0.0.1/",
        "http://[::1]:80/",
    ] {
        assert!(ready_url(good).is_ok(), "{good}");
    }
    for bad in [
        "http://example.com/",
        "http://192.168.1.2/",
        "http://localhost.example.com/",
        "file:///etc/passwd",
        "localhost:8080",
    ] {
        assert!(ready_url(bad).is_err(), "{bad}");
    }
}

#[test]
fn containers_are_read_from_inspect() {
    let text = json!([{
        "Id": "abc",
        "Name": "p-api-1",
        "State": { "Status": "exited", "ExitCode": 137, "OOMKilled": true,
                   "Health": { "Status": "" } },
        "Config": { "Labels": { "com.docker.compose.service": "api" } },
        "HostConfig": { "NanoCpus": 500_000_000_u64, "Memory": 268_435_456_u64 },
    }])
    .to_string();
    let containers = parse_containers(&text).unwrap();
    assert_eq!(containers.len(), 1);
    let api = &containers[0];
    assert_eq!(
        (api.service.as_str(), api.state.as_str()),
        ("api", "exited")
    );
    assert!(api.oom_killed);
    assert_eq!(api.health, None);
    assert_eq!(api.cpus, Some(0.5));
    assert_eq!(api.memory, Some(memory("256m")));
}

#[tokio::test]
async fn usage_is_what_changed_between_two_readings() {
    let dir = tempfile::tempdir().unwrap();
    let group = dir.path().join("a");
    fs::create_dir_all(&group).unwrap();
    let write = |cpu: u64, throttled: u64, memory: u64, kills: u64| {
        fs::write(
            group.join("cpu.stat"),
            format!(
                "usage_usec {cpu}\nnr_periods {}\nnr_throttled {throttled}\n",
                throttled * 4
            ),
        )
        .unwrap();
        fs::write(group.join("memory.current"), format!("{memory}\n")).unwrap();
        fs::write(group.join("memory.stat"), "inactive_file 100\n").unwrap();
        fs::write(
            group.join("memory.events"),
            format!("oom 0\noom_kill {kills}\n"),
        )
        .unwrap();
    };
    write(1_000_000, 10, 1100, 0);
    let container = Container {
        id: "a".into(),
        name: "p-api-1".into(),
        service: "api".into(),
        state: "running".into(),
        health: None,
        exit_code: 0,
        oom_killed: false,
        cpus: Some(0.5),
        memory: None,
        cgroup: "/a".into(),
    };
    let mut meter = Meter::new(dir.path(), std::slice::from_ref(&container));
    tokio::time::sleep(Duration::from_millis(200)).await;
    // A tenth of a CPU-second in about a fifth of a second.
    write(1_100_000, 20, 2100, 1);
    let (samples, lost) = meter.sample();
    assert!(!lost);
    assert_eq!(samples.len(), 1);
    let api = &samples[0];
    assert!(api.cpus > 0.05 && api.cpus <= 0.51, "{api:?}");
    assert_eq!(api.memory, 2000);
    assert_eq!(api.cpu_limit, Some(0.5));
    assert_eq!(api.memory_limit, None);
    assert_eq!(api.throttled, Some(25.0));
    assert!(api.oom_killed);

    // A container that is gone is noticed, and its death remembered.
    fs::remove_dir_all(&group).unwrap();
    assert!(meter.sample().1);
    meter.follow(&[Container {
        state: "exited".into(),
        oom_killed: true,
        ..container
    }]);
    let (samples, lost) = meter.sample();
    assert!(!lost);
    assert!(samples[0].oom_killed, "{samples:?}");
}

#[cfg(unix)]
fn fake() -> (tempfile::TempDir, Stack) {
    let dir = tempfile::tempdir().unwrap();
    let workspace = Workspace::init(dir.path(), "Shop").unwrap();
    fs::write(dir.path().join("compose.yaml"), "services: {}\n").unwrap();
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/stack/fake-podman.sh");
    let stack = Stack::new(workspace).with_engine(Engine::new(script));
    fs::write(dir.path().join("config.json"), described(stack.project())).unwrap();
    (dir, stack)
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn up_passes_the_limits_after_the_repository_files() {
    let (dir, stack) = fake();
    let mut config = StackConfig::default();
    config.apply(&"db=cpus:1".parse().unwrap());
    let reviewed = stack.inspect(&config).await.unwrap();
    assert_eq!(reviewed.capacity.cpus, 8);
    assert_eq!(reviewed.files, ["compose.yaml"]);

    let mut lines = Vec::new();
    stack
        .up(&config, &reviewed.fingerprint, &mut |l| {
            lines.push(l.to_owned());
        })
        .await
        .unwrap();
    assert_eq!(lines, ["Container api Started"]);
    let calls = fs::read_to_string(dir.path().join("calls.log")).unwrap();
    let up = calls.lines().find(|l| l.contains(" up ")).unwrap();
    let base = up.find("/compose.yaml").unwrap();
    let limits = up.find("/.getman/stack.limits.yaml").unwrap();
    assert!(base < limits, "{up}");
    assert!(
        up.contains(&format!("--project-name {}", stack.project())),
        "{up}"
    );

    // Without limits there is no override, and an old one is removed.
    stack
        .up(&StackConfig::default(), &reviewed.fingerprint, &mut |_| {})
        .await
        .unwrap();
    assert!(!dir.path().join(".getman/stack.limits.yaml").exists());

    fs::write(dir.path().join("fail-up"), "").unwrap();
    let error = stack
        .up(&config, &reviewed.fingerprint, &mut |_| {})
        .await
        .unwrap_err()
        .to_string();
    assert!(error.contains("podman up failed"), "{error}");
    assert!(error.contains("port is already allocated"), "{error}");
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_stack_that_changed_since_its_review_does_not_start() {
    let (dir, stack) = fake();
    let config = StackConfig::default();
    let reviewed = stack.inspect(&config).await.unwrap();

    // Limits are Getman's own and need no new review.
    let mut limited = config.clone();
    limited.apply(&"db=cpus:1".parse().unwrap());
    assert_eq!(
        stack.inspect(&limited).await.unwrap().fingerprint,
        reviewed.fingerprint
    );
    let ready = StackConfig {
        ready: "http://localhost:1/".into(),
        ..StackConfig::default()
    };
    assert_ne!(
        stack.inspect(&ready).await.unwrap().fingerprint,
        reviewed.fingerprint
    );

    let changed = described(stack.project()).replace("postgres", "someone/else");
    fs::write(dir.path().join("config.json"), changed).unwrap();
    let error = stack
        .up(&config, &reviewed.fingerprint, &mut |_| {})
        .await
        .unwrap_err()
        .to_string();
    assert!(error.contains("changed"), "{error}");
    let calls = fs::read_to_string(dir.path().join("calls.log")).unwrap();
    assert!(!calls.contains(" up "), "{calls}");
}

#[tokio::test]
async fn a_missing_engine_says_what_to_install() {
    let dir = tempfile::tempdir().unwrap();
    let workspace = Workspace::init(dir.path(), "Shop").unwrap();
    let stack = Stack::new(workspace).with_engine(Engine::new("getman-no-such-podman"));
    let error = stack.check().await.unwrap_err().to_string();
    assert!(error.contains("install Podman"), "{error}");
}

/// Starts, limits and stops a real stack. Needs Podman and the image, so it
/// runs only with `GETMAN_TEST_PODMAN=1`; `GETMAN_TEST_IMAGE` names an
/// image with `sleep`, to use one that is already pulled.
#[tokio::test(flavor = "multi_thread")]
async fn a_real_stack_runs_within_its_limits() {
    if std::env::var_os("GETMAN_TEST_PODMAN").is_none() {
        return;
    }
    let image = std::env::var("GETMAN_TEST_IMAGE")
        .unwrap_or_else(|_| "docker.io/library/alpine:latest".into());
    let dir = tempfile::tempdir().unwrap();
    let workspace = Workspace::init(dir.path(), "Real").unwrap();
    // One service limits itself the old way, one the deploy way, with
    // reservations above the limits Getman will set.
    let compose = format!(
        "services:
  old:
    image: {image}
    command: [sleep, '120']
    cpus: 2
    mem_limit: 1g
    mem_reservation: 512m
  new:
    image: {image}
    command: [sleep, '120']
    deploy:
      resources:
        limits: {{ cpus: '2', memory: 1g }}
        reservations: {{ cpus: '1', memory: 512m }}
  both:
    image: {image}
    command: [sleep, '120']
"
    );
    let file = dir.path().join("compose.yaml");
    fs::write(&file, &compose).unwrap();
    let stack = Stack::new(workspace);
    let mut config = StackConfig::default();
    for change in ["old", "new", "both"] {
        config.apply(&format!("{change}=cpus:0.5,mem:128m").parse().unwrap());
    }

    let reviewed = stack.inspect(&config).await.unwrap();
    let mut log = Vec::new();
    let started = stack
        .up(&config, &reviewed.fingerprint, &mut |l| {
            log.push(l.to_owned());
        })
        .await;
    let running = stack.containers().await;
    // Usage is read from control groups, so only on Linux.
    let used = if cfg!(target_os = "linux") {
        match stack.watch().await {
            Ok(watch) => {
                tokio::time::sleep(Duration::from_millis(2500)).await;
                let samples = watch.samples().lock().unwrap().clone();
                Some(Ok(samples))
            }
            Err(e) => Some(Err(e.to_string())),
        }
    } else {
        None
    };
    let logs = stack.logs(&config, Some("old"), 10).await;
    let stopped = stack.down(&config, true, &mut |_| {}).await;
    started.unwrap_or_else(|e| panic!("{e}\n{}", log.join("\n")));
    stopped.unwrap();
    logs.unwrap();

    let running = running.unwrap();
    assert_eq!(running.len(), 3, "{running:?}");
    for container in &running {
        assert_eq!(container.state, "running", "{container:?}");
        assert_eq!(container.cpus, Some(0.5), "{container:?}");
        assert_eq!(container.memory, Some(memory("128m")), "{container:?}");
    }
    assert_eq!(stack.containers().await.unwrap(), []);
    if let Some(used) = used {
        let used = used.unwrap();
        assert_eq!(used.len(), 3, "{used:?}");
        for service in &used {
            assert!(service.memory > 0, "{service:?}");
            assert!(service.cpus < 0.6, "{service:?}");
            assert_eq!(service.cpu_limit, Some(0.5));
            assert_eq!(service.memory_limit, Some(128 << 20));
        }
    }
    assert_eq!(fs::read_to_string(&file).unwrap(), compose);
}
