use super::plan::Plan;
use super::*;
use crate::config::{SyncTool, parse_str};
use crate::constants::{
    DEFAULT_ARGON_PORT, DEFAULT_COMPANION_PORT, DEFAULT_ROJO_PORT, SYNC_LOG_CAPACITY_BYTES,
};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::mpsc;
use std::time::{Duration, Instant};

fn project(settings: &str) -> ProjectConfig {
    parse_str(&format!("[project]\nname='Game'\nout='dist'\n{settings}")).unwrap()
}

fn plan(config: &ProjectConfig, options: &Options, companion: Option<u16>) -> Plan {
    options.plan(Path::new("root"), config, companion)
}

fn selected(names: &[&str]) -> Options {
    Options {
        places: names.iter().map(|s| s.to_string()).collect(),
        ..Options::default()
    }
}

#[test]
fn single_place_options_override_config_and_avoid_companion() {
    let mut options = Options::default();
    let mut config = project("");
    assert!(plan(&config, &options, None).targets.is_empty());
    options.tool = Some(SyncTool::Argon);
    let initial = plan(&config, &options, None);
    assert_eq!(initial.targets[0].port, DEFAULT_ARGON_PORT);
    assert!(initial.targets[0].place_ids.is_empty());
    assert_eq!(
        initial.targets[0].project_file,
        Path::new("root/dist/default.project.json")
    );

    config.dev.sync = SyncTool::Rojo;
    config.project.place_ids = vec![123];
    let collision = plan(&config, &options, Some(DEFAULT_ARGON_PORT));
    assert_eq!(collision.targets[0].port, DEFAULT_ARGON_PORT + 1);
    assert_eq!(collision.targets[0].place_ids, [123]);

    config.dev.sync_port = Some(DEFAULT_COMPANION_PORT);
    let conflict = plan(&config, &options, Some(DEFAULT_COMPANION_PORT));
    assert!(conflict.targets.is_empty());
    assert!(conflict.warnings[0].message.contains("Companion"));
    assert_eq!(
        plan(&config, &options, None).targets[0].port,
        DEFAULT_COMPANION_PORT
    );
    options.port = Some(DEFAULT_ROJO_PORT);
    assert_eq!(
        plan(&config, &options, None).targets[0].port,
        DEFAULT_ROJO_PORT
    );
    assert!(plan(&config, &options, options.port).targets.is_empty());
    options.tool = Some(SyncTool::None);
    assert!(plan(&config, &options, None).targets.is_empty());
    assert!(
        plan(&config, &selected(&["x"]), None).warnings[0]
            .message
            .contains("--place")
    );
}

#[test]
fn disabled_sync_warns_only_for_supplied_overrides() {
    let cfg = project("[places.lobby]");
    let mut options = selected(&["lobby"]);
    assert!(options.validate(&cfg).is_ok());
    let disabled = plan(&cfg, &options, None);
    assert!(disabled.targets.is_empty());
    assert!(disabled.warnings[0].message.contains("--place"));
    assert!(disabled.warnings[0].message.contains("disabled"));

    options.tool = Some(SyncTool::None);
    options.port = Some(DEFAULT_ROJO_PORT);
    let both = plan(&cfg, &options, None);
    assert!(both.warnings[0].message.contains("--place and --sync-port"));
    let single = project("[dev]\nsync='rojo'");
    assert!(options.validate(&single).is_err());
    let changed = plan(&single, &options, None);
    assert!(changed.targets.is_empty());
    assert!(changed.warnings[0].message.contains("multi-place"));
    options.places.clear();
    let port = plan(&single, &options, None);
    assert!(port.warnings[0].message.contains("--sync-port"));
    assert!(!port.warnings[0].message.contains("--place"));
    options.port = None;
    assert!(plan(&single, &options, None).warnings.is_empty());
}

#[test]
fn occupied_companion_port_is_reserved_unless_companion_is_disabled() {
    let cfg =
        project("[dev]\nsync='rojo'\n[places.zoo]\nplace_ids=[1]\n[places.park]\nplace_ids=[2]");
    let options = Options::default();
    let reserved = plan(&cfg, &options, Some(DEFAULT_COMPANION_PORT));
    assert!(reserved.warnings.is_empty());
    assert_eq!(reserved.targets[0].port, DEFAULT_ROJO_PORT);
    assert_eq!(reserved.targets[1].port, DEFAULT_COMPANION_PORT + 1);
    assert_eq!(
        plan(&cfg, &options, None).targets[1].port,
        DEFAULT_COMPANION_PORT
    );
}

