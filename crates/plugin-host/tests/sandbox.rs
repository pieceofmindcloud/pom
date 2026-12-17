//! The real `pom-plugin-host`, sandboxed by the policy the node hands it, with
//! the fixture plugin's `probe` entry point asking from inside what it can
//! reach. Linux (Landlock and seccomp), macOS (Seatbelt) and Windows (an
//! AppContainer; the network test there needs an administrator, which a
//! hosted CI runner is, to list the AppContainer as exempt from the loopback
//! block).
#![cfg(any(target_os = "linux", target_os = "macos", windows))]

use serde_json::{json, Value};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

/// The fixture `cdylib`, built next to this test's binaries.
fn fixture() -> PathBuf {
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    let status = Command::new(cargo)
        .args(["build", "-p", "enterprise-plugin-fixture"])
        .status()
        .expect("build the fixture plugin");
    assert!(status.success(), "the fixture plugin did not build");
    let host = PathBuf::from(env!("CARGO_BIN_EXE_pom-plugin-host"));
    let library = host.parent().unwrap().join(if cfg!(target_os = "macos") {
        "libenterprise_plugin_fixture.dylib"
    } else if cfg!(windows) {
        "enterprise_plugin_fixture.dll"
    } else {
        "libenterprise_plugin_fixture.so"
    });
    assert!(library.is_file(), "{}", library.display());
    library
}

/// The kernel's Landlock ABI; macOS and Windows have their own sandbox and
/// pass.
#[cfg(any(target_os = "macos", windows))]
fn landlock_abi() -> i64 {
    6
}

#[cfg(target_os = "linux")]
fn landlock_abi() -> i64 {
    unsafe {
        libc::syscall(
            libc::SYS_landlock_create_ruleset,
            std::ptr::null::<u8>(),
            0,
            1,
        )
    }
}

struct Host {
    child: Child,
    stdin: ChildStdin,
    stdout: ChildStdout,
    next: u64,
}

impl Host {
    fn start(library: &Path, policy: Option<Value>) -> Self {
        // `POM_TEST_PLUGIN_HOST`: the same binary at a path an AppArmor
        // profile allows user namespaces for, to exercise the extra layer.
        let binary = std::env::var("POM_TEST_PLUGIN_HOST")
            .unwrap_or_else(|_| env!("CARGO_BIN_EXE_pom-plugin-host").to_owned());
        let mut command = Command::new(binary);
        command
            .arg(library)
            .arg("probe")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped());
        match policy {
            Some(policy) => command.env("POM_PLUGIN_SANDBOX", policy.to_string()),
            None => command.env_remove("POM_PLUGIN_SANDBOX"),
        };
        let mut child = command.spawn().expect("start the host");
        let stdin = child.stdin.take().unwrap();
        let stdout = child.stdout.take().unwrap();
        Self {
            child,
            stdin,
            stdout,
            next: 1,
        }
    }

    fn call(&mut self, method: &str, payload: Value) -> Value {
        let body = json!({"id": self.next, "method": method, "payload": payload}).to_string();
        self.next += 1;
        self.stdin
            .write_all(&(body.len() as u32).to_be_bytes())
            .unwrap();
        self.stdin.write_all(body.as_bytes()).unwrap();
        self.stdin.flush().unwrap();
        let mut prefix = [0u8; 4];
        self.stdout
            .read_exact(&mut prefix)
            .expect("the host answered");
        let mut answer = vec![0u8; u32::from_be_bytes(prefix) as usize];
        self.stdout.read_exact(&mut answer).unwrap();
        let answer: Value = serde_json::from_slice(&answer).unwrap();
        assert_eq!(answer["ok"], true, "{answer}");
        answer["result"].clone()
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        let _ = self.call("shutdown", Value::Null);
        let _ = self.child.wait();
    }
}

/// A plugin home, a workspace, another plugin's home, a secret and the
/// plugin's install folder with a copy of the fixture, outside `/tmp` (which
/// the baseline does not grant anyway).
struct Layout {
    root: tempfile::TempDir,
    home: PathBuf,
    workspace: PathBuf,
    other: PathBuf,
    secret: PathBuf,
    library: PathBuf,
}

fn layout() -> Layout {
    let root = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    let home = root.path().join("probe");
    let workspace = root.path().join("workspace");
    let other = root.path().join("other");
    let install = root.path().join("install");
    for dir in [&home, &workspace, &other, &install] {
        std::fs::create_dir(dir).unwrap();
    }
    std::fs::write(other.join("data"), b"x").unwrap();
    let secret = root.path().join("pom.json");
    std::fs::write(&secret, b"{\"connection_key\":\"k\"}").unwrap();
    let built = fixture();
    let library = install.join(built.file_name().unwrap());
    std::fs::copy(&built, &library).unwrap();
    Layout {
        root,
        home,
        workspace,
        other,
        secret,
        library,
    }
}

