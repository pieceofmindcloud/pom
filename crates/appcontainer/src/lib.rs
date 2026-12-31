//! The Windows plugin sandbox: one AppContainer per plugin of a node
//! (design: `docs/superpowers/specs/2026-11-27-plugin-sandbox-design.md`,
//! "Windows").
//!
//! - [`profile`] creates the AppContainer profile (or finds the one already
//!   there) and gives its SID.
//! - [`grant_all`] gives that SID access to the policy's folders by adding an
//!   inheritable entry to each folder's ACL (granted, never relabelled: other
//!   programs keep their access), and records every grant first, so
//!   [`remove`] can take them back on uninstall. Windows walks the whole tree
//!   of a folder the first time; the record marks a grant finished only after
//!   the walk, so a walk cut halfway is done again, and a finished one costs
//!   one ACL read on later starts.
//! - [`open_ancestor`] lets every plugin's AppContainer ask what the folders
//!   above its own are (their attributes: never a listing, a read or anything
//!   below), through a capability of POM's own ([`PATHS_CAPABILITY`]). Without
//!   it a program that resolves its path from the drive down is refused at
//!   `C:\\`: Node.js ends with `EPERM: lstat 'C:\\'` before its first line. The
//!   drive and `C:\\Users` need an administrator, once per machine.
//! - [`spawn`] starts a program inside the AppContainer with this process's
//!   standard handles, and nothing else, inherited.
//! - [`loopback_exempt`] and [`add_loopback_exemption`]: an AppContainer
//!   cannot reach a loopback server outside it (the node's API) unless
//!   Windows lists it as exempt.
//! - [`allow_inbound_loopback`]: the exemption is outbound only; a process
//!   outside (the node's proxy to a plugin's screen, its engine calls) still
//!   cannot reach a loopback server inside, because a filter of the Windows
//!   Filtering Platform drops it (measured on the CI runner; `CheckNetIsolation
//!   LoopbackExempt -is` lifts it only while it runs). POM adds a persistent
//!   hard permit of its own for that AppContainer, loopback only, in a sublayer
//!   of its own. Both need an administrator, so the node asks once through UAC.
//!
//! The network is not filtered otherwise, as on Linux and macOS: every
//! AppContainer gets the client, server and private network capabilities.
//!
//! Outside Windows only the grants record and the command line quoting are
//! compiled (and tested); the node and the host call the rest under
//! `cfg(windows)`.

use serde::{Deserialize, Serialize};
use std::io;
use std::path::{Path, PathBuf};

/// What a folder is opened for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Access {
    ReadWrite,
    /// Read and run: install folders, extra read paths, the host itself.
    ReadOnly,
}

/// One folder (or file) an AppContainer is given access to, as the grants
/// record lists it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Grant {
    pub path: String,
    pub access: Access,
    /// Set once Windows finished giving the access to everything below the
    /// folder: a grant cut halfway (a host stopped during a long first walk)
    /// stays unset and is applied again.
    #[serde(default)]
    pub applied: bool,
}

impl Grant {
    pub fn new(path: impl Into<String>, access: Access) -> Self {
        Self {
            path: path.into(),
            access,
            applied: false,
        }
    }

    fn same(&self, other: &Grant) -> bool {
        self.path == other.path && self.access == other.access
    }
}

/// The grants a host policy asks for: its read-write folders, its read-only
/// folders and the host executable alone, never the executable's folder (on
/// Windows that folder is POM's home, with `pom.json` and the node's key).
pub fn policy_grants(read_write: &[String], read_only: &[String], host: &Path) -> Vec<Grant> {
    read_write
        .iter()
        .map(|path| Grant::new(path.clone(), Access::ReadWrite))
        .chain(
            read_only
                .iter()
                .map(|path| Grant::new(path.clone(), Access::ReadOnly)),
        )
        .chain(std::iter::once(Grant::new(
            host.to_string_lossy(),
            Access::ReadOnly,
        )))
        .collect()
}

/// The capability every plugin's AppContainer carries so that one entry on a
/// folder above the plugins' own serves them all: Windows' capability SID for
/// the name `pieceOfMind.pluginPaths` (SHA-256 of the name in upper case).
pub const PATHS_CAPABILITY: &str = "S-1-15-3-1024-3368003566-2232006867-1565970844-113581449-1657878882-1617626805-2593814329-3613948982";

