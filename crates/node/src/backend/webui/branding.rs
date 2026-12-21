//! The panel's branding: a product name, a tagline and the images that stand
//! for POM on this machine's screens (Business Pack, the `logs` plugin).
//!
//! The editor is the logs plugin's Branding screen; this module keeps what it
//! saves and serves it. It lives under `<project root>/branding/`:
//! `branding.json` holds the name, the tagline and which images were set, and
//! each image is a file named after its slot. Only raster images are taken,
//! recognised by their first bytes (`appearance::sniff_image`), never SVG, and
//! they are served back with `nosniff`.
//!
//! **It only shows while the Business Pack is licensed here**: the public
//! routes answer "no branding" and refuse the images, and the edit routes
//! refuse to save, unless the logs plugin is active with its `request_logs`
//! feature. What was saved stays on disk, so it comes back with the license.
//! The public routes carry no secret: the login screen draws the brand before
//! anyone signs in. The product's identity outside the panel (the binary, the
//! configuration file, the GGUF metadata, the desktop apps) still comes from
//! `brand.json` at build time.

use super::*;
use std::path::{Path as FsPath, PathBuf};

/// The largest image accepted, in bytes.
pub(crate) const MAX_BRANDING_IMAGE_BYTES: usize = 4 * 1024 * 1024;
/// The longest name and tagline, in characters.
const MAX_NAME_CHARS: usize = 40;
const MAX_TAGLINE_CHARS: usize = 60;
/// The feature of the logs plugin's license that opens branding.
const BRANDING_FEATURE: &str = "request_logs";
/// The public routes, read before any sign-in.
pub(crate) const PUBLIC_BRANDING_PATH: &str = "/api/public/branding";

/// The image slots: the lockup for each theme and the square mark (the tab
/// icon, the sidebar and the sign-in screens).
pub(crate) const SLOTS: [&str; 3] = ["logo_light", "logo_dark", "mark"];

static WRITE: OnceLock<Mutex<()>> = OnceLock::new();

fn write_lock() -> &'static Mutex<()> {
    WRITE.get_or_init(|| Mutex::new(()))
}

fn branding_dir() -> PathBuf {
    crate::config::project_root().join("branding")
}

