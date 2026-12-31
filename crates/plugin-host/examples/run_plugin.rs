//! Temporary probe: runs a real plugin release inside its AppContainer, with
//! the folders, junction and environment the node gives it.
#[cfg(not(windows))]
fn main() {}

#[cfg(windows)]
fn main() {
    use serde_json::{json, Value};
    use std::io::{Read, Write};
    use std::process::{Command, Stdio};
    let args: Vec<String> = std::env::args().collect();
    if args[1] == "final" {
        for path in &args[2..] { final_names(path); }
        return;
    }
    let (host, dll, code, data) = (&args[1], &args[2], &args[3], std::path::PathBuf::from(&args[4]));
    let home = data.join(code);
    let user = home.join("home");
    let tmp = home.join("tmp");
    let folder = data.join(format!("{code}.sandbox"));
    let workspace = data.join("workspace");
    let (roaming, local) = (user.join("AppData").join("Roaming"), user.join("AppData").join("Local"));
    for d in [&home, &user, &tmp, &folder, &workspace, &roaming, &local] {
        std::fs::create_dir_all(d).unwrap();
    }
    let link = folder.join(code);
    if std::fs::symlink_metadata(&link).is_err() {
        assert!(Command::new("cmd").args(["/C", "mklink", "/J"]).arg(&link).arg(&home).status().unwrap().success());
    }
    let install = std::path::Path::new(dll).parent().unwrap().to_path_buf();
    let name = enterprise_protocol::app_container_name(code, &home.to_string_lossy());
    let grants = data.join(format!("{code}.sandbox-grants.json"));
    let sid = pom_appcontainer::profile(&name, &name).unwrap();
    if std::env::var_os("BOX").is_none() {
    // Not an administrator: these two may be refused, and pipes do not need them.
    println!("LOOPBACK {:?} {:?}", pom_appcontainer::add_loopback_exemption(&sid), pom_appcontainer::allow_inbound_loopback(&sid));
    }
    if std::env::var_os("OPEN").is_some() {
        for folder in pom_appcontainer::ancestors([home.as_path(), install.as_path()]) {
            println!("OPEN {} {:?}", folder.display(), pom_appcontainer::open_ancestor(&folder));
        }
    }
    if code == "exec" {
        let g = pom_appcontainer::policy_grants(&[home.to_string_lossy().into_owned()], &[install.to_string_lossy().into_owned()], std::path::Path::new(host));
        println!("{:?}", pom_appcontainer::grant_all(&sid, &g, &grants));
        for (k, v) in [("HOME", &user), ("USERPROFILE", &user), ("APPDATA", &roaming), ("LOCALAPPDATA", &local), ("TEMP", &tmp), ("TMP", &tmp)] {
            std::env::set_var(k, v);
        }
        let rest: Vec<std::ffi::OsString> = args[5..].iter().map(Into::into).collect();
        let p = pom_appcontainer::spawn(&sid, std::path::Path::new(dll), &rest, Some(&home)).unwrap();
        let code = p.wait().unwrap();
        println!("RESULT exit {code}");
        std::process::exit(code as i32);
    }
    let models = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}/v1", models.local_addr().unwrap());
    std::thread::spawn(move || {
        for s in models.incoming().flatten() {
            let mut s = s;
            let mut b = [0u8; 8192];
            let _ = s.read(&mut b);
            let body = r#"{"object":"list","data":[{"id":"mock","object":"model","context_length":8192,"max_tokens":1024}]}"#;
            let _ = write!(s, "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len());
        }
    });
    let policy = json!({
        "read_write": [&home, &folder, &workspace], "read_only": [&install],
        "pid_namespace": false,
        "app_container": {"name": name, "home": &home, "grants": &grants},
    });
    let boxed = std::env::var_os("NOBOX").is_none();
    let mut child = Command::new(host);
    if boxed {
        child.env("POM_PLUGIN_SANDBOX", policy.to_string()).env("POM_PLUGIN_DB", folder.join(format!("{code}.db")));
    } else {
        child.env("POM_PLUGIN_DB", data.join(format!("{code}.db")));
    }
    let mut child = child
        .arg(dll).arg(code)
        .env("HOME", &user).env("USERPROFILE", &user).env("APPDATA", &roaming).env("LOCALAPPDATA", &local)
        .env("TMPDIR", &tmp).env("TEMP", &tmp).env("TMP", &tmp)
        .stdin(Stdio::piped()).stdout(Stdio::piped())
        .spawn().unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = child.stdout.take().unwrap();
    let mut id = 0u64;
    let mut call = |method: &str, payload: Value| -> Value {
        id += 1;
        let body = json!({"id": id, "method": method, "payload": payload}).to_string();
        stdin.write_all(&(body.len() as u32).to_be_bytes()).unwrap();
        stdin.write_all(body.as_bytes()).unwrap();
        stdin.flush().unwrap();
        let mut p = [0u8; 4];
        stdout.read_exact(&mut p).unwrap();
        let mut a = vec![0u8; u32::from_be_bytes(p) as usize];
        stdout.read_exact(&mut a).unwrap();
        serde_json::from_slice(&a).unwrap()
    };
    println!("READY {}", call("ready", Value::Null));
    println!("CONFIGURE {}", call("query", json!({"operation":"host.configure","gateway":{"openai_base_url":base,"api_key":"k"},"workspace_root":&workspace})));
    let mut last = String::new();
    let mut good = false;
    for _ in 0..240 {
        let up = call("query", json!({"operation":"ui.upstream"}));
        let text = up.to_string();
        let text = text.split_once(",\"ok\"").map(|x| x.1.to_owned()).unwrap_or(text); if text != last { println!("UPSTREAM {text}"); last = text; }
        let r = &up["result"];
        if r["port"].is_u64() {
            good = true;
            // The terminal, from outside, as the node's proxy reaches it.
            if let Some(check) = args.get(5) {
                let s = Command::new("node").arg(check).arg(r.to_string()).status().unwrap();
                good = s.success();
            }
            break;
        }
        if r["status"] == "error" { break; }
        std::thread::sleep(std::time::Duration::from_secs(1));
    }
    let _ = call("shutdown", Value::Null);
    let _ = child.wait();
    println!("RESULT {}", if good { "OK" } else { "FAILED" });
    std::process::exit(if good { 0 } else { 1 });
}