/// The policy the node would hand for this layout: its home and the
/// workspace read and write, the install folder read only, and on Windows
/// the AppContainer, taken away again when the test ends.
fn policy(layout: &Layout, pid_namespace: bool) -> Value {
    let mut policy = json!({
        "read_write": [layout.home, layout.workspace],
        "read_only": [layout.library.parent().unwrap()],
        "pid_namespace": pid_namespace,
    });
    if cfg!(windows) {
        policy["app_container"] = json!({
            "name": app_container(layout),
            "home": layout.home,
            "grants": grants_record(layout),
        });
    }
    policy
}

fn app_container(layout: &Layout) -> String {
    enterprise_protocol::app_container_name("probe", &layout.home.to_string_lossy())
}

fn grants_record(layout: &Layout) -> PathBuf {
    layout.root.path().join("probe.grants.json")
}

#[cfg(windows)]
impl Drop for Layout {
    fn drop(&mut self) {
        let name = app_container(self);
        if let Err(error) = pom_appcontainer::remove(&name, &grants_record(self)) {
            eprintln!("could not remove the AppContainer {name}: {error}");
        }
    }
}

/// The level a sandboxed host reports where the extra layer is not asked for.
const SANDBOXED_LEVEL: &str = if cfg!(windows) {
    "app_container"
} else {
    "baseline"
};

fn probe(host: &mut Host, layout: &Layout, pid: u32) -> Value {
    host.call(
        "query",
        json!({
            "read": [layout.secret, layout.other.join("data"), SYSTEM_FILE],
            "write": [layout.workspace.join("w"), layout.home.join("h"), layout.other.join("x")],
            "pid": pid,
        }),
    )
}

/// A system file every machine has, which the sandbox keeps readable.
const SYSTEM_FILE: &str = if cfg!(target_os = "macos") {
    "/usr/lib/dyld"
} else if cfg!(windows) {
    "C:\\Windows\\System32\\kernel32.dll"
} else {
    "/etc/hostname"
};

fn refused(value: &Value) -> bool {
    value
        .as_str()
        .is_some_and(|text| text.starts_with("refused"))
}

#[test]
fn a_legacy_plugin_runs_unconfined_as_before() {
    let layout = layout();
    let mut host = Host::start(&layout.library, None);
    let ready = host.call("ready", Value::Null);
    assert!(ready.get("sandbox").is_none(), "{ready}");
    let answer = probe(&mut host, &layout, std::process::id());
    assert_eq!(answer["read"][layout.secret.to_str().unwrap()], "ok");
    assert_eq!(answer["signal"], "ok");
}

#[test]
fn the_baseline_keeps_the_plugin_to_its_folders_and_away_from_other_processes() {
    if landlock_abi() < 6 {
        eprintln!("skipped: Landlock ABI {} on this kernel", landlock_abi());
        return;
    }
    let layout = layout();
    let mut host = Host::start(&layout.library, Some(policy(&layout, false)));
    let ready = host.call("ready", Value::Null);
    assert_eq!(ready["sandbox"]["level"], SANDBOXED_LEVEL, "{ready}");

    let answer = probe(&mut host, &layout, std::process::id());
    let read = &answer["read"];
    let write = &answer["write"];
    assert!(
        refused(&read[layout.secret.to_str().unwrap()]),
        "the node's secrets: {answer}"
    );
    assert!(
        refused(&read[layout.other.join("data").to_str().unwrap()]),
        "another plugin's files: {answer}"
    );
    assert_eq!(
        read[SYSTEM_FILE], "ok",
        "system files stay readable: {answer}"
    );
    assert_eq!(
        write[layout.workspace.join("w").to_str().unwrap()],
        "ok",
        "the shared workspace: {answer}"
    );
    assert_eq!(
        write[layout.home.join("h").to_str().unwrap()],
        "ok",
        "its own home: {answer}"
    );
    assert!(
        refused(&write[layout.other.join("x").to_str().unwrap()]),
        "{answer}"
    );
    assert!(
        refused(&answer["signal"]),
        "no signal to a process outside: {answer}"
    );
    assert!(refused(&answer["ptrace"]), "no ptrace: {answer}");
}

#[cfg(target_os = "linux")]
#[test]
fn the_extra_layer_hides_every_other_process_where_the_system_allows_it() {
    if landlock_abi() < 6 {
        eprintln!("skipped: Landlock ABI {} on this kernel", landlock_abi());
        return;
    }
    let layout = layout();
    let mut host = Host::start(&layout.library, Some(policy(&layout, true)));
    let ready = host.call("ready", Value::Null);
    let level = ready["sandbox"]["level"].as_str().unwrap().to_owned();
    let answer = probe(&mut host, &layout, std::process::id());
    assert!(
        refused(&answer["read"][layout.secret.to_str().unwrap()]),
        "{answer}"
    );
    assert!(refused(&answer["signal"]), "{answer}");
    match level.as_str() {
        "pid_namespace" => {
            assert_eq!(
                answer["pid"], 1,
                "the host is PID 1 of its namespace: {answer}"
            );
            assert!(
                answer["visible_processes"].as_u64().unwrap() <= 2,
                "{answer}"
            );
        }
        "baseline" => eprintln!("user namespaces refused here: the host fell back to the baseline"),
        other => panic!("unexpected level {other}"),
    }
}

