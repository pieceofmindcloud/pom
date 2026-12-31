//! The node's part of the Windows plugin sandbox (`crates/appcontainer`),
//! done before a sandboxed plugin's host starts ([`prepare`]), outside the
//! time the node waits for the host's `ready`: the first grant of a large
//! folder (a workspace with `node_modules`) makes Windows walk all of it.
//!
//! The plugin's AppContainer also needs two network permissions, or the
//! network would not be as open as on Linux and macOS: the loopback exemption
//! (the plugin reaches the node's API) and POM's inbound loopback permit (the
//! node reaches the plugin's servers: the proxy to its screen, engine calls;
//! the exemption alone does not allow that). Windows keeps both for good and
//! only an administrator adds them, so the first start of each sandboxed
//! plugin asks through UAC (`pom.exe --plugin-loopback-helper`, as the
//! firewall rules do). Whether the permit is in place cannot be read without
//! an administrator, so a marker beside the grants record
//! (`<code>.sandbox-grants.loopback`) says the helper finished.
//!
//! The same prompt opens the folders above the plugin's own to one question,
//! what they are (`pom_appcontainer::open_ancestor`): the user's folders need
//! no administrator, the drive and `C:\Users` do, once per machine. Without it
//! every Node.js program ends at its start (`EPERM: lstat 'C:\'`). The marker
//! lists the folders the helper was already asked for, so one Windows does not
//! let be changed is not a prompt at every start.
//!
//! A refusal is a refusal to start (`sandbox_unavailable:`), never a plugin
//! running without its network. The same plugin is not asked again for
//! [`ASK_AGAIN_AFTER`], so a start retried in a loop cannot pile up prompts;
//! an operator who asks for it (install, activate, try again) is asked at once
//! ([`ask_again`]). Prompts for several plugins come one at a time.

use anyhow::{anyhow, Result};
use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// How long a declined permission is not asked for again.
const ASK_AGAIN_AFTER: Duration = Duration::from_secs(10 * 60);

/// One UAC prompt at a time.
static PROMPT: Mutex<()> = Mutex::new(());

/// When each AppContainer was last declined. Never held during a prompt.
static DECLINED: Mutex<Option<HashMap<String, Instant>>> = Mutex::new(None);

fn declined<T>(use_it: impl FnOnce(&mut HashMap<String, Instant>) -> T) -> T {
    let mut declined = DECLINED
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    use_it(declined.get_or_insert_with(HashMap::new))
}

/// The operator asked for a plugin to start: earlier refusals no longer count.
pub(crate) fn ask_again() {
    declined(HashMap::clear);
}

fn unavailable(error: impl std::fmt::Display) -> anyhow::Error {
    anyhow!("sandbox_unavailable: {error}")
}

/// The marker that the elevated helper finished for this plugin.
fn loopback_marker(grants: &Path) -> PathBuf {
    grants.with_extension("loopback")
}

/// Creates the plugin's AppContainer profile, gives it the policy's folders
/// and the host executable, and makes sure its loopback permissions are in
/// place. Blocking; the host does the same grants again at start, which then
/// cost one ACL read each.
pub(crate) fn prepare(policy: &enterprise_protocol::HostSandboxPolicy, host: &Path) -> Result<()> {
    let container = policy
        .app_container
        .as_ref()
        .ok_or_else(|| unavailable("the policy names no AppContainer"))?;
    let sid = pom_appcontainer::profile(&container.name, &container.name).map_err(unavailable)?;
    let grants = pom_appcontainer::policy_grants(&policy.read_write, &policy.read_only, host);
    let record = Path::new(&container.grants);
    for warning in pom_appcontainer::grant_all(&sid, &grants, record).map_err(unavailable)? {
        tracing::warn!(app_container = %container.name, "plugin sandbox: no access granted to {warning}");
    }
    let folders: Vec<PathBuf> = grants
        .iter()
        .map(|grant| PathBuf::from(&grant.path))
        .filter(|path| path.exists())
        .flat_map(|path| [path.canonicalize().ok(), Some(path)])
        .flatten()
        .collect();
    let above = pom_appcontainer::ancestors(folders.iter().map(PathBuf::as_path));
    ensure_permissions(&container.name, &loopback_marker(record), &above)
}

