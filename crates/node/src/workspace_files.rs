//! Reading and editing a file of the operator's workspace for an agent
//! (`pom.read_file`, `pom.edit_file`, `pom.write_file` on `/mcp`): only below
//! `workspace_root`, never a secret.
//!
//! The rules, in order: the path is relative to the workspace (or absolute
//! inside it) and has no `..`; it is resolved with its symlinks and must still
//! be inside the resolved workspace; no component may name a secret (`.env`,
//! keys, certificates, `.ssh`, cloud credentials, the node's config and
//! identity); the file must be text (no NUL byte) and is read up to
//! `MAX_FILE_BYTES`; the answer holds at most `MAX_ANSWER_BYTES`, and says
//! which lines it carries so the agent can ask for the next range.

use std::path::{Component, Path, PathBuf};

/// A larger file is refused: ask an agent with a shell for it.
pub(crate) const MAX_FILE_BYTES: u64 = 16 * 1024 * 1024;
/// What one answer carries at most; the rest is asked with `start_line`.
pub(crate) const MAX_ANSWER_BYTES: usize = 256 * 1024;

/// Whole names never read, compared without case.
const SECRET_NAMES: &[&str] = &[
    ".ssh",
    ".gnupg",
    ".aws",
    ".azure",
    ".kube",
    ".docker",
    ".netrc",
    ".npmrc",
    ".pypirc",
    ".git-credentials",
    ".pgpass",
    "credentials",
    "credentials.json",
    "secrets",
    "secrets.json",
    "secrets.yaml",
    "secrets.yml",
    "id_rsa",
    "id_dsa",
    "id_ecdsa",
    "id_ed25519",
    "authorized_keys",
    "known_hosts",
];

/// Endings of secret files, compared without case.
const SECRET_SUFFIXES: &[&str] = &[
    ".key",
    ".pem",
    ".p12",
    ".pfx",
    ".jks",
    ".keystore",
    ".crt",
    ".cer",
    ".der",
    ".gpg",
    ".asc",
    ".kdbx",
];

/// Whether one path component names something that may hold a secret.
fn is_secret(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    if lower == ".env" || lower.starts_with(".env.") {
        // `.env.example` and the like are templates, kept readable.
        return !(lower.ends_with(".example")
            || lower.ends_with(".sample")
            || lower.ends_with(".template"));
    }
    if SECRET_NAMES.contains(&lower.as_str()) {
        return true;
    }
    if lower.starts_with("id_rsa") || lower.starts_with("id_ed25519") {
        return true;
    }
    if SECRET_SUFFIXES.iter().any(|suffix| lower.ends_with(suffix)) {
        return true;
    }
    // The node's own config, identity and keys, wherever a copy sits.
    lower == brand::config_filename().to_ascii_lowercase()
        || (lower.starts_with(&format!(".{}-", brand::slug())) && lower.ends_with(".key"))
}

/// The file `requested` names inside `root`, or why it may not be read.
pub(crate) fn resolve(root: &Path, requested: &str) -> Result<PathBuf, String> {
    let requested = requested.trim();
    if requested.is_empty() {
        return Err("path is required".into());
    }
    let root = root
        .canonicalize()
        .map_err(|_| "the workspace folder does not exist on this node".to_string())?;
    let given = Path::new(requested);
    let relative = if given.is_absolute() {
        given
            .strip_prefix(&root)
            .map_err(|_| "the path is outside the workspace".to_string())?
            .to_path_buf()
    } else {
        given.to_path_buf()
    };
    for component in relative.components() {
        match component {
            Component::Normal(name) => {
                if is_secret(&name.to_string_lossy()) {
                    return Err("that file may hold secrets and is not readable".into());
                }
            }
            Component::CurDir => {}
            Component::ParentDir => return Err("the path may not contain ..".into()),
            Component::RootDir | Component::Prefix(_) => {
                return Err("the path is outside the workspace".into())
            }
        }
    }
    let full = root.join(&relative);
    let real = full
        .canonicalize()
        .map_err(|_| format!("no such file in the workspace: {requested}"))?;
    let inside = real
        .strip_prefix(&root)
        .map_err(|_| "the path leads outside the workspace".to_string())?;
    // A symlink may land on a secret under another name.
    if inside
        .components()
        .any(|component| is_secret(&component.as_os_str().to_string_lossy()))
    {
        return Err("that file may hold secrets and is not readable".into());
    }
    if !real.is_file() {
        return Err(format!("{requested} is not a file"));
    }
    Ok(real)
}