#[test]
fn ports_follow_declarations_and_reserve_explicit_ports_even_outside_selection() {
    let cfg = project(&format!(
        "
[dev]
sync='rojo'
[places.zoo]
place_ids=[1]
[places.arena]
place_ids=[2]
[places.lobby]
place_ids=[3]
sync_port={DEFAULT_ROJO_PORT}
[places.hub]
place_ids=[4]
sync_port={DEFAULT_COMPANION_PORT}
"
    ));
    let all = plan(&cfg, &Options::default(), Some(DEFAULT_COMPANION_PORT));
    assert_eq!(all.warnings.len(), 1);
    assert!(all.warnings[0].message.contains("hub"));
    assert_eq!(
        all.targets
            .iter()
            .map(|t| (t.place.as_deref().unwrap(), t.port))
            .collect::<Vec<_>>(),
        [
            ("zoo", DEFAULT_ROJO_PORT + 2),
            ("arena", DEFAULT_ROJO_PORT + 3),
            ("lobby", DEFAULT_ROJO_PORT)
        ]
    );
    let subset = plan(
        &cfg,
        &selected(&["arena", "zoo"]),
        Some(DEFAULT_COMPANION_PORT),
    );
    assert_eq!(subset.targets, all.targets[..2]);
    assert!(subset.warnings.is_empty());
    let single = plan(&cfg, &selected(&["arena"]), None);
    assert_eq!(single.targets[0].port, DEFAULT_ROJO_PORT + 2);
    assert_eq!(
        single.targets[0].project_file,
        Path::new("root/dist/places/arena/default.project.json")
    );
    assert_eq!(single.targets[0].place_ids, [2]);
    let mut options = selected(&["lobby"]);
    options.port = Some(DEFAULT_ARGON_PORT);
    assert_eq!(
        plan(&cfg, &options, None).targets[0].port,
        DEFAULT_ARGON_PORT
    );
}

#[test]
fn only_an_explicit_single_place_may_serve_without_ids() {
    let raw = "[dev]\nsync='argon'\n[places.test]\n[places.zoo]\nplace_ids=[12]";
    let cfg = project(raw);
    for options in [Options::default(), selected(&["zoo", "test"])] {
        let p = plan(&cfg, &options, None);
        assert_eq!(p.targets.len(), 1);
        assert_eq!(p.targets[0].place.as_deref(), Some("zoo"));
        assert!(
            p.warnings[0]
                .hint
                .as_ref()
                .unwrap()
                .contains("rogrid dev --place test")
        );
        let extended = project(&format!(
            "{}\n[places.abc]\nplace_ids=[14]",
            raw.replace("[places.test]", "[places.test]\nplace_ids=[13]")
        ));
        assert_eq!(plan(&extended, &options, None).targets[1], p.targets[0]);
    }

    let alone = project("[dev]\nsync='argon'\n[places.test]");
    let override_tool = Options {
        tool: Some(SyncTool::Rojo),
        ..Options::default()
    };
    let skipped = plan(&alone, &override_tool, None);
    assert!(
        skipped.warnings[0]
            .hint
            .as_ref()
            .unwrap()
            .contains("rogrid dev --sync rojo --place test")
    );
    assert!(plan(&alone, &Options::default(), None).targets.is_empty());
    let one = plan(&cfg, &selected(&["test"]), None);
    assert_eq!(one.targets.len(), 1);
    assert_eq!(one.targets[0].port, DEFAULT_ARGON_PORT);
    assert!(one.targets[0].place_ids.is_empty());
    assert!(one.warnings.is_empty());
}

fn free_ports<const N: usize>() -> [u16; N] {
    // Keep the listeners alive together so a replacement always has a distinct port.
    let listeners = std::array::from_fn(|_| TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap());
    listeners.map(|listener| listener.local_addr().unwrap().port())
}