/// The folders above `paths` on a local drive, the drive first, each once.
/// The paths themselves are left out: they have grants of their own.
pub fn ancestors<'a>(paths: impl IntoIterator<Item = &'a Path>) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = Vec::new();
    for path in paths {
        let text = path.to_string_lossy();
        let text = text.strip_prefix(r"\\?\").unwrap_or(&text);
        let bytes = text.as_bytes();
        if bytes.len() < 3 || !bytes[0].is_ascii_alphabetic() || bytes[1] != b':' {
            continue;
        }
        let mut folder = format!("{}\\", &text[..2]);
        let parts: Vec<&str> = text[2..]
            .split(['\\', '/'])
            .filter(|part| !part.is_empty())
            .collect();
        for (index, _) in parts.iter().enumerate() {
            let known = found
                .iter()
                .any(|seen| seen.to_string_lossy().eq_ignore_ascii_case(&folder));
            if !known {
                found.push(PathBuf::from(&folder));
            }
            if index > 0 {
                folder.push('\\');
            }
            folder.push_str(parts[index]);
        }
    }
    found
}

/// The grants a record lists; an absent record lists none.
pub fn read_record(record: &Path) -> io::Result<Vec<Grant>> {
    match std::fs::read(record) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(error) => Err(error),
    }
}

/// Whether `listed` has `grant` as fully applied.
pub fn recorded_as_applied(listed: &[Grant], grant: &Grant) -> bool {
    listed
        .iter()
        .any(|entry| entry.same(grant) && entry.applied)
}

/// Lists `grant` in the record as `applied` or not, keeping every other
/// entry: a folder granted by an earlier release stays to be taken back on
/// uninstall.
pub fn record_grant(record: &Path, grant: &Grant, applied: bool) -> io::Result<()> {
    let mut listed = read_record(record)?;
    match listed.iter_mut().find(|entry| entry.same(grant)) {
        Some(entry) if entry.applied == applied => return Ok(()),
        Some(entry) => entry.applied = applied,
        None => listed.push(Grant {
            applied,
            ..grant.clone()
        }),
    }
    if let Some(parent) = record.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let partial = record.with_extension("partial");
    std::fs::write(&partial, serde_json::to_vec_pretty(&listed)?)?;
    std::fs::rename(partial, record)
}

/// Appends `arg` to a Windows command line, quoted the way
/// `CommandLineToArgvW` and the C runtime read it back.
pub fn push_quoted(line: &mut Vec<u16>, arg: &[u16]) {
    const QUOTE: u16 = b'"' as u16;
    const BACKSLASH: u16 = b'\\' as u16;
    let plain = !arg.is_empty()
        && !arg.iter().any(|&c| {
            c == b' ' as u16 || c == b'\t' as u16 || c == b'\n' as u16 || c == 0x0b || c == QUOTE
        });
    if !line.is_empty() {
        line.push(b' ' as u16);
    }
    if plain {
        line.extend_from_slice(arg);
        return;
    }
    line.push(QUOTE);
    let mut backslashes = 0;
    for &c in arg {
        if c == BACKSLASH {
            backslashes += 1;
            continue;
        }
        let doubled = if c == QUOTE {
            backslashes * 2 + 1
        } else {
            backslashes
        };
        line.extend(std::iter::repeat_n(BACKSLASH, doubled));
        line.push(c);
        backslashes = 0;
    }
    line.extend(std::iter::repeat_n(BACKSLASH, backslashes * 2));
    line.push(QUOTE);
}

#[cfg(windows)]
mod imp;
#[cfg(windows)]
pub use imp::*;
#[cfg(windows)]
mod wfp;
#[cfg(windows)]
pub use wfp::*;