/// The lines `start..=end` (1-based) of a text file in the workspace, each
/// with its number, under a header that says what was left out.
pub(crate) fn read(
    root: &Path,
    requested: &str,
    start: Option<u64>,
    end: Option<u64>,
) -> Result<String, String> {
    let path = resolve(root, requested)?;
    let size = path
        .metadata()
        .map_err(|error| format!("cannot read {requested}: {error}"))?
        .len();
    if size > MAX_FILE_BYTES {
        return Err(format!(
            "{requested} has {size} bytes; files over {MAX_FILE_BYTES} are not read"
        ));
    }
    let bytes =
        std::fs::read(&path).map_err(|error| format!("cannot read {requested}: {error}"))?;
    if bytes.contains(&0) {
        return Err(format!("{requested} is a binary file"));
    }
    let text = String::from_utf8_lossy(&bytes);
    let lines: Vec<&str> = text.lines().collect();
    let total = lines.len() as u64;
    let first = start.unwrap_or(1).max(1);
    let last = end.unwrap_or(total).min(total);
    if total == 0 {
        return Ok(format!("{requested}: empty file"));
    }
    if first > total {
        return Err(format!(
            "{requested} has {total} lines; start_line {first} is past the end"
        ));
    }
    if last < first {
        return Err("end_line comes before start_line".into());
    }
    let mut body = String::new();
    let mut shown = first - 1;
    for (index, line) in lines[(first - 1) as usize..last as usize]
        .iter()
        .enumerate()
    {
        let number = first + index as u64;
        let entry = format!("{number}\t{line}\n");
        if body.len() + entry.len() > MAX_ANSWER_BYTES && number > first {
            break;
        }
        body.push_str(&entry);
        shown = number;
    }
    let mut header = format!("{requested} (lines {first}-{shown} of {total})");
    if shown < last {
        header.push_str(&format!(
            "; cut at {MAX_ANSWER_BYTES} bytes, continue with start_line {}",
            shown + 1
        ));
    }
    Ok(format!("{header}\n{body}"))
}

/// Replaces `old` by `new` in a text file of the workspace, as an editor
/// would: `old` must occur exactly once unless `all` is set. The same rules
/// as reading decide which files may be touched.
pub(crate) fn edit(
    root: &Path,
    requested: &str,
    old: &str,
    new: &str,
    all: bool,
) -> Result<String, String> {
    if old.is_empty() {
        return Err("old_string is required".into());
    }
    if old == new {
        return Err("old_string and new_string are the same".into());
    }
    let path = resolve(root, requested)?;
    let size = path
        .metadata()
        .map_err(|error| format!("cannot read {requested}: {error}"))?
        .len();
    if size > MAX_FILE_BYTES {
        return Err(format!(
            "{requested} has {size} bytes; files over {MAX_FILE_BYTES} are not edited"
        ));
    }
    let bytes =
        std::fs::read(&path).map_err(|error| format!("cannot read {requested}: {error}"))?;
    if bytes.contains(&0) {
        return Err(format!("{requested} is a binary file"));
    }
    let text = String::from_utf8(bytes).map_err(|_| format!("{requested} is not UTF-8 text"))?;
    let count = text.matches(old).count();
    if count == 0 {
        return Err(format!("old_string was not found in {requested}"));
    }
    if count > 1 && !all {
        return Err(format!(
            "old_string occurs {count} times in {requested}; give more context or set replace_all"
        ));
    }
    let line = text[..text.find(old).unwrap_or(0)].matches('\n').count() + 1;
    let changed = if all {
        text.replace(old, new)
    } else {
        text.replacen(old, new, 1)
    };
    std::fs::write(&path, changed).map_err(|error| format!("cannot write {requested}: {error}"))?;
    Ok(format!(
        "{requested}: {count} replacement(s), the first at line {line}"
    ))
}

