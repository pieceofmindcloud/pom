//! The Chat's file viewer: a file of the operator's workspace shown beside
//! the conversation in an iframe (an agent's `snake.html`, a PDF, an image).
//!
//! `POST /api/ui/workspace/view {path}` (the node's operator, `LocalOnly`)
//! finds the file - the path as given, relative to the workspace or absolute
//! inside it, else the newest file of that name under the workspace - and
//! answers a link `/api/workspace-view/<token>/<name>`. The token is random,
//! lives `TOKEN_TTL` in memory and opens only the file's folder and what is
//! below it, read-only, with the secret rules of `workspace_files`.
//! `GET /api/workspace-view/:token/*path` serves the bytes with the link as
//! its only credential (`HandlerAuth`), so the page's own scripts, styles and
//! images load by relative path. An HTML or SVG page is served under
//! `Content-Security-Policy: sandbox` without `allow-same-origin`: it runs in
//! an opaque origin and never reaches the panel's session or the node's API.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime};

use axum::{
    body::Body,
    extract::{Path as UrlPath, State},
    http::{header, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use serde::Deserialize;
use serde_json::json;

use crate::auth::ConnectionAuth;
use crate::gateway::GatewayState;

/// Where a link is served; past the panel's session gate, the token is the credential.
pub(crate) const VIEW_PREFIX: &str = "/api/workspace-view/";
const TOKEN_TTL: Duration = Duration::from_secs(4 * 60 * 60);
const MAX_TOKENS: usize = 256;
/// The largest file served.
const MAX_BYTES: u64 = 256 * 1024 * 1024;
/// How much of the workspace a search by name walks.
const SEARCH_ENTRIES: usize = 50_000;
const SEARCH_DEPTH: usize = 10;
/// Folders a search by name does not enter.
const SKIPPED: &[&str] = &[
    "node_modules",
    ".git",
    "target",
    "__pycache__",
    ".venv",
    "venv",
    ".cache",
];
/// The sandbox an HTML page runs in: scripts, forms, dialogs and popups, but
/// never the node's origin.
const SANDBOX: &str = "sandbox allow-scripts allow-forms allow-modals allow-popups allow-popups-to-escape-sandbox allow-downloads allow-pointer-lock";

struct Grant {
    folder: PathBuf,
    expires: Instant,
}

fn grants() -> &'static Mutex<HashMap<String, Grant>> {
    static GRANTS: std::sync::OnceLock<Mutex<HashMap<String, Grant>>> = std::sync::OnceLock::new();
    GRANTS.get_or_init(Default::default)
}

fn mint(folder: PathBuf) -> String {
    use rand::RngCore;
    let mut bytes = [0u8; 24];
    rand::rngs::OsRng.fill_bytes(&mut bytes);
    let token = hex::encode(bytes);
    let mut grants = grants().lock().expect("view grants");
    let now = Instant::now();
    grants.retain(|_, grant| grant.expires > now);
    if grants.len() >= MAX_TOKENS {
        if let Some(oldest) = grants
            .iter()
            .min_by_key(|(_, g)| g.expires)
            .map(|(k, _)| k.clone())
        {
            grants.remove(&oldest);
        }
    }
    grants.insert(
        token.clone(),
        Grant {
            folder,
            expires: now + TOKEN_TTL,
        },
    );
    token
}

fn folder_of(token: &str) -> Option<PathBuf> {
    let grants = grants().lock().expect("view grants");
    grants
        .get(token)
        .filter(|grant| grant.expires > Instant::now())
        .map(|grant| grant.folder.clone())
}

/// The newest file under `root` whose path ends with `requested`'s
/// components (a bare `snake.html`, or `games/snake.html`).
fn find_by_name(root: &Path, requested: &str) -> Option<PathBuf> {
    let wanted: Vec<String> = Path::new(requested.trim())
        .components()
        .filter_map(|c| match c {
            std::path::Component::Normal(name) => Some(name.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect();
    let last = wanted.last()?.clone();
    let root = root.canonicalize().ok()?;
    let mut best: Option<(SystemTime, PathBuf)> = None;
    let mut stack = vec![(root.clone(), 0usize)];
    let mut seen = 0usize;
    while let Some((folder, depth)) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries.flatten() {
            seen += 1;
            if seen > SEARCH_ENTRIES {
                return best.map(|(_, path)| path);
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() {
                if depth < SEARCH_DEPTH && !SKIPPED.contains(&name.as_str()) {
                    stack.push((entry.path(), depth + 1));
                }
            } else if kind.is_file() && name == last {
                let path = entry.path();
                let components: Vec<String> = path
                    .strip_prefix(&root)
                    .ok()
                    .map(|p| {
                        p.components()
                            .map(|c| c.as_os_str().to_string_lossy().into_owned())
                            .collect()
                    })
                    .unwrap_or_default();
                if !components.ends_with(&wanted) {
                    continue;
                }
                let modified = entry
                    .metadata()
                    .and_then(|m| m.modified())
                    .unwrap_or(SystemTime::UNIX_EPOCH);
                if best.as_ref().is_none_or(|(time, _)| modified > *time) {
                    best = Some((modified, path));
                }
            }
        }
    }
    best.map(|(_, path)| path)
}

/// The file `requested` names in the workspace: as given, else by name.
pub(crate) fn locate(root: &Path, requested: &str) -> Result<PathBuf, String> {
    let requested = requested.trim().trim_start_matches("file://");
    match crate::workspace_files::resolve(root, requested) {
        Ok(path) => Ok(path),
        Err(first) => {
            if first.contains("secrets") || first.contains("outside") || first.contains("..") {
                return Err(first);
            }
            let found = find_by_name(root, requested)
                .ok_or_else(|| format!("no file named {requested} in the workspace"))?;
            let relative = found
                .strip_prefix(root.canonicalize().map_err(|e| e.to_string())?)
                .map_err(|e| e.to_string())?;
            crate::workspace_files::resolve(root, &relative.to_string_lossy())
        }
    }
}

#[derive(Deserialize)]
struct ViewRequest {
    path: String,
}

fn refuse(status: StatusCode, message: impl Into<String>) -> Response {
    (status, Json(json!({ "error": message.into() }))).into_response()
}

/// Percent-encodes one path segment.
fn segment(text: &str) -> String {
    url::form_urlencoded::byte_serialize(text.as_bytes())
        .collect::<String>()
        .replace('+', "%20")
}

async fn view(
    _auth: ConnectionAuth,
    State(state): State<GatewayState>,
    Json(body): Json<ViewRequest>,
) -> Response {
    let root = state.auth.read().await.workspace_root_path();
    let requested = body.path.clone();
    let located =
        tokio::task::spawn_blocking(move || locate(&root, &requested).map(|file| (root, file)))
            .await
            .unwrap_or_else(|_| Err("the search failed".into()));
    let (root, file) = match located {
        Ok(found) => found,
        Err(error) => return refuse(StatusCode::NOT_FOUND, error),
    };
    let Some(folder) = file.parent().map(Path::to_path_buf) else {
        return refuse(StatusCode::NOT_FOUND, "the file has no folder");
    };
    let name = file
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let relative = root
        .canonicalize()
        .ok()
        .and_then(|root| {
            file.strip_prefix(root)
                .ok()
                .map(|p| p.to_string_lossy().into_owned())
        })
        .unwrap_or_else(|| name.clone());
    let mime = mime_guess::from_path(&file)
        .first_or_octet_stream()
        .essence_str()
        .to_owned();
    let token = mint(folder);
    Json(json!({
        "url": format!("/api/workspace-view/{token}/{}", segment(&name)),
        "name": name,
        "path": relative,
        "mime": mime,
    }))
    .into_response()
}

/// The content type a file is served with: text that a browser would run
/// or download (`.js`, `.py`, `.md`) is shown as plain text.
fn content_type(path: &Path) -> String {
    let guessed = mime_guess::from_path(path).first_or_octet_stream();
    let essence = guessed.essence_str();
    let shown_as_is = essence == "text/html"
        || essence == "image/svg+xml"
        || essence == "application/xhtml+xml"
        || essence == "application/pdf"
        || essence == "text/css"
        || essence.starts_with("image/")
        || essence.starts_with("audio/")
        || essence.starts_with("video/")
        || essence.starts_with("font/")
        || essence == "application/json"
        || essence == "application/wasm";
    if shown_as_is {
        if essence.starts_with("text/")
            || essence == "application/json"
            || essence.ends_with("+xml")
        {
            format!("{essence}; charset=utf-8")
        } else {
            essence.to_owned()
        }
    } else if essence == "text/javascript" || essence == "application/javascript" {
        // A page's own scripts load as scripts; nosniff needs the real type.
        "text/javascript; charset=utf-8".into()
    } else if essence == "application/octet-stream" && !looks_binary(path) {
        "text/plain; charset=utf-8".into()
    } else if essence.starts_with("text/") || essence.ends_with("+xml") || essence.ends_with("/xml")
    {
        "text/plain; charset=utf-8".into()
    } else {
        essence.to_owned()
    }
}

fn looks_binary(path: &Path) -> bool {
    use std::io::Read;
    let mut head = [0u8; 1024];
    std::fs::File::open(path)
        .and_then(|mut file| file.read(&mut head))
        .map(|n| head[..n].contains(&0))
        .unwrap_or(true)
}

async fn serve(UrlPath((token, path)): UrlPath<(String, String)>) -> Response {
    let Some(folder) = folder_of(&token) else {
        return refuse(
            StatusCode::NOT_FOUND,
            "this link expired; open the file again from the Chat",
        );
    };
    let file =
        match tokio::task::spawn_blocking(move || crate::workspace_files::resolve(&folder, &path))
            .await
        {
            Ok(Ok(file)) => file,
            Ok(Err(error)) => return refuse(StatusCode::NOT_FOUND, error),
            Err(_) => return refuse(StatusCode::INTERNAL_SERVER_ERROR, "the read failed"),
        };
    let size = tokio::fs::metadata(&file)
        .await
        .map(|m| m.len())
        .unwrap_or(0);
    if size > MAX_BYTES {
        return refuse(
            StatusCode::PAYLOAD_TOO_LARGE,
            "the file is too large to show",
        );
    }
    let bytes = match tokio::fs::read(&file).await {
        Ok(bytes) => bytes,
        Err(_) => return refuse(StatusCode::NOT_FOUND, "the file could not be read"),
    };
    let kind = content_type(&file);
    let mut response = Response::new(Body::from(bytes));
    let headers = response.headers_mut();
    if let Ok(value) = HeaderValue::from_str(&kind) {
        headers.insert(header::CONTENT_TYPE, value);
    }
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(
        "x-content-type-options",
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    if kind.starts_with("text/html")
        || kind.starts_with("image/svg+xml")
        || kind.starts_with("application/xhtml+xml")
    {
        headers.insert(
            header::CONTENT_SECURITY_POLICY,
            HeaderValue::from_static(SANDBOX),
        );
    }
    response
}

pub(crate) fn routes() -> Router<GatewayState> {
    Router::new()
        .route("/api/ui/workspace/view", post(view))
        .route("/api/workspace-view/:token/*path", get(serve))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bare_name_finds_the_newest_file_and_secrets_stay_closed() {
        let workspace = tempfile::tempdir().unwrap();
        let root = workspace.path();
        std::fs::create_dir_all(root.join("a/games")).unwrap();
        std::fs::create_dir_all(root.join("b/node_modules")).unwrap();
        std::fs::write(root.join("a/games/snake.html"), "<html>old</html>").unwrap();
        std::thread::sleep(Duration::from_millis(20));
        std::fs::write(root.join("b/snake.html"), "<html>new</html>").unwrap();
        std::fs::write(root.join("b/node_modules/snake.html"), "x").unwrap();
        std::fs::write(root.join(".env"), "SECRET=1").unwrap();
        let found = locate(root, "snake.html").unwrap();
        assert!(found.ends_with("b/snake.html"), "{found:?}");
        assert!(locate(root, "games/snake.html")
            .unwrap()
            .ends_with("a/games/snake.html"));
        assert!(locate(root, "a/games/snake.html").is_ok());
        assert!(locate(root, ".env").unwrap_err().contains("secrets"));
        assert!(locate(root, "../etc/passwd").is_err());
        assert!(locate(root, "missing.pdf")
            .unwrap_err()
            .contains("no file named"));
    }

    #[test]
    fn scripts_are_scripts_and_source_is_text() {
        assert_eq!(
            content_type(Path::new("x.html")),
            "text/html; charset=utf-8"
        );
        assert_eq!(
            content_type(Path::new("x.js")),
            "text/javascript; charset=utf-8"
        );
        assert_eq!(content_type(Path::new("x.py")), "text/plain; charset=utf-8");
        assert_eq!(content_type(Path::new("x.pdf")), "application/pdf");
        assert_eq!(content_type(Path::new("x.png")), "image/png");
    }

    #[tokio::test]
    async fn a_link_serves_its_folder_only_and_html_runs_sandboxed() {
        let workspace = tempfile::tempdir().unwrap();
        let root = workspace.path();
        std::fs::create_dir_all(root.join("game")).unwrap();
        std::fs::write(
            root.join("game/snake.html"),
            "<script src=snake.js></script>",
        )
        .unwrap();
        std::fs::write(root.join("game/snake.js"), "go()").unwrap();
        std::fs::write(root.join("other.txt"), "no").unwrap();
        let token = mint(root.join("game").canonicalize().unwrap());
        let page = serve(UrlPath((token.clone(), "snake.html".into()))).await;
        assert_eq!(page.status(), StatusCode::OK);
        assert!(page.headers()[header::CONTENT_SECURITY_POLICY]
            .to_str()
            .unwrap()
            .starts_with("sandbox"));
        assert!(!page.headers()[header::CONTENT_SECURITY_POLICY]
            .to_str()
            .unwrap()
            .contains("allow-same-origin"));
        let script = serve(UrlPath((token.clone(), "snake.js".into()))).await;
        assert_eq!(script.status(), StatusCode::OK);
        assert!(script
            .headers()
            .get(header::CONTENT_SECURITY_POLICY)
            .is_none());
        assert_eq!(
            serve(UrlPath((token.clone(), "../other.txt".into())))
                .await
                .status(),
            StatusCode::NOT_FOUND
        );
        assert_eq!(
            serve(UrlPath(("nope".into(), "snake.html".into())))
                .await
                .status(),
            StatusCode::NOT_FOUND
        );
    }

    #[tokio::test]
    async fn through_the_gateway_the_link_needs_no_session_and_minting_one_does() {
        use axum::http::Request;
        use tower::ServiceExt;
        let workspace = tempfile::tempdir().unwrap();
        std::fs::write(workspace.path().join("snake.html"), "<p>snake</p>").unwrap();
        let state = crate::gateway::testkit::state_with("eu", vec![]).await;
        state.auth.write().await.workspace_root =
            Some(workspace.path().to_string_lossy().into_owned());
        let app = crate::gateway::build_app(state.clone());
        let request = |method: &str, path: &str, auth: bool, from: &str| {
            let mut builder = Request::builder()
                .method(method)
                .uri(path)
                .header("content-type", "application/json");
            if auth {
                builder = builder.header("authorization", "Bearer chave");
            }
            let body = if method == "POST" {
                r#"{"path":"snake.html"}"#
            } else {
                ""
            };
            let mut request = builder.body(Body::from(body)).unwrap();
            request
                .extensions_mut()
                .insert(crate::serve::PeerAddr(from.parse().unwrap()));
            request
        };
        let refused = app
            .clone()
            .oneshot(request(
                "POST",
                "/api/ui/workspace/view",
                false,
                "127.0.0.1:5000",
            ))
            .await
            .unwrap();
        assert!(refused.status().is_client_error(), "{}", refused.status());
        let minted = app
            .clone()
            .oneshot(request(
                "POST",
                "/api/ui/workspace/view",
                true,
                "127.0.0.1:5000",
            ))
            .await
            .unwrap();
        assert_eq!(minted.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(minted.into_body(), usize::MAX)
            .await
            .unwrap();
        let answer: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(answer["name"], "snake.html");
        assert_eq!(answer["mime"], "text/html");
        let url = answer["url"].as_str().unwrap().to_owned();
        let page = app
            .clone()
            .oneshot(request("GET", &url, false, "127.0.0.1:5000"))
            .await
            .unwrap();
        assert_eq!(page.status(), StatusCode::OK);
        let body = axum::body::to_bytes(page.into_body(), usize::MAX)
            .await
            .unwrap();
        assert_eq!(&body[..], b"<p>snake</p>");
        // From another machine, as a browser on the network opens the panel:
        // the sandboxed frame carries no session, the link is the credential.
        let remote = app
            .clone()
            .oneshot(request("GET", &url, false, "192.168.1.20:5000"))
            .await
            .unwrap();
        assert_eq!(remote.status(), StatusCode::OK);
        let forged = app
            .clone()
            .oneshot(request(
                "GET",
                "/api/workspace-view/00112233445566778899aabbccddeeff0011223344556677/snake.html",
                false,
                "192.168.1.20:5000",
            ))
            .await
            .unwrap();
        assert_eq!(forged.status(), StatusCode::NOT_FOUND);
        let mint_remote = app
            .clone()
            .oneshot(request(
                "POST",
                "/api/ui/workspace/view",
                false,
                "192.168.1.20:5000",
            ))
            .await
            .unwrap();
        assert!(
            mint_remote.status().is_client_error(),
            "{}",
            mint_remote.status()
        );
    }
}
