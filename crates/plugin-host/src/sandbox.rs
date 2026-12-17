//! The plugin sandbox, applied before the plugin library is loaded, so the
//! plugin and every process it starts inherit it. Design:
//! `docs/superpowers/specs/2026-11-27-plugin-sandbox-design.md`; measurements:
//! `docs/reports/2026-11-27-plugin-sandbox-linux-spike.md`.
//!
//! The node hands the policy in `POM_PLUGIN_SANDBOX` only for a plugin whose
//! release declares a sandbox; without it the host runs the plugin as before.
//!
//! Linux, in order:
//! 1. The extra layer, when asked and allowed: a forked probe checks that an
//!    unprivileged user namespace can be mapped (Ubuntu's AppArmor and
//!    Docker's seccomp refuse it by default), then the host enters user, PID,
//!    mount and IPC namespaces and forks; the child is PID 1 of the new
//!    namespace and goes on as the host, with a fresh `/proc` and its own
//!    `/tmp` and `/dev/shm` (granted to it; on the baseline `/tmp` is not). The parent only waits and exits with its status.
//! 2. `no_new_privs`, then Landlock: the files of the policy, the signal and
//!    abstract-socket scopes. ABI 6 at least, or the host refuses to load.
//! 3. A seccomp filter that answers EPERM to `ptrace`, cross-process memory
//!    calls and the calls a plugin never needs.
//!
//! The network is not filtered: Landlock rules are per port, never per
//! address, so they cannot tell loopback from the internet.
//!
//! macOS: the policy becomes a Seatbelt (SBPL) profile handed to
//! `sandbox_init` (`macos::profile`): deny by default, read the system and the
//! policy's read-only folders, read and write the policy's read-write folders,
//! no access to other processes; the network and the GPU (Metal goes through
//! IOKit and Mach services) stay open. The level is `baseline`.
//!
//! Windows: an AppContainer of the plugin's own (`appcontainer::apply`, with
//! `crates/appcontainer`). A process cannot move itself into one, so the host
//! started by the node gives the AppContainer access to the policy's folders
//! and to its own executable, starts a copy of itself inside it with the same
//! arguments and standard handles, waits, and exits with its status (as the
//! parent does around the Linux PID namespace). The copy sees it is inside
//! and goes on as the host; the level is `app_container`. Processes outside
//! the AppContainer, other plugins' included, cannot be opened from it. The
//! network is not filtered, as on Linux and macOS: the node lists the
//! AppContainer as exempt from the loopback block before it starts the host.
use enterprise_protocol::{HostSandboxPolicy, SandboxLevel};
use std::io;

/// Folders every program reads: libraries, runtimes, configuration, the
/// process and device information CUDA and Python read.
#[cfg(target_os = "linux")]
const SYSTEM_READ_ONLY: &[&str] = &[
    "/usr",
    "/lib",
    "/lib64",
    "/lib32",
    "/bin",
    "/sbin",
    "/etc",
    "/opt",
    "/sys",
    "/proc",
    "/app",
    "/run/nvidia-persistenced",
];

/// Devices every program opens. `/dev/shm` is shared with every other
/// process on the baseline (vLLM's tensor parallelism needs it); `/tmp` is
/// not granted there, the node points `TMPDIR` into the plugin's home.
#[cfg(target_os = "linux")]
const DEVICES: &[&str] = &[
    "/dev/null",
    "/dev/zero",
    "/dev/full",
    "/dev/random",
    "/dev/urandom",
    "/dev/tty",
    "/dev/pts",
    "/dev/ptmx",
    "/dev/shm",
];

/// The landlock ABI the baseline needs: signal and abstract-socket scopes.
#[cfg(target_os = "linux")]
const MIN_LANDLOCK_ABI: i32 = 6;