/// The path a new file would take inside `root`, or why it may not be
/// written: the same rules as `resolve`, checked on the nearest folder that
/// exists, since the file and its missing folders do not exist yet.
fn resolve_new(root: &Path, requested: &str) -> Result<PathBuf, String> {
    let requested = requested.trim();
    if requested.is_empty() {
        return Err("path is required".into());
    }
    let root = root
        .canonicalize()
        .map_err(|_| "the workspace folder does not exist on this node".to_string())?;
    let given = Path::new(requested);
    let relative = if given.is_absolute() {
        given
            .strip_prefix(&root)
            .map_err(|_| "the path is outside the workspace".to_string())?
            .to_path_buf()
    } else {
        given.to_path_buf()
    };
    let mut parts = Vec::new();
    for component in relative.components() {
        match component {
            Component::Normal(name) => {
                if is_secret(&name.to_string_lossy()) {
                    return Err("that file may hold secrets and is not writable".into());
                }
                parts.push(name.to_owned());
            }
            Component::CurDir => {}
            Component::ParentDir => return Err("the path may not contain ..".into()),
            Component::RootDir | Component::Prefix(_) => {
                return Err("the path is outside the workspace".into())
            }
        }
    }
    let Some((name, folders)) = parts.split_last() else {
        return Err("path names no file".into());
    };
    // The deepest folder that already exists, resolved with its symlinks,
    // must still be inside the workspace and name no secret.
    let mut existing = root.clone();
    let mut missing = Vec::new();
    for folder in folders {
        if missing.is_empty() && existing.join(folder).exists() {
            existing.push(folder);
        } else {
            missing.push(folder.clone());
        }
    }
    let real = existing
        .canonicalize()
        .map_err(|_| format!("cannot resolve the folder of {requested}"))?;
    let inside = real
        .strip_prefix(&root)
        .map_err(|_| "the path leads outside the workspace".to_string())?;
    if inside
        .components()
        .any(|component| is_secret(&component.as_os_str().to_string_lossy()))
    {
        return Err("that file may hold secrets and is not writable".into());
    }
    if !real.is_dir() {
        return Err(format!("a part of {requested} is a file, not a folder"));
    }
    let mut full = real;
    full.extend(missing);
    full.push(name);
    Ok(full)
}