#[derive(Debug, Default, Clone, Serialize, Deserialize, PartialEq)]
pub(crate) struct BrandingState {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tagline: Option<String>,
    /// Slot -> the image set there.
    #[serde(default)]
    pub images: std::collections::BTreeMap<String, BrandingImage>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub(crate) struct BrandingImage {
    /// Short content hash: the version the browser caches by.
    pub version: String,
    pub content_type: String,
    pub size: u64,
}

impl BrandingState {
    fn is_empty(&self) -> bool {
        self.name.is_none() && self.tagline.is_none() && self.images.is_empty()
    }
}

pub(crate) fn load_state(dir: &FsPath) -> BrandingState {
    std::fs::read(dir.join("branding.json"))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

fn save_state(dir: &FsPath, state: &BrandingState) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let tmp = dir.join("branding.json.tmp");
    std::fs::write(
        &tmp,
        serde_json::to_vec_pretty(state).expect("branding state serializes"),
    )?;
    std::fs::rename(tmp, dir.join("branding.json"))
}

fn image_path(dir: &FsPath, slot: &str) -> PathBuf {
    dir.join(format!("{slot}.img"))
}

fn valid_slot(slot: &str) -> bool {
    SLOTS.contains(&slot)
}

/// A name or tagline as it will be shown: trimmed, no control characters,
/// `None` when empty. Too long is refused, not cut.
fn clean_text(value: &str, max: usize, what: &str) -> Result<Option<String>, String> {
    let clean: String = value.trim().chars().filter(|c| !c.is_control()).collect();
    if clean.chars().count() > max {
        return Err(format!("the {what} must be at most {max} characters"));
    }
    Ok((!clean.is_empty()).then_some(clean))
}

/// Saves the name and the tagline; an empty one goes back to the product's.
pub(crate) fn save_text(
    dir: &FsPath,
    name: &str,
    tagline: &str,
) -> Result<BrandingState, (StatusCode, String)> {
    let name = clean_text(name, MAX_NAME_CHARS, "name").map_err(bad_request)?;
    let tagline = clean_text(tagline, MAX_TAGLINE_CHARS, "tagline").map_err(bad_request)?;
    let mut state = load_state(dir);
    state.name = name;
    state.tagline = tagline;
    save_state(dir, &state).map_err(io_error)?;
    Ok(state)
}

/// Stores the image of one slot, replacing what was there.
pub(crate) fn set_image(
    dir: &FsPath,
    slot: &str,
    bytes: &[u8],
) -> Result<BrandingState, (StatusCode, String)> {
    if !valid_slot(slot) {
        return Err((StatusCode::NOT_FOUND, format!("no image slot {slot}")));
    }
    if bytes.is_empty() || bytes.len() > MAX_BRANDING_IMAGE_BYTES {
        return Err((
            StatusCode::PAYLOAD_TOO_LARGE,
            format!(
                "an image must be under {} MB",
                MAX_BRANDING_IMAGE_BYTES / 1024 / 1024
            ),
        ));
    }
    let Some((content_type, _)) = super::appearance::sniff_image(bytes) else {
        return Err((
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "only PNG, JPEG, WebP, GIF or AVIF images".into(),
        ));
    };
    let mut state = load_state(dir);
    std::fs::create_dir_all(dir).map_err(io_error)?;
    std::fs::write(image_path(dir, slot), bytes).map_err(io_error)?;
    state.images.insert(
        slot.to_string(),
        BrandingImage {
            version: hex::encode(&Sha256::digest(bytes)[..8]),
            content_type: content_type.into(),
            size: bytes.len() as u64,
        },
    );
    save_state(dir, &state).map_err(io_error)?;
    Ok(state)
}

/// Takes one slot's image away; the product's comes back.
pub(crate) fn clear_image(dir: &FsPath, slot: &str) -> Result<BrandingState, (StatusCode, String)> {
    if !valid_slot(slot) {
        return Err((StatusCode::NOT_FOUND, format!("no image slot {slot}")));
    }
    let mut state = load_state(dir);
    state.images.remove(slot);
    let _ = std::fs::remove_file(image_path(dir, slot));
    save_state(dir, &state).map_err(io_error)?;
    Ok(state)
}

/// Back to the product's own identity: name, tagline and every image.
pub(crate) fn reset(dir: &FsPath) -> std::io::Result<()> {
    for slot in SLOTS {
        let _ = std::fs::remove_file(image_path(dir, slot));
    }
    let _ = std::fs::remove_file(dir.join("branding.json"));
    Ok(())
}

fn bad_request(error: String) -> (StatusCode, String) {
    (StatusCode::BAD_REQUEST, error)
}

fn io_error(error: std::io::Error) -> (StatusCode, String) {
    (StatusCode::INTERNAL_SERVER_ERROR, error.to_string())
}

/// What the browser applies: the name, the tagline and a link per image set,
/// versioned so a changed image is never read from the cache.
pub(crate) fn public_view(state: &BrandingState) -> serde_json::Value {
    if state.is_empty() {
        return json!({ "custom": false });
    }
    let images: serde_json::Map<String, serde_json::Value> = state
        .images
        .iter()
        .map(|(slot, image)| {
            (
                slot.clone(),
                json!(format!(
                    "{PUBLIC_BRANDING_PATH}/images/{slot}?v={}",
                    image.version
                )),
            )
        })
        .collect();
    json!({
        "custom": true,
        "name": state.name,
        "tagline": state.tagline,
        "images": images,
    })
}

/// Whether the Business Pack is licensed on this node.
pub(crate) async fn branding_entitled(state: &GatewayState) -> bool {
    state
        .plugins
        .status(crate::plugins::LOGS_PLUGIN_CODE)
        .await
        .is_some_and(|status| status.has_feature(BRANDING_FEATURE))
}

fn refused() -> Response {
    (
        StatusCode::FORBIDDEN,
        Json(json!({
            "code": "branding_requires_business_pack",
            "error": "Branding needs the Business Pack (the logs plugin) active on this machine.",
            "manage_url": enterprise_protocol::PLUGIN_MANAGE_URL,
        })),
    )
        .into_response()
}

fn answer(
    result: Result<Result<serde_json::Value, (StatusCode, String)>, tokio::task::JoinError>,
) -> Response {
    match result {
        Ok(Ok(view)) => Json(view).into_response(),
        Ok(Err((status, error))) => (status, Json(json!({ "error": error }))).into_response(),
        Err(error) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": error.to_string() })),
        )
            .into_response(),
    }
}