/// Applies the policy. `Ok(None)` on a system without a sandbox; an error
/// means the plugin must not be loaded.
pub fn apply(policy: &HostSandboxPolicy) -> io::Result<Option<SandboxLevel>> {
    #[cfg(target_os = "linux")]
    {
        linux::apply(policy).map(Some)
    }
    #[cfg(target_os = "macos")]
    {
        macos::apply(policy).map(Some)
    }
    #[cfg(windows)]
    {
        appcontainer::apply(policy).map(Some)
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
    {
        let _ = policy;
        Ok(None)
    }
}

/// The policy from the environment, when the node sent one.
pub fn policy_from_env() -> io::Result<Option<HostSandboxPolicy>> {
    match std::env::var(enterprise_protocol::HOST_SANDBOX_ENV) {
        Ok(json) => serde_json::from_str(&json).map(Some).map_err(|error| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("sandbox policy: {error}"),
            )
        }),
        Err(_) => Ok(None),
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use super::*;
    use landlock::{
        path_beneath_rules, Access, AccessFs, Ruleset, RulesetAttr, RulesetCreatedAttr,
        RulesetStatus, Scope, ABI,
    };
    use std::collections::BTreeMap;
    use std::ffi::CString;
    use std::path::Path;

    fn os_error(context: &str) -> io::Error {
        let error = io::Error::last_os_error();
        io::Error::new(error.kind(), format!("{context}: {error}"))
    }

    pub fn apply(policy: &HostSandboxPolicy) -> io::Result<SandboxLevel> {
        let abi = unsafe {
            libc::syscall(
                libc::SYS_landlock_create_ruleset,
                std::ptr::null::<u8>(),
                0,
                1,
            )
        } as i32;
        if abi < MIN_LANDLOCK_ABI {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                format!("sandbox_unavailable: Landlock ABI {abi} on this kernel, {MIN_LANDLOCK_ABI} needed (Linux 6.12)"),
            ));
        }
        let level = if policy.pid_namespace && user_namespace_allowed() {
            enter_namespaces()?;
            SandboxLevel::PidNamespace
        } else {
            SandboxLevel::Baseline
        };
        if unsafe { libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) } != 0 {
            return Err(os_error("no_new_privs"));
        }
        // Under the extra layer `/tmp` is a tmpfs of this plugin's own.
        landlock(policy, level == SandboxLevel::PidNamespace)?;
        seccomp()?;
        Ok(level)
    }

    /// A forked child tries to map a user namespace, so a refusal (which
    /// would leave this process unmapped) never happens here.
    fn user_namespace_allowed() -> bool {
        let child = unsafe { libc::fork() };
        if child == 0 {
            let (uid, gid) = unsafe { (libc::getuid(), libc::getgid()) };
            let code = if unsafe { libc::unshare(libc::CLONE_NEWUSER) } != 0 {
                2
            } else if map_ids(uid, gid).is_err() {
                3
            } else {
                0
            };
            unsafe { libc::_exit(code) };
        }
        if child < 0 {
            return false;
        }
        let mut status = 0;
        unsafe { libc::waitpid(child, &mut status, 0) };
        let allowed = libc::WIFEXITED(status) && libc::WEXITSTATUS(status) == 0;
        if !allowed {
            let why = match libc::WEXITSTATUS(status) {
                2 => "unshare refused (seccomp or no user namespaces)",
                3 => "id maps refused (AppArmor userns restriction)",
                _ => "probe failed",
            };
            eprintln!("pom-plugin-host: sandbox extra layer unavailable, baseline only: {why}");
        }
        allowed
    }

    fn map_ids(uid: libc::uid_t, gid: libc::gid_t) -> io::Result<()> {
        std::fs::write("/proc/self/setgroups", "deny")?;
        std::fs::write("/proc/self/uid_map", format!("{uid} {uid} 1"))?;
        std::fs::write("/proc/self/gid_map", format!("{gid} {gid} 1"))
    }

    /// Enters the namespaces and forks; only the child returns. The parent
    /// waits for it and exits with its status, and the child dies with the
    /// parent (the node kills the parent it started).
    fn enter_namespaces() -> io::Result<()> {
        let (uid, gid) = unsafe { (libc::getuid(), libc::getgid()) };
        let flags =
            libc::CLONE_NEWUSER | libc::CLONE_NEWPID | libc::CLONE_NEWNS | libc::CLONE_NEWIPC;
        if unsafe { libc::unshare(flags) } != 0 {
            return Err(os_error("sandbox namespaces"));
        }
        map_ids(uid, gid)?;
        let child = unsafe { libc::fork() };
        if child < 0 {
            return Err(os_error("sandbox fork"));
        }
        if child > 0 {
            let mut status = 0;
            loop {
                let waited = unsafe { libc::waitpid(child, &mut status, 0) };
                if waited == child
                    || (waited < 0
                        && io::Error::last_os_error().raw_os_error() != Some(libc::EINTR))
                {
                    break;
                }
            }
            let code = if libc::WIFEXITED(status) {
                libc::WEXITSTATUS(status)
            } else {
                128 + libc::WTERMSIG(status)
            };
            unsafe { libc::_exit(code) };
        }
        // From inside the new namespace the parent shows as PID 0, so its
        // death cannot be checked here; if it died before this line, the
        // child still holds the node's pipes and ends at their EOF.
        unsafe { libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) };
        mount_private()
    }

    /// `/` private so nothing propagates out, then a `/proc` of this PID
    /// namespace and private `/tmp` and `/dev/shm`.
    fn mount_private() -> io::Result<()> {
        let none: *const libc::c_char = std::ptr::null();
        let root = CString::new("/").unwrap();
        if unsafe {
            libc::mount(
                none,
                root.as_ptr(),
                none,
                libc::MS_REC | libc::MS_PRIVATE,
                std::ptr::null(),
            )
        } != 0
        {
            return Err(os_error("make / private"));
        }
        let proc_ = CString::new("proc").unwrap();
        let proc_dir = CString::new("/proc").unwrap();
        let flags = libc::MS_NOSUID | libc::MS_NODEV | libc::MS_NOEXEC;
        if unsafe {
            libc::mount(
                proc_.as_ptr(),
                proc_dir.as_ptr(),
                proc_.as_ptr(),
                flags,
                std::ptr::null(),
            )
        } != 0
        {
            return Err(os_error("mount /proc"));
        }
        let tmpfs = CString::new("tmpfs").unwrap();
        for dir in ["/tmp", "/dev/shm"] {
            if !Path::new(dir).is_dir() {
                continue;
            }
            let target = CString::new(dir).unwrap();
            let options = CString::new("mode=1777").unwrap();
            if unsafe {
                libc::mount(
                    tmpfs.as_ptr(),
                    target.as_ptr(),
                    tmpfs.as_ptr(),
                    libc::MS_NOSUID | libc::MS_NODEV,
                    options.as_ptr().cast(),
                )
            } != 0
            {
                return Err(os_error(&format!("mount a private {dir}")));
            }
        }
        Ok(())
    }

    fn existing(paths: impl IntoIterator<Item = String>) -> Vec<String> {
        paths
            .into_iter()
            .filter(|path| Path::new(path).exists())
            .collect()
    }

    fn landlock(policy: &HostSandboxPolicy, private_tmp: bool) -> io::Result<()> {
        let abi = ABI::V6;
        let read_only =
            existing(
                SYSTEM_READ_ONLY
                    .iter()
                    .map(|path| (*path).to_owned())
                    .chain(policy.read_only.iter().cloned())
                    .chain(std::env::current_exe().ok().and_then(|exe| {
                        exe.parent().map(|dir| dir.to_string_lossy().into_owned())
                    })),
            );
        let mut read_write: Vec<String> = DEVICES.iter().map(|path| (*path).to_owned()).collect();
        read_write.extend(policy.read_write.iter().cloned());
        if private_tmp {
            read_write.push("/tmp".to_owned());
        }
        if policy.gpu {
            if let Ok(entries) = std::fs::read_dir("/dev") {
                for entry in entries.flatten() {
                    let name = entry.file_name().to_string_lossy().into_owned();
                    if name.starts_with("nvidia") || name == "dri" || name == "kfd" {
                        read_write.push(format!("/dev/{name}"));
                    }
                }
            }
        }
        let read_write = existing(read_write);
        let to_io = |error: landlock::RulesetError| {
            io::Error::other(format!("sandbox_unavailable: landlock: {error}"))
        };
        let status = Ruleset::default()
            .handle_access(AccessFs::from_all(abi))
            .map_err(to_io)?
            .scope(Scope::Signal | Scope::AbstractUnixSocket)
            .map_err(to_io)?
            .create()
            .map_err(to_io)?
            .add_rules(path_beneath_rules(&read_only, AccessFs::from_read(abi)))
            .map_err(to_io)?
            .add_rules(path_beneath_rules(&read_write, AccessFs::from_all(abi)))
            .map_err(to_io)?
            .restrict_self()
            .map_err(to_io)?;
        if status.ruleset != RulesetStatus::FullyEnforced {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                format!("sandbox_unavailable: landlock only {:?}", status.ruleset),
            ));
        }
        Ok(())
    }

    fn seccomp() -> io::Result<()> {
        use seccompiler::{BpfProgram, SeccompAction, SeccompFilter, SeccompRule};
        let denied = [
            libc::SYS_ptrace,
            libc::SYS_process_vm_readv,
            libc::SYS_process_vm_writev,
            libc::SYS_kcmp,
            libc::SYS_pidfd_getfd,
            libc::SYS_bpf,
            libc::SYS_perf_event_open,
            libc::SYS_userfaultfd,
            libc::SYS_unshare,
            libc::SYS_setns,
            libc::SYS_keyctl,
            libc::SYS_add_key,
            libc::SYS_request_key,
            libc::SYS_init_module,
            libc::SYS_finit_module,
            libc::SYS_delete_module,
            libc::SYS_kexec_load,
        ];
        let rules: BTreeMap<i64, Vec<SeccompRule>> =
            denied.iter().map(|call| (*call, Vec::new())).collect();
        let arch = std::env::consts::ARCH.try_into().map_err(|_| {
            io::Error::new(
                io::ErrorKind::Unsupported,
                "sandbox_unavailable: seccomp architecture",
            )
        })?;
        let filter = SeccompFilter::new(
            rules,
            SeccompAction::Allow,
            SeccompAction::Errno(libc::EPERM as u32),
            arch,
        )
        .map_err(|error| io::Error::other(format!("sandbox_unavailable: seccomp: {error}")))?;
        let program: BpfProgram = filter.try_into().map_err(|error| {
            io::Error::other(format!("sandbox_unavailable: seccomp: {error:?}"))
        })?;
        seccompiler::apply_filter(&program)
            .map_err(|error| io::Error::other(format!("sandbox_unavailable: seccomp: {error}")))
    }
}