#[cfg(windows)]
fn final_names(path: &str) {
    use std::os::windows::{ffi::OsStrExt, fs::OpenOptionsExt, io::AsRawHandle};
    #[link(name = "kernel32")]
    extern "system" {
        fn GetFinalPathNameByHandleW(h: *mut core::ffi::c_void, p: *mut u16, n: u32, f: u32) -> u32;
        fn GetLongPathNameW(a: *const u16, b: *mut u16, n: u32) -> u32;
    }
    println!("canonicalize {path}: {:?}", std::fs::canonicalize(path));
    match std::fs::OpenOptions::new().access_mode(0).custom_flags(0x0200_0000).open(path) {
        Ok(f) => for (n, flags) in [("normalized dos", 0), ("opened dos", 8), ("normalized guid", 1), ("normalized nt", 2), ("opened nt", 10), ("opened none", 12), ("normalized none", 4)] {
            let mut b = [0u16; 1024];
            let r = unsafe { GetFinalPathNameByHandleW(f.as_raw_handle().cast(), b.as_mut_ptr(), 1024, flags) };
            println!("  {n}: {}", if r == 0 { format!("{}", std::io::Error::last_os_error()) } else { String::from_utf16_lossy(&b[..r as usize]) });
        },
        Err(e) => println!("  open: {e}"),
    }
    let w: Vec<u16> = std::ffi::OsStr::new(path).encode_wide().chain([0]).collect();
    let mut b = [0u16; 1024];
    let r = unsafe { GetLongPathNameW(w.as_ptr(), b.as_mut_ptr(), 1024) };
    println!("  long: {r} {}", std::io::Error::last_os_error());
}