/// The editor's view: everything saved, whether it shows, and the links.
fn editor_view(state: &BrandingState, entitled: bool) -> serde_json::Value {
    json!({
        "entitled": entitled,
        "name": state.name,
        "tagline": state.tagline,
        "images": state.images,
        "preview": public_view(state),
        "defaults": {
            "name": crate::brand::name(),
            "tagline": crate::brand::tagline(),
        },
        "limits": {
            "name": MAX_NAME_CHARS,
            "tagline": MAX_TAGLINE_CHARS,
            "image_bytes": MAX_BRANDING_IMAGE_BYTES,
        },
    })
}

/// `GET /api/public/branding`: read by every page before it draws.
pub(crate) async fn public_branding(State(state): State<GatewayState>) -> Response {
    let view = if branding_entitled(&state).await {
        let dir = branding_dir();
        let saved = tokio::task::spawn_blocking(move || load_state(&dir))
            .await
            .unwrap_or_default();
        public_view(&saved)
    } else {
        json!({ "custom": false })
    };
    ([(header::CACHE_CONTROL, "no-store")], Json(view)).into_response()
}

/// `GET /api/public/branding/images/:slot`.
pub(crate) async fn public_branding_image(
    State(state): State<GatewayState>,
    Path(slot): Path<String>,
) -> Response {
    if !valid_slot(&slot) || !branding_entitled(&state).await {
        return StatusCode::NOT_FOUND.into_response();
    }
    let dir = branding_dir();
    let found = tokio::task::spawn_blocking(move || {
        let saved = load_state(&dir);
        let image = saved.images.get(&slot)?.clone();
        std::fs::read(image_path(&dir, &slot))
            .ok()
            .map(|bytes| (image.content_type, bytes))
    })
    .await
    .ok()
    .flatten();
    match found {
        Some((content_type, bytes)) => (
            [
                (header::CONTENT_TYPE, content_type),
                (header::X_CONTENT_TYPE_OPTIONS, "nosniff".to_string()),
                // The link carries the version; a short life still lets a
                // license that ended take the image away.
                (header::CACHE_CONTROL, "public, max-age=300".to_string()),
            ],
            bytes,
        )
            .into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

#[derive(Debug, Deserialize)]
pub struct BrandingUpdate {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub tagline: String,
}

/// `GET /api/ui/branding`: the editor's view, also without the license (it
/// says so, and the screen offers the Business Pack).
pub(super) async fn get_branding(
    _auth: ConnectionAuth,
    State(state): State<GatewayState>,
) -> Response {
    let entitled = branding_entitled(&state).await;
    let dir = branding_dir();
    let saved = tokio::task::spawn_blocking(move || load_state(&dir))
        .await
        .unwrap_or_default();
    Json(editor_view(&saved, entitled)).into_response()
}

/// `POST /api/ui/branding`: the name and the tagline.
pub(super) async fn save_branding(
    _auth: ConnectionAuth,
    State(state): State<GatewayState>,
    Json(update): Json<BrandingUpdate>,
) -> Response {
    if !branding_entitled(&state).await {
        return refused();
    }
    let _guard = write_lock().lock().await;
    let dir = branding_dir();
    answer(
        tokio::task::spawn_blocking(move || {
            save_text(&dir, &update.name, &update.tagline).map(|saved| editor_view(&saved, true))
        })
        .await,
    )
}

/// `DELETE /api/ui/branding`: back to the product's identity. Allowed
/// without the license, so an operator can always clear what was saved.
pub(super) async fn reset_branding(
    _auth: ConnectionAuth,
    State(state): State<GatewayState>,
) -> Response {
    let entitled = branding_entitled(&state).await;
    let _guard = write_lock().lock().await;
    let dir = branding_dir();
    answer(
        tokio::task::spawn_blocking(move || {
            reset(&dir).map_err(io_error)?;
            Ok(editor_view(&BrandingState::default(), entitled))
        })
        .await,
    )
}

/// `POST /api/ui/branding/images/:slot`: the image as the request body.
pub(super) async fn upload_branding_image(
    _auth: ConnectionAuth,
    State(state): State<GatewayState>,
    Path(slot): Path<String>,
    body: bytes::Bytes,
) -> Response {
    if !branding_entitled(&state).await {
        return refused();
    }
    let _guard = write_lock().lock().await;
    let dir = branding_dir();
    answer(
        tokio::task::spawn_blocking(move || {
            set_image(&dir, &slot, &body).map(|saved| editor_view(&saved, true))
        })
        .await,
    )
}

/// `DELETE /api/ui/branding/images/:slot`.
pub(super) async fn delete_branding_image(
    _auth: ConnectionAuth,
    State(state): State<GatewayState>,
    Path(slot): Path<String>,
) -> Response {
    let entitled = branding_entitled(&state).await;
    let _guard = write_lock().lock().await;
    let dir = branding_dir();
    answer(
        tokio::task::spawn_blocking(move || {
            clear_image(&dir, &slot).map(|saved| editor_view(&saved, entitled))
        })
        .await,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const PNG: &[u8] = &[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 13];

    #[test]
    fn nothing_saved_is_no_branding() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(
            public_view(&load_state(dir.path())),
            json!({ "custom": false })
        );
    }

    #[test]
    fn keeps_the_name_and_tagline_trimmed_and_refuses_them_too_long() {
        let dir = tempfile::tempdir().unwrap();
        let saved = save_text(dir.path(), "  Acme\u{7} AI ", "").unwrap();
        assert_eq!(saved.name.as_deref(), Some("Acme AI"));
        assert_eq!(saved.tagline, None);
        let view = public_view(&load_state(dir.path()));
        assert_eq!(view["custom"], json!(true));
        assert_eq!(view["name"], json!("Acme AI"));
        let long = "x".repeat(MAX_NAME_CHARS + 1);
        assert_eq!(
            save_text(dir.path(), &long, "").unwrap_err().0,
            StatusCode::BAD_REQUEST
        );
        // The refused save left the earlier one.
        assert_eq!(load_state(dir.path()).name.as_deref(), Some("Acme AI"));
    }

    #[test]
    fn takes_raster_images_per_slot_with_a_versioned_link_and_refuses_svg() {
        let dir = tempfile::tempdir().unwrap();
        let saved = set_image(dir.path(), "mark", PNG).unwrap();
        let version = saved.images["mark"].version.clone();
        let view = public_view(&saved);
        assert_eq!(
            view["images"]["mark"],
            json!(format!("/api/public/branding/images/mark?v={version}"))
        );
        assert_eq!(std::fs::read(image_path(dir.path(), "mark")).unwrap(), PNG);
        assert_eq!(
            set_image(dir.path(), "logo_dark", b"<svg/>").unwrap_err().0,
            StatusCode::UNSUPPORTED_MEDIA_TYPE
        );
        assert_eq!(
            set_image(dir.path(), "../etc", PNG).unwrap_err().0,
            StatusCode::NOT_FOUND
        );
        let cleared = clear_image(dir.path(), "mark").unwrap();
        assert!(cleared.images.is_empty());
        assert!(!image_path(dir.path(), "mark").exists());
    }

    /// Without the Business Pack the public view is the product's own, and
    /// a saved image is not served.
    #[tokio::test]
    async fn without_the_business_pack_nothing_shows() {
        let state = crate::gateway::testkit::state_with("branding-unlicensed", vec![]).await;
        assert!(!branding_entitled(&state).await);
        let response = public_branding(State(state.clone())).await;
        assert_eq!(response.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let view: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(view, json!({ "custom": false }));
        let image = public_branding_image(State(state), Path("mark".into())).await;
        assert_eq!(image.status(), StatusCode::NOT_FOUND);
    }

    #[test]
    fn reset_goes_back_to_the_product() {
        let dir = tempfile::tempdir().unwrap();
        save_text(dir.path(), "Acme", "Private AI").unwrap();
        set_image(dir.path(), "logo_light", PNG).unwrap();
        reset(dir.path()).unwrap();
        assert_eq!(load_state(dir.path()), BrandingState::default());
        assert!(!image_path(dir.path(), "logo_light").exists());
    }
}