/// The key of the WFP filter that lets processes outside reach the loopback
/// servers of the AppContainer `sid` (`S-1-15-2-...`), one per IP version:
/// derived, so adding it twice is a no-op and removing it needs no record.
pub fn inbound_loopback_filter_key(sid: &str, v6: bool) -> u128 {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(format!(
        "pom-inbound-loopback\0{sid}\0{}",
        if v6 { 6 } else { 4 }
    ));
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&digest[..16]);
    u128::from_be_bytes(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn quoted(args: &[&str]) -> String {
        let mut line = Vec::new();
        for arg in args {
            push_quoted(&mut line, &arg.encode_utf16().collect::<Vec<_>>());
        }
        String::from_utf16(&line).unwrap()
    }

    #[test]
    fn a_command_line_reads_back_as_the_same_arguments() {
        assert_eq!(
            quoted(&["C:\\pom\\host.exe", "probe"]),
            "C:\\pom\\host.exe probe"
        );
        assert_eq!(
            quoted(&["C:\\Program Files\\pom\\x.dll", ""]),
            "\"C:\\Program Files\\pom\\x.dll\" \"\""
        );
        assert_eq!(quoted(&["a \"b\""]), "\"a \\\"b\\\"\"");
        assert_eq!(quoted(&["C:\\with space\\"]), "\"C:\\with space\\\\\"");
        assert_eq!(quoted(&["x\\\\\"y z"]), "\"x\\\\\\\\\\\"y z\"");
    }

    #[test]
    fn the_folders_above_a_path_are_listed_once_from_the_drive_down() {
        let listed = |paths: &[&str]| -> Vec<String> {
            ancestors(paths.iter().map(Path::new))
                .iter()
                .map(|path| path.to_string_lossy().into_owned())
                .collect()
        };
        assert_eq!(
            listed(&[
                r"C:\Users\ana\pom\harness",
                r"\\?\c:\users\ana\pom\harness.sandbox",
                r"D:\models",
            ]),
            [
                r"C:\",
                r"C:\Users",
                r"C:\Users\ana",
                r"C:\Users\ana\pom",
                r"D:\"
            ]
        );
        assert!(listed(&[
            r"\\server\share\models",
            r"\\?\UNC\server\share",
            "/home/x",
            r"C:\"
        ])
        .is_empty());
    }

    #[test]
    fn the_paths_capability_is_the_sid_windows_derives_from_its_name() {
        use sha2::{Digest, Sha256};
        let name: Vec<u8> = "PIECEOFMIND.PLUGINPATHS"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        let sid = Sha256::digest(name)
            .chunks(4)
            .fold("S-1-15-3-1024".to_owned(), |sid, part| {
                format!("{sid}-{}", u32::from_le_bytes(part.try_into().unwrap()))
            });
        assert_eq!(sid, PATHS_CAPABILITY);
    }

    #[test]
    fn each_app_container_and_ip_version_has_its_own_filter_key() {
        let a = inbound_loopback_filter_key("S-1-15-2-1", false);
        assert_eq!(a, inbound_loopback_filter_key("S-1-15-2-1", false));
        assert_ne!(a, inbound_loopback_filter_key("S-1-15-2-1", true));
        assert_ne!(a, inbound_loopback_filter_key("S-1-15-2-2", false));
    }

    #[test]
    fn the_record_keeps_every_grant_once_and_knows_which_finished() {
        let folder = tempfile::tempdir().unwrap();
        let record = folder.path().join("data").join("vllm.sandbox-grants.json");
        assert!(read_record(&record).unwrap().is_empty());
        let host = Path::new("C:\\pom\\pom-plugin-host.exe");
        let grants = policy_grants(
            &["C:\\pom\\vllm".into()],
            &["C:\\pom\\plugins\\vllm".into()],
            host,
        );
        assert_eq!(grants.len(), 3);
        assert_eq!(grants[2].path, "C:\\pom\\pom-plugin-host.exe");
        assert_eq!(grants[2].access, Access::ReadOnly);

        record_grant(&record, &grants[0], false).unwrap();
        record_grant(&record, &grants[1], true).unwrap();
        let listed = read_record(&record).unwrap();
        assert!(!recorded_as_applied(&listed, &grants[0]), "cut halfway");
        assert!(recorded_as_applied(&listed, &grants[1]));
        record_grant(&record, &grants[0], true).unwrap();
        record_grant(&record, &grants[0], true).unwrap();
        let listed = read_record(&record).unwrap();
        assert_eq!(listed.len(), 2);
        assert!(recorded_as_applied(&listed, &grants[0]));
        assert!(!recorded_as_applied(&listed, &grants[2]));
    }

    #[test]
    fn a_record_without_the_applied_flag_reads_as_not_applied() {
        let listed: Vec<Grant> =
            serde_json::from_str(r#"[{"path":"C:\\h","access":"read_write"}]"#).unwrap();
        assert!(!recorded_as_applied(
            &listed,
            &Grant::new("C:\\h", Access::ReadWrite)
        ));
    }
}