/// The folders of `above` still closed to the plugins, after opening those
/// this account may open by itself.
fn still_closed(above: &[PathBuf]) -> Vec<PathBuf> {
    above
        .iter()
        .filter(|folder| {
            !pom_appcontainer::ancestor_open(folder).unwrap_or(false)
                && pom_appcontainer::open_ancestor(folder).is_err()
        })
        .cloned()
        .collect()
}

/// Makes sure the AppContainer `name` has the loopback exemption, POM's
/// inbound permit and the folders `above` its own open, asking for what is
/// missing through one UAC prompt.
fn ensure_permissions(name: &str, marker: &Path, above: &[PathBuf]) -> Result<()> {
    let sid = pom_appcontainer::derive(name).map_err(unavailable)?;
    // The folders to ask an administrator for, or `None` when nothing is missing.
    let missing = || -> Result<Option<Vec<PathBuf>>> {
        let asked = std::fs::read_to_string(marker);
        let loopback =
            asked.is_ok() && pom_appcontainer::loopback_exempt(&sid).map_err(unavailable)?;
        let asked = asked.unwrap_or_default();
        let closed: Vec<PathBuf> = still_closed(above)
            .into_iter()
            .filter(|folder| !asked.lines().any(|line| Path::new(line) == folder))
            .collect();
        Ok((!loopback || !closed.is_empty()).then_some(closed))
    };
    if missing()?.is_none() {
        return Ok(());
    }
    let _prompt = PROMPT
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    // Another start may have been granted while this one waited for the lock.
    let Some(closed) = missing()? else {
        return Ok(());
    };
    if declined(|declined| {
        declined
            .get(name)
            .is_some_and(|when| when.elapsed() < ASK_AGAIN_AFTER)
    }) {
        return Err(unavailable(crate::windows_firewall::ELEVATION_DECLINED));
    }
    let mut parameters = Vec::new();
    for argument in ["--plugin-loopback-helper", name] {
        pom_appcontainer::push_quoted(
            &mut parameters,
            &argument.encode_utf16().collect::<Vec<_>>(),
        );
    }
    for folder in &closed {
        for argument in [OsStr::new("--plugin-path"), folder.as_os_str()] {
            pom_appcontainer::push_quoted(
                &mut parameters,
                &argument.encode_wide().collect::<Vec<_>>(),
            );
        }
    }
    let asked = crate::windows_firewall::launch_elevated(OsString::from_wide(&parameters));
    if asked.is_ok() && pom_appcontainer::loopback_exempt(&sid).map_err(unavailable)? {
        let mut done = std::fs::read_to_string(marker).unwrap_or_default();
        if done.is_empty() {
            done = name.to_owned();
        }
        for folder in &closed {
            done.push('\n');
            done.push_str(&folder.to_string_lossy());
        }
        std::fs::write(marker, done).map_err(unavailable)?;
        for folder in still_closed(&closed) {
            tracing::warn!(app_container = %name, folder = %folder.display(), "plugin sandbox: Windows did not let this folder answer plugins what it is; Node.js plugins may not start");
        }
        declined(|declined| declined.remove(name));
        tracing::info!(app_container = %name, "plugin AppContainer may use loopback both ways");
        return Ok(());
    }
    declined(|declined| declined.insert(name.to_owned(), Instant::now()));
    Err(unavailable(match asked {
        Ok(()) => "the loopback exemption did not take".to_owned(),
        Err(error) => format!("{error:#}"),
    }))
}

/// The elevated child: the loopback exemption and POM's inbound permit for
/// the AppContainer `name`, and the folders above the plugins' own (one that
/// Windows refuses does not undo the rest; the node logs it).
pub(crate) fn run_loopback_helper(name: &str, above: &[PathBuf]) -> Result<()> {
    let sid = pom_appcontainer::derive(name)?;
    pom_appcontainer::add_loopback_exemption(&sid)?;
    pom_appcontainer::allow_inbound_loopback(&sid)?;
    for folder in above {
        let _ = pom_appcontainer::open_ancestor(folder);
    }
    Ok(())
}
