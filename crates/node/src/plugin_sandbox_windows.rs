//! The node's part of the Windows plugin sandbox (`crates/appcontainer`),
//! done before a sandboxed plugin's host starts ([`prepare`]), outside the
//! time the node waits for the host's `ready`: the first grant of a large
//! folder (a workspace with `node_modules`) makes Windows walk all of it.
//!
//! The plugin's AppContainer must also be exempt
//! from the loopback block, or neither the plugin reaches the node's API nor
//! the node reaches the plugin's servers. Windows keeps the exemption list
//! for good, and only an administrator changes it, so the first start of
//! each sandboxed plugin asks through UAC (`pom.exe --plugin-loopback-helper`,
//! as the firewall rules do) and later starts find it there.
//!
//! A refusal is a refusal to start (`sandbox_unavailable:`), never a plugin
//! running without its network. The same plugin is not asked again for
//! [`ASK_AGAIN_AFTER`], so a start retried in a loop cannot pile up prompts;
//! prompts for several plugins come one at a time.

use anyhow::{anyhow, Result};
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// How long a declined exemption is not asked for again.
const ASK_AGAIN_AFTER: Duration = Duration::from_secs(10 * 60);

/// One UAC prompt at a time, and when each AppContainer was last declined.
static DECLINED: Mutex<Option<HashMap<String, Instant>>> = Mutex::new(None);

fn unavailable(error: impl std::fmt::Display) -> anyhow::Error {
    anyhow!("sandbox_unavailable: {error}")
}

/// Creates the plugin's AppContainer profile, gives it the policy's folders
/// and the host executable, and makes sure it is exempt from the loopback
/// block. Blocking; the host does the same grants again at start, which then
/// cost one ACL read each.
pub(crate) fn prepare(
    policy: &enterprise_protocol::HostSandboxPolicy,
    host: &std::path::Path,
) -> Result<()> {
    let container = policy
        .app_container
        .as_ref()
        .ok_or_else(|| unavailable("the policy names no AppContainer"))?;
    let sid = pom_appcontainer::profile(&container.name, &container.name).map_err(unavailable)?;
    let grants = pom_appcontainer::policy_grants(&policy.read_write, &policy.read_only, host);
    let record = std::path::Path::new(&container.grants);
    for warning in pom_appcontainer::grant_all(&sid, &grants, record).map_err(unavailable)? {
        tracing::warn!(app_container = %container.name, "plugin sandbox: no access granted to {warning}");
    }
    ensure_loopback_exemption(&container.name)
}

/// Makes sure the AppContainer `name` is exempt from the loopback block,
/// asking for it through UAC when it is not. Blocking.
pub(crate) fn ensure_loopback_exemption(name: &str) -> Result<()> {
    let sid = pom_appcontainer::derive(name).map_err(unavailable)?;
    if pom_appcontainer::loopback_exempt(&sid).map_err(unavailable)? {
        return Ok(());
    }
    let mut declined = DECLINED
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    // Another start may have been granted while this one waited for the lock.
    if pom_appcontainer::loopback_exempt(&sid).map_err(unavailable)? {
        return Ok(());
    }
    let declined = declined.get_or_insert_with(HashMap::new);
    if let Some(when) = declined.get(name) {
        if when.elapsed() < ASK_AGAIN_AFTER {
            return Err(unavailable(
                "the loopback exemption was declined; open the plugin again in a few minutes to be asked again",
            ));
        }
    }
    let asked =
        crate::windows_firewall::launch_elevated(&format!("--plugin-loopback-helper {name}"));
    if pom_appcontainer::loopback_exempt(&sid).map_err(unavailable)? {
        declined.remove(name);
        tracing::info!(app_container = %name, "plugin AppContainer exempt from the loopback block");
        return Ok(());
    }
    declined.insert(name.to_owned(), Instant::now());
    Err(unavailable(match asked {
        Ok(()) => "the loopback exemption did not take".to_owned(),
        Err(error) => format!("the loopback exemption was not granted: {error:#}"),
    }))
}

/// The elevated child: lists the AppContainer `name` as exempt.
pub(crate) fn run_loopback_helper(name: &str) -> Result<()> {
    let sid = pom_appcontainer::derive(name)?;
    pom_appcontainer::add_loopback_exemption(&sid)?;
    Ok(())
}