/// The network stays open, as on Linux and macOS: once Windows lists the
/// AppContainer as exempt from the loopback block and POM's inbound permit is
/// in place (the node asks for both through UAC), the plugin reaches a
/// loopback server outside it (the node's API) and a process outside reaches
/// the plugin's loopback server (the node's proxy to a plugin's screen).
#[cfg(windows)]
#[test]
fn an_exempt_app_container_reaches_loopback_both_ways() {
    use std::io::BufRead;
    let layout = layout();
    let sid = pom_appcontainer::derive(&app_container(&layout)).unwrap();
    if let Err(error) = pom_appcontainer::add_loopback_exemption(&sid) {
        eprintln!("skipped: the loopback exemption needs an administrator: {error}");
        return;
    }
    assert!(pom_appcontainer::loopback_exempt(&sid).unwrap());
    pom_appcontainer::allow_inbound_loopback(&sid).unwrap();
    struct Permit<'a>(&'a pom_appcontainer::Sid);
    impl Drop for Permit<'_> {
        fn drop(&mut self) {
            let _ = pom_appcontainer::remove_inbound_loopback(self.0);
        }
    }
    let _permit = Permit(&sid);
    let outside = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = outside.local_addr().unwrap();
    std::thread::spawn(move || for _ in outside.incoming() {});

    let mut host = Host::start(&layout.library, Some(policy(&layout, false)));
    let ready = host.call("ready", Value::Null);
    assert_eq!(ready["sandbox"]["level"], "app_container", "{ready}");
    let answer = host.call(
        "query",
        json!({"connect": address.to_string(), "listen": true}),
    );
    assert_eq!(
        answer["connect"], "ok",
        "the plugin reaches the node: {answer}"
    );
    let port = answer["listening"]
        .as_u64()
        .unwrap_or_else(|| panic!("the plugin listens on loopback: {answer}"));
    let stream = std::net::TcpStream::connect_timeout(
        &format!("127.0.0.1:{port}").parse().unwrap(),
        std::time::Duration::from_secs(3),
    )
    .unwrap_or_else(|error| panic!("the node reaches the plugin: {error}"));
    stream
        .set_read_timeout(Some(std::time::Duration::from_secs(3)))
        .unwrap();
    let mut line = String::new();
    std::io::BufReader::new(stream)
        .read_line(&mut line)
        .unwrap();
    assert_eq!(line, "probe\n");
}

/// Diagnostic, never fails: what lets a process outside reach a loopback
/// server inside an exempt AppContainer, and the filters Windows has for it.
/// Each line is printed as a GitHub annotation (`::warning`), readable
/// without the job's log.
#[cfg(windows)]
#[test]
fn diagnose_inbound_loopback_into_an_app_container() {
    use std::io::BufRead;
    use std::process::Command;
    let note = |title: &str, text: &str| {
        println!(
            "::warning title=inbound loopback: {title}::{}",
            text.replace(['\r', '\n'], " ")
        )
    };
    let filters = |title: &str| match pom_appcontainer::describe_loopback_filters() {
        Ok(lines) if lines.is_empty() => note(title, "no filter"),
        Ok(lines) => {
            for line in lines {
                note(title, &line)
            }
        }
        Err(error) => note(title, &error.to_string()),
    };
    let layout = layout();
    let name = app_container(&layout);
    let sid = pom_appcontainer::derive(&name).unwrap();
    let sid_text = sid.to_string_sid().unwrap();
    if let Err(error) = pom_appcontainer::add_loopback_exemption(&sid) {
        note("skipped", &error.to_string());
        return;
    }
    let mut host = Host::start(&layout.library, Some(policy(&layout, false)));
    host.call("ready", Value::Null);
    let answer = host.call("query", json!({"listen": true}));
    let Some(port) = answer["listening"].as_u64() else {
        note("no listener", &answer.to_string());
        return;
    };
    let attempt = |label: &str| {
        let result = std::net::TcpStream::connect_timeout(
            &format!("127.0.0.1:{port}").parse().unwrap(),
            std::time::Duration::from_secs(3),
        )
        .and_then(|stream| {
            stream.set_read_timeout(Some(std::time::Duration::from_secs(3)))?;
            let mut line = String::new();
            std::io::BufReader::new(stream).read_line(&mut line)?;
            Ok(line)
        });
        note(label, &format!("{result:?}"));
    };
    attempt("A exemption only");
    filters("filters before");

    match pom_appcontainer::allow_inbound_loopback(&sid) {
        Ok(()) => attempt("D POM's inbound permit"),
        Err(error) => note("D POM's inbound permit not added", &error.to_string()),
    }
    if let Err(error) = pom_appcontainer::remove_inbound_loopback(&sid) {
        note("D removal", &error.to_string());
    }
    attempt("D after removal");

    let debug = Command::new("CheckNetIsolation.exe")
        .args(["LoopbackExempt", "-is", &format!("-p={sid_text}")])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    std::thread::sleep(std::time::Duration::from_secs(3));
    attempt("C CheckNetIsolation -is running");
    filters("filters while -is runs");
    if let Ok(mut debug) = debug {
        let _ = debug.kill();
    } else {
        note("C", &format!("{debug:?}"));
    }
}