#[cfg(windows)]
mod appcontainer {
    use super::*;
    use std::path::Path;

    fn unavailable(error: impl std::fmt::Display) -> io::Error {
        io::Error::other(format!("sandbox_unavailable: {error}"))
    }

    /// Outside the AppContainer: prepare it, run the host again inside and
    /// exit with its status (never returns). Inside: the level.
    pub fn apply(policy: &HostSandboxPolicy) -> io::Result<SandboxLevel> {
        if pom_appcontainer::in_app_container().map_err(unavailable)? {
            return Ok(SandboxLevel::AppContainer);
        }
        let container = policy
            .app_container
            .as_ref()
            .ok_or_else(|| unavailable("the policy names no AppContainer"))?;
        let sid =
            pom_appcontainer::profile(&container.name, &container.name).map_err(unavailable)?;
        // Normally the node granted all of it already, outside the time the
        // node waits for `ready`; then this is one ACL read per folder.
        let host = std::env::current_exe()?;
        let grants = pom_appcontainer::policy_grants(&policy.read_write, &policy.read_only, &host);
        for warning in pom_appcontainer::grant_all(&sid, &grants, Path::new(&container.grants))
            .map_err(unavailable)?
        {
            eprintln!("pom-plugin-host: sandbox: no access granted to {warning}");
        }
        let args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
        let home = Path::new(&container.home);
        let inside = pom_appcontainer::spawn(&sid, &host, &args, home.is_dir().then_some(home))
            .map_err(unavailable)?;
        let status = inside.wait()?;
        std::process::exit(status as i32);
    }
}