fn mock_plan(zoo: u16, park: u16) -> impl Fn() -> Plan {
    let mut cfg =
        project("[dev]\nsync='rojo'\n[places.zoo]\nplace_ids=[1]\n[places.park]\nplace_ids=[2]");
    cfg.places.get_mut("zoo").unwrap().sync_port = Some(zoo);
    cfg.places.get_mut("park").unwrap().sync_port = Some(park);
    move || plan(&cfg, &Options::default(), None)
}

#[test]
fn ipv6_loopback_listener_also_blocks_sync_when_available() {
    let Ok(listener) = TcpListener::bind((Ipv6Addr::LOCALHOST, 0)) else {
        return;
    };
    let port = listener.local_addr().unwrap().port();
    assert_eq!(
        check_port(port, false).unwrap_err().kind(),
        io::ErrorKind::AddrInUse
    );
}

#[test]
fn busy_port_skips_spawn_and_warns_once_until_the_target_changes() {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    let options = Options {
        port: Some(port),
        ..Options::default()
    };
    let cfg = project("[dev]\nsync='argon'");
    let desired = || plan(&cfg, &options, None);
    let no_launch = |_: &Target| panic!("must not spawn a blocked target");
    let mut manager = Manager::new(|_| panic!("no child should have started"));
    let (changed, warnings) = manager.apply(desired(), no_launch);
    assert!(!changed);
    assert_eq!(warnings.len(), 1);
    assert!(
        warnings[0]
            .message
            .contains(&format!("port {port} is already in use"))
    );
    assert!(warnings[0].hint.as_ref().unwrap().contains("--sync-port"));
    assert_eq!(manager.apply(desired(), no_launch), (false, vec![]));
    drop(listener);
    assert_eq!(manager.apply(desired(), no_launch), (false, vec![]));
    assert_eq!(manager.active().count(), 0);
    manager.apply(Plan::default(), no_launch);
    assert!(manager.failed.is_empty());
}

#[test]
fn unexpected_exit_only_retries_after_a_target_change() {
    let (tx, rx) = mpsc::channel();
    let mut manager = Manager::new(move |exit| tx.send(exit).unwrap());
    let [port] = free_ports();
    let options = Options {
        port: Some(port),
        ..Options::default()
    };
    let mut cfg = project("[dev]\nsync='rojo'");
    for id in [1, 2] {
        cfg.project.place_ids = vec![id];
        let launch = |_: &Target| {
            let mut command = Command::new(std::env::current_exe().unwrap());
            command.arg("--list");
            command
        };
        assert!(manager.apply(plan(&cfg, &options, None), launch).0);
        let exit = rx.recv_timeout(TEST_TIMEOUT).unwrap();
        assert!(manager.exited(&exit).is_some());
        assert_eq!(manager.active().count(), 0);
        assert_eq!(
            manager.apply(plan(&cfg, &options, None), |_| panic!("unexpected respawn")),
            (false, vec![])
        );
    }
}

#[test]
fn missing_executable_warns_once_across_places_and_saves() {
    let [zoo, park] = free_ports();
    let two_targets = mock_plan(zoo, park);
    let mut manager = Manager::new(|_| panic!("missing tool cannot exit"));
    let missing = |_: &Target| Command::new(std::env::temp_dir().join("rogrid-no-such-sync-tool"));
    let (changed, warnings) = manager.apply(two_targets(), missing);
    assert!(!changed);
    assert_eq!(warnings.len(), 1);
    assert!(
        warnings[0]
            .hint
            .as_ref()
            .unwrap()
            .contains("rokit add --global rojo-rbx/rojo")
    );
    assert!(manager.apply(two_targets(), missing).1.is_empty());
    let mut other = two_targets();
    other.targets[0].tool = SyncTool::Argon;
    assert!(
        manager.apply(other, missing).1[0]
            .hint
            .as_ref()
            .unwrap()
            .contains("rokit add --global argon-rbx/argon")
    );
}

// Re-run this test binary as a portable mock tool. Each process connects to the
// test's listener so EOF proves that a replacement or Drop actually stopped it.
const MOCK_ADDR: &str = "ROGRID_TEST_SYNC_ADDR";
const TEST_TIMEOUT: Duration = Duration::from_secs(10);