/// Writes `content` to a text file of the workspace, creating it and its
/// missing folders. An existing file is replaced only with `overwrite`, and
/// only when it may be edited (`resolve`: inside, no secret, its symlinks
/// followed).
pub(crate) fn write(
    root: &Path,
    requested: &str,
    content: &str,
    overwrite: bool,
) -> Result<String, String> {
    if content.len() as u64 > MAX_FILE_BYTES {
        return Err(format!(
            "the content has {} bytes; files over {MAX_FILE_BYTES} are not written",
            content.len()
        ));
    }
    if content.contains('\0') {
        return Err("the content holds a NUL byte; only text files are written".into());
    }
    let target = resolve_new(root, requested)?;
    let existed = std::fs::symlink_metadata(&target).is_ok();
    let path = if existed {
        if !overwrite {
            return Err(format!(
                "{requested} already exists; set overwrite to replace it, or change it with pom.edit_file"
            ));
        }
        resolve(root, requested)?
    } else {
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|error| format!("cannot create the folder of {requested}: {error}"))?;
        }
        target
    };
    std::fs::write(&path, content).map_err(|error| format!("cannot write {requested}: {error}"))?;
    let lines = content.lines().count();
    Ok(format!(
        "{requested}: {} ({} bytes, {lines} lines)",
        if existed { "replaced" } else { "created" },
        content.len()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn workspace() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("app/src")).unwrap();
        std::fs::write(
            dir.path().join("app/src/main.rs"),
            "one\ntwo\nthree\nfour\n",
        )
        .unwrap();
        std::fs::write(dir.path().join("app/.env"), "TOKEN=x\n").unwrap();
        std::fs::write(dir.path().join("app/.env.example"), "TOKEN=\n").unwrap();
        std::fs::write(dir.path().join("app/server.pem"), "key").unwrap();
        std::fs::write(dir.path().join("app/blob.bin"), [1u8, 0, 2]).unwrap();
        dir
    }

    #[test]
    fn reads_a_whole_file_or_a_range_with_line_numbers() {
        let dir = workspace();
        let whole = read(dir.path(), "app/src/main.rs", None, None).unwrap();
        assert!(
            whole.starts_with("app/src/main.rs (lines 1-4 of 4)\n1\tone\n"),
            "{whole}"
        );
        let range = read(dir.path(), "./app/src/main.rs", Some(2), Some(3)).unwrap();
        assert_eq!(
            range,
            "./app/src/main.rs (lines 2-3 of 4)\n2\ttwo\n3\tthree\n"
        );
        let absolute = dir.path().canonicalize().unwrap().join("app/src/main.rs");
        assert!(
            read(dir.path(), absolute.to_str().unwrap(), Some(4), Some(99))
                .unwrap()
                .ends_with("4\tfour\n")
        );
        assert!(read(dir.path(), "app/src/main.rs", Some(9), None).is_err());
    }

    #[test]
    fn nothing_outside_the_workspace_is_read() {
        let dir = workspace();
        let outside = tempfile::tempdir().unwrap();
        std::fs::write(outside.path().join("secret.txt"), "x").unwrap();
        assert!(read(dir.path(), "../secret.txt", None, None).is_err());
        assert!(read(dir.path(), "app/../app/src/main.rs", None, None).is_err());
        assert!(read(dir.path(), "/etc/passwd", None, None).is_err());
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(outside.path(), dir.path().join("escape")).unwrap();
            assert!(read(dir.path(), "escape/secret.txt", None, None).is_err());
            std::os::unix::fs::symlink(dir.path().join("app/.env"), dir.path().join("plain.txt"))
                .unwrap();
            assert!(read(dir.path(), "plain.txt", None, None).is_err());
        }
    }

    #[test]
    fn secrets_and_binaries_are_refused() {
        let dir = workspace();
        assert!(read(dir.path(), "app/.env", None, None).is_err());
        assert!(read(dir.path(), "app/server.pem", None, None).is_err());
        assert!(read(dir.path(), "app/blob.bin", None, None).is_err());
        assert!(read(
            dir.path(),
            &format!("app/{}", brand::config_filename()),
            None,
            None
        )
        .is_err());
        assert!(read(dir.path(), "app/.env.example", None, None).is_ok());
    }

    #[test]
    fn edits_a_unique_string_or_every_one() {
        let dir = workspace();
        std::fs::write(dir.path().join("app/a.txt"), "x = 1\ny = 1\n").unwrap();
        assert!(edit(dir.path(), "app/a.txt", "1", "2", false)
            .unwrap_err()
            .contains("2 times"));
        assert!(edit(dir.path(), "app/a.txt", "zz", "2", false).is_err());
        assert_eq!(
            edit(dir.path(), "app/a.txt", "y = 1", "y = 3", false).unwrap(),
            "app/a.txt: 1 replacement(s), the first at line 2"
        );
        edit(dir.path(), "app/a.txt", "= ", ":= ", true).unwrap();
        assert_eq!(
            std::fs::read_to_string(dir.path().join("app/a.txt")).unwrap(),
            "x := 1\ny := 3\n"
        );
        assert!(edit(dir.path(), "app/.env", "TOKEN", "T", false).is_err());
        assert!(edit(dir.path(), "../a.txt", "x", "y", false).is_err());
        assert_eq!(
            std::fs::read_to_string(dir.path().join("app/.env")).unwrap(),
            "TOKEN=x\n"
        );
    }

    #[test]
    fn writes_a_new_file_and_replaces_one_only_when_asked() {
        let dir = workspace();
        assert_eq!(
            write(dir.path(), "games/pacman.html", "<html>\n</html>\n", false).unwrap(),
            "games/pacman.html: created (15 bytes, 2 lines)"
        );
        assert_eq!(
            std::fs::read_to_string(dir.path().join("games/pacman.html")).unwrap(),
            "<html>\n</html>\n"
        );
        assert!(write(dir.path(), "games/pacman.html", "x", false)
            .unwrap_err()
            .contains("already exists"));
        assert!(write(dir.path(), "games/pacman.html", "x", true)
            .unwrap()
            .contains("replaced"));
        assert_eq!(
            std::fs::read_to_string(dir.path().join("games/pacman.html")).unwrap(),
            "x"
        );
    }

    #[test]
    fn writes_nothing_outside_the_workspace_nor_a_secret() {
        let dir = workspace();
        let outside = tempfile::tempdir().unwrap();
        assert!(write(dir.path(), "../a.txt", "x", false).is_err());
        assert!(write(dir.path(), "/etc/pom-test.txt", "x", false).is_err());
        assert!(write(dir.path(), "app/.env", "x", true).is_err());
        assert!(write(dir.path(), "new/.ssh/config", "x", false).is_err());
        assert!(write(dir.path(), "app/key.pem", "x", false).is_err());
        assert!(write(dir.path(), "app/src/main.rs/x.txt", "x", false).is_err());
        assert!(write(dir.path(), "a.txt", "a\0b", false).is_err());
        assert_eq!(
            std::fs::read_to_string(dir.path().join("app/.env")).unwrap(),
            "TOKEN=x\n"
        );
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(outside.path(), dir.path().join("escape")).unwrap();
            assert!(write(dir.path(), "escape/a.txt", "x", false).is_err());
            assert!(write(dir.path(), "escape/deep/a.txt", "x", false).is_err());
            assert!(!outside.path().join("a.txt").exists());
            assert!(!outside.path().join("deep").exists());
        }
    }

    #[test]
    fn a_long_answer_says_where_to_continue() {
        let dir = workspace();
        let line = "x".repeat(1000);
        let text = (0..400)
            .map(|_| line.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        std::fs::write(dir.path().join("big.txt"), text).unwrap();
        let answer = read(dir.path(), "big.txt", None, None).unwrap();
        assert!(answer.len() <= MAX_ANSWER_BYTES + 200);
        assert!(
            answer
                .lines()
                .next()
                .unwrap()
                .contains("continue with start_line"),
            "{}",
            answer.lines().next().unwrap()
        );
    }
}