#[cfg(any(target_os = "macos", test))]
mod macos {
    use super::*;

    /// What every program reads on macOS: the system, the developer tools,
    /// Homebrew, and the device files a terminal or Python opens.
    const SYSTEM_READ_ONLY: &[&str] = &[
        "/System",
        "/usr",
        "/bin",
        "/sbin",
        "/Library",
        "/private/etc",
        "/private/var/db",
        "/opt",
        "/Applications/Xcode.app",
        "/Library/Developer",
        "/dev",
    ];

    /// Devices written by any program (a terminal's pseudo-terminals included).
    const DEVICE_WRITES: &[&str] = &[
        "/dev/null",
        "/dev/zero",
        "/dev/tty",
        "/dev/ptmx",
        "/dev/dtracehelper",
    ];

    /// Seatbelt matches resolved paths (`/tmp` is `/private/tmp`), so every
    /// folder is resolved when it exists.
    fn resolved(path: &str) -> String {
        std::fs::canonicalize(path)
            .map(|path| path.to_string_lossy().into_owned())
            .unwrap_or_else(|_| path.to_owned())
    }

    /// An SBPL string literal.
    fn quoted(path: &str) -> String {
        format!("\"{}\"", path.replace('\\', "\\\\").replace('"', "\\\""))
    }