fn mock_server(addr: &str) {
    let mut socket = TcpStream::connect(addr).unwrap();
    // Exceed both pipe and ring capacities without a newline.
    print!("early banner{}", "x".repeat(SYNC_LOG_CAPACITY_BYTES * 64));
    std::io::stdout().flush().unwrap();
    eprintln!("recent stderr");
    socket.write_all(&[1]).unwrap();
    let _ = socket.read_exact(&mut [0]);
    println!("recent stdout");
    std::process::exit(7);
}

fn accept(listener: &TcpListener) -> TcpStream {
    let deadline = Instant::now() + TEST_TIMEOUT;
    loop {
        match listener.accept() {
            Ok((mut stream, _)) => {
                stream.set_nonblocking(false).unwrap();
                stream.set_read_timeout(Some(TEST_TIMEOUT)).unwrap();
                stream.read_exact(&mut [0]).unwrap();
                return stream;
            }
            Err(err) if err.kind() == io::ErrorKind::WouldBlock && Instant::now() < deadline => {
                thread::sleep(Duration::from_millis(10));
            }
            Err(err) => panic!("mock sync process did not connect: {err}"),
        }
    }
}

fn assert_closed(mut stream: TcpStream) {
    loop {
        match stream.read(&mut [0]) {
            Ok(0) => return,
            Err(err) if err.kind() == io::ErrorKind::ConnectionReset => return,
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            result => panic!("expected server to stop, got {result:?}"),
        }
    }
}

#[test]
fn managed_process_lifecycle() {
    if let Ok(addr) = std::env::var(MOCK_ADDR) {
        return mock_server(&addr);
    }
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    listener.set_nonblocking(true).unwrap();
    let launch = |_: &Target| {
        let mut command = Command::new(std::env::current_exe().unwrap());
        command
            .args([
                "--exact",
                "sync::tests::managed_process_lifecycle",
                "--nocapture",
            ])
            .env(MOCK_ADDR, listener.local_addr().unwrap().to_string());
        command
    };
    let (tx, rx) = mpsc::channel();
    let mut manager = Manager::new(move |exit| tx.send(exit).unwrap());
    let [zoo_port, park_port, new_port] = free_ports();
    let two_targets = mock_plan(zoo_port, park_port);
    let mut desired = two_targets();
    desired.targets.pop();
    assert!(manager.apply(desired, launch).0);
    let mut zoo = accept(&listener);
    let zoo_id = manager.running[&Some("zoo".into())].process.id();
    assert!(manager.apply(two_targets(), launch).1.is_empty());
    let mut park = accept(&listener);
    assert!(!manager.apply(two_targets(), launch).0);

    let mut targets = two_targets().targets;
    for change in 0..4 {
        let park_spec = &mut targets[1];
        match change {
            0 => park_spec.place_ids.push(42),
            1 => park_spec.port = new_port,
            2 => park_spec.project_file = "other.project.json".into(),
            _ => park_spec.tool = SyncTool::Argon,
        }
        let desired = Plan {
            targets: targets.clone(),
            ..Plan::default()
        };
        assert!(manager.apply(desired, launch).0);
        assert_closed(park);
        park = accept(&listener);
        assert_eq!(manager.running[&Some("zoo".into())].process.id(), zoo_id);
    }
    targets.pop();
    manager.apply(
        Plan {
            targets,
            ..Plan::default()
        },
        launch,
    );
    assert_closed(park);
    assert!(rx.try_recv().is_err());

    zoo.write_all(&[0]).unwrap();
    let exit = rx.recv_timeout(TEST_TIMEOUT).unwrap();
    assert_eq!(exit.status.as_ref().unwrap().code(), Some(7));
    assert!(exit.output.len() <= SYNC_LOG_CAPACITY_BYTES);
    assert!(!exit.output.contains("early banner"));
    assert!(exit.output.contains("recent stderr"));
    assert!(exit.output.contains("recent stdout"));
    assert_eq!(manager.exited(&exit).unwrap().place.as_deref(), Some("zoo"));
    assert_eq!(manager.active().count(), 0);

    // Removing a crashed target allows it to be added again, even unchanged.
    manager.apply(Plan::default(), launch);
    manager.apply(two_targets(), launch);
    let first = accept(&listener);
    let second = accept(&listener);
    assert!(
        manager.exited(&exit).is_none(),
        "late exit must not remove a replacement"
    );
    drop(manager);
    assert_closed(first);
    assert_closed(second);
    assert!(rx.try_recv().is_err());
}