    /// The Seatbelt profile for a policy.
    pub fn profile(policy: &HostSandboxPolicy) -> String {
        let subpaths = |paths: &mut dyn Iterator<Item = String>| {
            paths
                .map(|path| format!(" (subpath {})", quoted(&path)))
                .collect::<String>()
        };
        let read_write = subpaths(&mut policy.read_write.iter().map(|path| resolved(path)));
        let read_only = subpaths(
            &mut SYSTEM_READ_ONLY
                .iter()
                .map(|path| (*path).to_owned())
                .chain(policy.read_only.iter().map(|path| resolved(path))),
        );
        let devices = DEVICE_WRITES
            .iter()
            .map(|path| format!(" (literal {})", quoted(path)))
            .collect::<String>();
        format!(
            "(version 1)\n\
             (deny default)\n\
             (import \"system.sb\")\n\
             ; Itself and what it starts; nothing outside its tree.\n\
             (allow process-fork)\n\
             (allow process-exec)\n\
             (allow process-info* (target same-sandbox))\n\
             (allow signal (target same-sandbox))\n\
             (allow sysctl-read)\n\
             ; The network is not filtered yet, as on Linux.\n\
             (allow network*)\n\
             ; Services, shared memory and IOKit: Metal and the system frameworks.\n\
             (allow mach-lookup)\n\
             (allow mach-register)\n\
             (allow ipc-posix*)\n\
             (allow iokit-open)\n\
             (allow iokit-get-properties)\n\
             (allow user-preference-read)\n\
             ; Seeing that a folder exists is not reading it.\n\
             (allow file-read-metadata)\n\
             (allow file-read* (literal \"/\"){read_only})\n\
             (allow file-read* file-write*{read_write})\n\
             (allow file-write* file-ioctl{devices} (regex #\"^/dev/ttys[0-9]+$\"))\n"
        )
    }

    #[cfg(target_os = "macos")]
    extern "C" {
        fn sandbox_init(
            profile: *const libc::c_char,
            flags: u64,
            errorbuf: *mut *mut libc::c_char,
        ) -> libc::c_int;
        fn sandbox_free_error(errorbuf: *mut libc::c_char);
    }

    #[cfg(target_os = "macos")]
    pub fn apply(policy: &HostSandboxPolicy) -> io::Result<SandboxLevel> {
        let text = std::ffi::CString::new(profile(policy)).map_err(|_| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "sandbox profile with a NUL byte",
            )
        })?;
        let mut error: *mut libc::c_char = std::ptr::null_mut();
        // Flags 0: the first argument is the profile itself, not a named one.
        let status = unsafe { sandbox_init(text.as_ptr(), 0, &mut error) };
        if status != 0 {
            let message = if error.is_null() {
                "unknown error".to_owned()
            } else {
                let message = unsafe { std::ffi::CStr::from_ptr(error) }
                    .to_string_lossy()
                    .into_owned();
                unsafe { sandbox_free_error(error) };
                message
            };
            return Err(io::Error::other(format!(
                "sandbox_unavailable: sandbox_init: {message}"
            )));
        }
        Ok(SandboxLevel::Baseline)
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn the_profile_denies_by_default_and_grants_only_the_policy() {
            let policy = HostSandboxPolicy {
                read_write: vec!["/nonexistent/home".into()],
                read_only: vec!["/nonexistent/install \"x\"".into()],
                gpu: true,
                pid_namespace: false,
                app_container: None,
            };
            let text = profile(&policy);
            assert!(text.starts_with("(version 1)\n(deny default)"), "{text}");
            assert!(
                text.contains("(allow file-read* file-write* (subpath \"/nonexistent/home\"))"),
                "{text}"
            );
            assert!(
                text.contains("(subpath \"/nonexistent/install \\\"x\\\"\")"),
                "{text}"
            );
            assert!(
                text.contains("(allow signal (target same-sandbox))"),
                "{text}"
            );
            assert!(!text.contains("(allow signal)"), "{text}");
        }
    }
}
