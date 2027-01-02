//! Generic manager of independent plugins.
//!
//! Until the captain's decision (2026-09-18), POM had a single "Enterprise
//! license" for a single optional product. That model became N independent
//! plugins, each with its own `plugin_code`, activation cycle, heartbeat and
//! process host. The license server supplies codes for licensed installations;
//! a GitHub repository's `manifest.json` can introduce a code for a local
//! installation without a license. [`PluginManager`] creates a [`PluginRuntime`]
//! per code when needed. Each runtime has its own activation state, lease, host
//! and version update check, independent of the others.
//!
//! Updating the `pom` binary itself (`crate::pom_core_update`) is deliberately
//! NOT part of this manager: it is another product boundary (it will become
//! public GitHub Releases, with no license at all) and only borrows, under the
//! hood, the lease of the `"logs"` plugin until that transition mechanism
//! changes. See `crate::pom_core_update`.
//!
//! **License server contract** (confirmed against the real server, and pinned by
//! `enterprise-protocol/tests/wire_contract.rs` with response bodies captured
//! from it): one key grants several `plugin_code`s at once, and every response
//! lists those codes in `licensed_plugins` - plain codes, with no features.
//! **A plugin's features come from the installed release's manifest**
//! (`PluginManifest::feature_set`, in the format `"<plugin_code>.<feature>"`),
//! because what a version delivers is defined by that version, not by the
//! license. Activation (`POST /v1/licenses/activations`) is a call PER
//! `plugin_code`, and the manifest/download endpoints were already generic per
//! `plugin_code` (`/v1/plugins/:plugin_code/manifest`).
//!
//! This client once assumed the opposite - that the license listed features in
//! `entitlements` - and plugin activation broke in production with
//! `missing field \`entitlements\`` when the server became a plugin catalog.
//! Do not go back to deriving features from the license.

use async_trait::async_trait;
use axum::response::IntoResponse;
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use ed25519_dalek::{Signature, Verifier, VerifyingKey};
use enterprise_protocol::{
    ActivationPayload, ActivationResponse, ClientInfo, DownloadGrant, Fingerprint, Grant,
    HeartbeatPayload, LicenseErrorCode, LicenseState, ManifestResponse, RequestEnvelope,
    ResponseEnvelope,
};
use reqwest::StatusCode;
use serde::{Deserialize, Serialize};
use sha2::Digest;
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::sync::{Arc, Mutex as StdMutex, RwLock as StdRwLock};
use tokio::sync::{Mutex, RwLock};

/// The Request Statistics/Logs plugin. It is named because `crate::reqlog`,
/// `crate::backend::gateway::generation` and `crate::pom_core_update` need a
/// concrete `plugin_code`, not the dynamic code of another instance.
pub(crate) const LOGS_PLUGIN_CODE: &str = "logs";

/// Pauses between the attempts to hand an audit event to its plugin (one more attempt follows the last).
const AUDIT_RETRY_PAUSES: [std::time::Duration; 3] = [
    std::time::Duration::from_secs(1),
    std::time::Duration::from_secs(3),
    std::time::Duration::from_secs(8),
];

const PERSISTED_SETTING_PREFIX: &str = "plugin_license:";
const PUBLIC_INSTALL_SETTING_PREFIX: &str = "plugin_public_install:";
const DEVELOPMENT_INSTALL_SETTING_PREFIX: &str = "plugin_dev_install:";
const GITHUB_REPOSITORIES_SETTING: &str = "plugin_github_repositories";
const PREFERENCES_SETTING_PREFIX: &str = "plugin_preferences:";
const UI_MANIFEST_SETTING_PREFIX: &str = "plugin_ui_manifest:";
/// The operator's choice of how a plugin loads on this machine (`on_demand`
/// or `resident`), over the manifest's `lifecycle` (`set_lifecycle`).
const LIFECYCLE_SETTING_PREFIX: &str = "plugin_lifecycle:";
/// `true` for a plugin the operator lets run without its sandbox here.
const UNSANDBOXED_SETTING_PREFIX: &str = "plugin_unsandboxed:";
/// The last ACP agents a plugin announced, kept so the Chat can offer them
/// (and wake the plugin) while its on-demand process is stopped.
const ACP_AGENTS_SETTING_PREFIX: &str = "plugin_acp_agents:";
/// The inference services an on-demand plugin last published, kept so a
/// stopped engine is still offered to the deploy screen (status `stopped`).
const INFERENCE_SERVICES_SETTING_PREFIX: &str = "plugin_inference_services:";
/// `plugin_ui_asset:<code>:<path>`: the last copy of an asset the shell needs
/// while the plugin's process is down (its i18n catalogs and menu icon), as the
/// host answered `ui.asset`. See `PluginRuntime::shell_asset`.
const UI_ASSET_SETTING_PREFIX: &str = "plugin_ui_asset:";

/// Plugin codes come from the license service, from GitHub releases or from
/// manifests of local sources. They also make up URL segments and directories;
/// we accept generic slugs, but never separators or path segments.
pub(crate) fn is_valid_plugin_code(code: &str) -> bool {
    let bytes = code.as_bytes();
    !bytes.is_empty()
        && bytes.len() <= 128
        && bytes[0].is_ascii_alphanumeric()
        && bytes[bytes.len() - 1].is_ascii_alphanumeric()
        && bytes
            .iter()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
}

/// Reads `lifecycle: "on_demand"` from an already validated and saved UI manifest.
fn manifest_is_on_demand(raw: Option<&serde_json::Value>) -> bool {
    raw.and_then(|manifest| manifest.get("lifecycle"))
        .and_then(|lifecycle| {
            serde_json::from_value::<crate::plugin_ui::Lifecycle>(lifecycle.clone()).ok()
        })
        .is_some_and(crate::plugin_ui::Lifecycle::is_on_demand)
}

#[derive(Debug, Clone)]
pub(crate) struct LicenseClientError {
    code: LicenseErrorCode,
    message: String,
}

impl LicenseClientError {
    pub(crate) fn new(code: LicenseErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }

    pub(crate) fn code(&self) -> LicenseErrorCode {
        self.code
    }
}

impl fmt::Display for LicenseClientError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "licensing request failed ({:?}): {}",
            self.code, self.message
        )
    }
}

impl std::error::Error for LicenseClientError {}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct HeartbeatResponse {
    pub license_id: String,
    pub activation_id: String,
    pub lease_id: String,
    pub lease_token: String,
    pub licensed_plugins: Vec<String>,
    pub license_expires_at: Option<String>,
    pub activation_count: Option<u32>,
    pub max_activations: Option<u32>,
    #[serde(default)]
    pub plugin_usage: Vec<enterprise_protocol::PluginUsage>,
    #[serde(default)]
    pub activation_candidates: Vec<enterprise_protocol::ActivationCandidate>,
    pub lease_expires_at: String,
    pub heartbeat_due_at: String,
    pub grace_seconds: u64,
    pub plugin_release_id: String,
    pub release_changed: bool,
    pub available_release_id: Option<String>,
    pub grant: Grant,
}

#[async_trait]
pub(crate) trait LicenseService: Send + Sync {
    async fn validate(
        &self,
        _request: RequestEnvelope<enterprise_protocol::ValidatePayload>,
    ) -> Result<ResponseEnvelope<enterprise_protocol::ValidateResponse>, LicenseClientError> {
        Err(LicenseClientError::new(
            LicenseErrorCode::ServerError,
            "license validation not available",
        ))
    }

    async fn activate(
        &self,
        request: RequestEnvelope<ActivationPayload>,
    ) -> Result<ResponseEnvelope<ActivationResponse>, LicenseClientError>;

    async fn heartbeat(
        &self,
        request: RequestEnvelope<HeartbeatPayload>,
        lease_token: &str,
    ) -> Result<ResponseEnvelope<HeartbeatResponse>, LicenseClientError>;

    async fn status(
        &self,
        _persisted: &PersistedPluginState,
        _fingerprint: &Fingerprint,
    ) -> Result<ResponseEnvelope<enterprise_protocol::LicenseStatusResponse>, LicenseClientError>
    {
        Err(LicenseClientError::new(
            LicenseErrorCode::ServerError,
            "license status not available",
        ))
    }

    async fn manifest(
        &self,
        _plugin_code: &str,
        _lease_token: &str,
        _lease_id: &str,
        _os: &str,
        _arch: &str,
    ) -> Result<ManifestResponse, LicenseClientError> {
        Err(LicenseClientError::new(
            LicenseErrorCode::ServerError,
            "plugin manifest not available",
        ))
    }

    async fn verify_grant(&self, _response: &ActivationResponse) -> Result<(), LicenseClientError> {
        Ok(())
    }

    async fn verify_manifest(
        &self,
        _manifest: &enterprise_protocol::PluginManifest,
    ) -> Result<(), LicenseClientError> {
        Ok(())
    }

    async fn download(&self, _grant: &DownloadGrant) -> Result<Vec<u8>, LicenseClientError> {
        Err(LicenseClientError::new(
            LicenseErrorCode::ServerError,
            "plugin download not available",
        ))
    }

    async fn deactivate(
        &self,
        _activation_id: &str,
        _activation_token: &str,
        _fingerprint: &Fingerprint,
    ) -> Result<(), LicenseClientError> {
        Err(LicenseClientError::new(
            LicenseErrorCode::ServerError,
            "license deactivation not available",
        ))
    }
}

#[derive(Clone)]
pub(crate) struct HttpLicenseService {
    client: reqwest::Client,
    base_url: String,
}

impl HttpLicenseService {
    pub(crate) fn new(base_url: impl Into<String>) -> Self {
        Self {
            client: reqwest::Client::new(),
            base_url: base_url.into().trim_end_matches('/').to_owned(),
        }
    }

    fn activation_url(&self) -> String {
        format!("{}/v1/licenses/activations", self.base_url)
    }

    fn heartbeat_url(&self) -> String {
        format!("{}/v1/licenses/leases/heartbeat", self.base_url)
    }

    fn validate_url(&self) -> String {
        format!("{}/v1/licenses/validate", self.base_url)
    }

    fn manifest_url(&self, plugin_code: &str, lease_id: &str, os: &str, arch: &str) -> String {
        let mut url = reqwest::Url::parse(&format!(
            "{}/v1/plugins/{plugin_code}/manifest",
            self.base_url
        ))
        .expect("license base URL must be valid");
        url.query_pairs_mut()
            .append_pair("lease_id", lease_id)
            .append_pair("os", os)
            .append_pair("arch", arch)
            .append_pair("channel", "stable")
            .append_pair("host_version", env!("CARGO_PKG_VERSION"))
            .append_pair(
                "plugin_abi",
                &enterprise_protocol::PLUGIN_ABI_VERSION.to_string(),
            );
        url.into()
    }
}

#[async_trait]
impl LicenseService for HttpLicenseService {
    async fn validate(
        &self,
        request: RequestEnvelope<enterprise_protocol::ValidatePayload>,
    ) -> Result<ResponseEnvelope<enterprise_protocol::ValidateResponse>, LicenseClientError> {
        let response = self
            .client
            .post(self.validate_url())
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .json(&request)
            .send()
            .await
            .map_err(|error| {
                LicenseClientError::new(LicenseErrorCode::ServerError, error.to_string())
            })?;
        let status = response.status();
        let body = response.bytes().await.map_err(|error| {
            LicenseClientError::new(LicenseErrorCode::ServerError, error.to_string())
        })?;
        if status.is_success() {
            serde_json::from_slice(&body).map_err(|error| {
                LicenseClientError::new(LicenseErrorCode::ServerError, error.to_string())
            })
        } else {
            Err(parse_license_error(status, &body, &request.request_id))
        }
    }

    async fn activate(
        &self,
        request: RequestEnvelope<ActivationPayload>,
    ) -> Result<ResponseEnvelope<ActivationResponse>, LicenseClientError> {
        let response = self
            .client
            .post(self.activation_url())
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .json(&request)
            .send()
            .await
            .map_err(|error| {
                LicenseClientError::new(LicenseErrorCode::ServerError, error.to_string())
            })?;

        let status = response.status();
        let body = response.bytes().await.map_err(|error| {
            LicenseClientError::new(LicenseErrorCode::ServerError, error.to_string())
        })?;
        if status.is_success() {
            serde_json::from_slice(&body).map_err(|error| {
                LicenseClientError::new(LicenseErrorCode::ServerError, error.to_string())
            })
        } else {
            Err(parse_license_error(status, &body, &request.request_id))
        }
    }

    async fn verify_grant(&self, response: &ActivationResponse) -> Result<(), LicenseClientError> {
        let keys = self.public_keys().await?;
        let body = verify_signed_bytes(&keys, &response.grant, "grant")?;
        let grant: enterprise_protocol::GrantBody =
            serde_json::from_slice(&body).map_err(|_| {
                LicenseClientError::new(LicenseErrorCode::ServerError, "invalid license grant")
            })?;
        if grant.product != "pom"
            || grant.iss != "license.pieceofmind.cloud"
            || grant.plugin_code != response.plugin_code
            || grant.activation_id != response.activation_id
            || grant.lease_id != response.lease_id
            || grant.node_id.is_empty()
            || grant.fingerprint_scheme != enterprise_protocol::FINGERPRINT_SCHEME
            || !grant.fingerprint_hash.starts_with("sha256:")
            || grant.release_id != response.plugin_release_id
        {
            return Err(LicenseClientError::new(
                LicenseErrorCode::ServerError,
                "license grant does not match the activation",
            ));
        }
        Ok(())
    }

    async fn verify_manifest(
        &self,
        manifest: &enterprise_protocol::PluginManifest,
    ) -> Result<(), LicenseClientError> {
        let keys = self.public_keys().await?;
        let value = serde_json::to_value(manifest).map_err(|error| {
            LicenseClientError::new(LicenseErrorCode::ServerError, error.to_string())
        })?;
        let signature = value
            .get("signature")
            .and_then(serde_json::Value::as_str)
            .ok_or_else(|| {
                LicenseClientError::new(
                    LicenseErrorCode::ServerError,
                    "plugin manifest without a signature",
                )
            })?
            .to_owned();
        let mut unsigned = value;
        unsigned
            .as_object_mut()
            .expect("manifest serializes as an object")
            .remove("signature");
        let bytes = canonical_json(&unsigned)
            .map_err(|error| LicenseClientError::new(LicenseErrorCode::ServerError, error))?;
        verify_public_signature(&keys, &manifest.key_id, &signature, &bytes, "manifest")
    }

    async fn heartbeat(
        &self,
        request: RequestEnvelope<HeartbeatPayload>,
        lease_token: &str,
    ) -> Result<ResponseEnvelope<HeartbeatResponse>, LicenseClientError> {
        let response = self
            .client
            .post(self.heartbeat_url())
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .bearer_auth(lease_token)
            .json(&request)
            .send()
            .await
            .map_err(|error| {
                LicenseClientError::new(LicenseErrorCode::ServerError, error.to_string())
            })?;
        let status = response.status();
        let body = response.bytes().await.map_err(|error| {
            LicenseClientError::new(LicenseErrorCode::ServerError, error.to_string())
        })?;
        if status.is_success() {
            serde_json::from_slice(&body).map_err(|error| {
                LicenseClientError::new(LicenseErrorCode::ServerError, error.to_string())
            })
        } else {
            Err(parse_license_error(status, &body, &request.request_id))
        }
    }

    async fn status(
        &self,
        persisted: &PersistedPluginState,
        fingerprint: &Fingerprint,
    ) -> Result<ResponseEnvelope<enterprise_protocol::LicenseStatusResponse>, LicenseClientError>
    {
        let mut url = reqwest::Url::parse(&format!("{}/v1/licenses/status", self.base_url))
            .expect("license base URL must be valid");
        url.query_pairs_mut()
            .append_pair("activation_id", &persisted.activation_id)
            .append_pair("lease_id", &persisted.lease_id)
            .append_pair("fingerprint_scheme", &fingerprint.scheme)
            .append_pair("fingerprint", &fingerprint.hash)
            .append_pair("os", &fingerprint.platform)
            .append_pair("arch", &fingerprint.arch)
            .append_pair("host_version", env!("CARGO_PKG_VERSION"));
        let response = self
            .client
            .get(url)
            .bearer_auth(&persisted.lease_token)
            .send()
            .await
            .map_err(|error| {
                LicenseClientError::new(LicenseErrorCode::ServerError, error.to_string())
            })?;
        let status = response.status();
        let body = response.bytes().await.map_err(|error| {
            LicenseClientError::new(LicenseErrorCode::ServerError, error.to_string())
        })?;
        if status.is_success() {
            serde_json::from_slice(&body).map_err(|error| {
                LicenseClientError::new(LicenseErrorCode::ServerError, error.to_string())
            })
        } else {
            Err(parse_license_error(status, &body, "status"))
        }
    }

    async fn manifest(
        &self,
        plugin_code: &str,
        lease_token: &str,
        lease_id: &str,
        os: &str,
        arch: &str,
    ) -> Result<ManifestResponse, LicenseClientError> {
        let response = self
            .client
            .get(self.manifest_url(plugin_code, lease_id, os, arch))
            .bearer_auth(lease_token)
            .send()
            .await
            .map_err(|error| {
                LicenseClientError::new(LicenseErrorCode::ServerError, error.to_string())
            })?;
        let status = response.status();
        let body = response.bytes().await.map_err(|error| {
            LicenseClientError::new(LicenseErrorCode::ServerError, error.to_string())
        })?;
        if !status.is_success() {
            return Err(parse_license_error(status, &body, "manifest"));
        }
        let manifest = serde_json::from_slice::<ManifestResponse>(&body)
            .or_else(|_| {
                serde_json::from_slice::<ResponseEnvelope<ManifestResponse>>(&body)
                    .map(|envelope| envelope.payload)
            })
            .map_err(|error| {
                LicenseClientError::new(LicenseErrorCode::ServerError, error.to_string())
            })?;
        self.verify_manifest(&manifest.manifest).await?;
        Ok(manifest)
    }

    async fn download(&self, grant: &DownloadGrant) -> Result<Vec<u8>, LicenseClientError> {
        let url = if grant.url.starts_with("http://") || grant.url.starts_with("https://") {
            grant.url.clone()
        } else {
            format!("{}/{}", self.base_url, grant.url.trim_start_matches('/'))
        };
        let response = self
            .client
            .get(url)
            .bearer_auth(&grant.token)
            .send()
            .await
            .map_err(|error| {
                LicenseClientError::new(LicenseErrorCode::ServerError, error.to_string())
            })?;
        let status = response.status();
        let body = response.bytes().await.map_err(|error| {
            LicenseClientError::new(LicenseErrorCode::ServerError, error.to_string())
        })?;
        if !status.is_success() {
            return Err(parse_license_error(status, &body, "download"));
        }
        Ok(body.to_vec())
    }

    async fn deactivate(
        &self,
        activation_id: &str,
        activation_token: &str,
        fingerprint: &Fingerprint,
    ) -> Result<(), LicenseClientError> {
        let request = RequestEnvelope::new(
            uuid::Uuid::new_v4().to_string(),
            format!("deactivate:{activation_id}:{}", fingerprint.hash),
            client_info(),
            enterprise_protocol::DeactivatePayload {
                fingerprint_scheme: fingerprint.scheme.clone(),
                fingerprint: fingerprint.hash.clone(),
                reason: "operator_request".into(),
            },
        );
        let response = self
            .client
            .delete(format!(
                "{}/v1/licenses/activations/{activation_id}",
                self.base_url
            ))
            .bearer_auth(activation_token)
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .json(&request)
            .send()
            .await
            .map_err(|error| {
                LicenseClientError::new(LicenseErrorCode::ServerError, error.to_string())
            })?;
        if response.status().is_success() {
            Ok(())
        } else {
            let status = response.status();
            let body = response.bytes().await.unwrap_or_default();
            Err(parse_license_error(status, &body, "deactivate"))
        }
    }
}

#[derive(Debug, Deserialize)]
struct PublicKeysResponse {
    keys: Vec<PublicKeyInfo>,
}

#[derive(Debug, Deserialize)]
struct PublicKeyInfo {
    key_id: String,
    alg: String,
    public_key: String,
}

impl HttpLicenseService {
    async fn public_keys(&self) -> Result<Vec<PublicKeyInfo>, LicenseClientError> {
        let response = self
            .client
            .get(format!("{}/v1/keys", self.base_url))
            .send()
            .await
            .map_err(|error| {
                LicenseClientError::new(LicenseErrorCode::ServerError, error.to_string())
            })?;
        let status = response.status();
        let body = response.bytes().await.map_err(|error| {
            LicenseClientError::new(LicenseErrorCode::ServerError, error.to_string())
        })?;
        if !status.is_success() {
            return Err(parse_license_error(status, &body, "keys"));
        }
        serde_json::from_slice::<PublicKeysResponse>(&body)
            .map(|response| response.keys)
            .map_err(|error| {
                LicenseClientError::new(LicenseErrorCode::ServerError, error.to_string())
            })
    }
}

fn verify_signed_bytes(
    keys: &[PublicKeyInfo],
    grant: &enterprise_protocol::Grant,
    kind: &str,
) -> Result<Vec<u8>, LicenseClientError> {
    let body = URL_SAFE_NO_PAD.decode(&grant.body).map_err(|_| {
        LicenseClientError::new(
            LicenseErrorCode::ServerError,
            format!("malformed license {kind}"),
        )
    })?;
    verify_public_signature(keys, &grant.key_id, &grant.signature, &body, kind)?;
    Ok(body)
}

fn verify_public_signature(
    keys: &[PublicKeyInfo],
    key_id: &str,
    signature: &str,
    bytes: &[u8],
    kind: &str,
) -> Result<(), LicenseClientError> {
    let key = keys
        .iter()
        .find(|key| key.key_id == key_id)
        .ok_or_else(|| {
            LicenseClientError::new(
                LicenseErrorCode::ServerError,
                format!("unknown {kind} public key"),
            )
        })?;
    if key.alg != "Ed25519" {
        return Err(LicenseClientError::new(
            LicenseErrorCode::ServerError,
            format!("unsupported {kind} algorithm"),
        ));
    }
    let raw_key = URL_SAFE_NO_PAD.decode(&key.public_key).map_err(|_| {
        LicenseClientError::new(
            LicenseErrorCode::ServerError,
            format!("invalid {kind} public key"),
        )
    })?;
    let raw_key: [u8; 32] = raw_key.try_into().map_err(|_| {
        LicenseClientError::new(
            LicenseErrorCode::ServerError,
            format!("invalid {kind} public key size"),
        )
    })?;
    let verifying_key = VerifyingKey::from_bytes(&raw_key).map_err(|_| {
        LicenseClientError::new(
            LicenseErrorCode::ServerError,
            format!("invalid {kind} public key"),
        )
    })?;
    let signature = URL_SAFE_NO_PAD.decode(signature).map_err(|_| {
        LicenseClientError::new(
            LicenseErrorCode::ServerError,
            format!("invalid {kind} signature"),
        )
    })?;
    let signature = Signature::from_slice(&signature).map_err(|_| {
        LicenseClientError::new(
            LicenseErrorCode::ServerError,
            format!("invalid {kind} signature size"),
        )
    })?;
    verifying_key.verify(bytes, &signature).map_err(|_| {
        LicenseClientError::new(
            LicenseErrorCode::ServerError,
            format!("{kind} signature does not match"),
        )
    })
}

fn canonical_json(value: &serde_json::Value) -> Result<Vec<u8>, String> {
    match value {
        serde_json::Value::Null | serde_json::Value::Bool(_) | serde_json::Value::Number(_) => {
            serde_json::to_vec(value).map_err(|error| error.to_string())
        }
        serde_json::Value::String(value) => {
            serde_json::to_vec(value).map_err(|error| error.to_string())
        }
        serde_json::Value::Array(values) => {
            let mut output = vec![b'['];
            for (index, value) in values.iter().enumerate() {
                if index > 0 {
                    output.push(b',');
                }
                output.extend(canonical_json(value)?);
            }
            output.push(b']');
            Ok(output)
        }
        serde_json::Value::Object(values) => {
            let mut keys = values.keys().collect::<Vec<_>>();
            keys.sort();
            let mut output = vec![b'{'];
            for (index, key) in keys.iter().enumerate() {
                if index > 0 {
                    output.push(b',');
                }
                output.extend(serde_json::to_vec(key).map_err(|error| error.to_string())?);
                output.push(b':');
                output.extend(canonical_json(&values[*key])?);
            }
            output.push(b'}');
            Ok(output)
        }
    }
}

fn parse_license_error(status: StatusCode, body: &[u8], _request_id: &str) -> LicenseClientError {
    let body = serde_json::from_slice::<serde_json::Value>(body).ok();
    let wire_code = body
        .as_ref()
        .and_then(|body| body.get("code"))
        .and_then(serde_json::Value::as_str);
    let code = wire_code
        .and_then(license_error_code_from_wire)
        .unwrap_or_else(|| match status {
            StatusCode::TOO_MANY_REQUESTS => LicenseErrorCode::RateLimited,
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => LicenseErrorCode::InvalidKey,
            _ => LicenseErrorCode::ServerError,
        });
    let message = body
        .as_ref()
        .and_then(|body| body.get("message_for_user"))
        .and_then(serde_json::Value::as_str)
        .unwrap_or("The license server is unavailable.");
    LicenseClientError::new(code, message)
}

fn license_error_code_from_wire(code: &str) -> Option<LicenseErrorCode> {
    Some(match code {
        "INVALID_KEY" => LicenseErrorCode::InvalidKey,
        "FEATURE_NOT_ENTITLED" => LicenseErrorCode::FeatureNotEntitled,
        "TOO_MANY_ACTIVATIONS" => LicenseErrorCode::TooManyActivations,
        "EXPIRED" | "LEASE_EXPIRED" => LicenseErrorCode::Expired,
        "SUSPENDED" => LicenseErrorCode::Suspended,
        "REVOKED" | "RELEASE_REVOKED" => LicenseErrorCode::Revoked,
        "FINGERPRINT_MISMATCH" => LicenseErrorCode::FingerprintMismatch,
        // The server only answers ACTIVATION_UNKNOWN on deactivate: it does not know this
        // activation.
        "LEASE_UNKNOWN" | "ACTIVATION_UNKNOWN" => LicenseErrorCode::LeaseUnknown,
        "RATE_LIMITED" => LicenseErrorCode::RateLimited,
        _ => return None,
    })
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct PersistedPluginState {
    pub license_id: String,
    pub activation_id: String,
    pub activation_token: String,
    pub lease_id: String,
    pub lease_token: String,
    pub fingerprint: Fingerprint,
    pub signed_grant: Grant,
    #[serde(default)]
    pub licensed_plugins: Vec<String>,
    #[serde(default)]
    pub plugin_usage: Vec<enterprise_protocol::PluginUsage>,
    #[serde(default)]
    pub activation_candidates: Vec<enterprise_protocol::ActivationCandidate>,
    #[serde(default)]
    pub license_expires_at: Option<String>,
    #[serde(default)]
    pub activation_count: Option<u32>,
    #[serde(default)]
    pub max_activations: Option<u32>,
    pub lease_expires_at: String,
    pub heartbeat_due_at: String,
    pub grace_seconds: u64,
    pub last_success_at: Option<String>,
    /// Moment the installed release's host became ready. Heartbeats and update
    /// checks do not change this field.
    #[serde(default)]
    pub installed_at: Option<String>,
    /// Last manifest query that completed successfully, whether or not there is a
    /// new release. A query that fails preserves the last good one.
    #[serde(default)]
    pub update_checked_at: Option<String>,
    /// The release actually downloaded, verified and installed on this machine.
    /// Only a completed install by `activate_and_install`/the final step of
    /// `activate` (with no real download, used only in this module's tests) and
    /// `apply_update` can advance this field - a heartbeat alone never confirms
    /// a download. `#[serde(rename)]` preserves the `plugin_release_id` key
    /// already persisted in existing installations.
    ///
    /// Fixed defect (2026-09-21): the heartbeat wrote here the
    /// `plugin_release_id` it itself receives from the server, even when no
    /// download had happened. Since `detect_update` compares the manifest's
    /// `release_id` against exactly this field, clicking "Update" (which calls
    /// heartbeat and then `detect_update` in the same action) corrupted its own
    /// comparison baseline and always concluded "no update" - unrelated to the
    /// release's semver format (`+build.N` works normally in the string
    /// comparison; the problem was the write order, not the format). See
    /// `docs/subsystems/enterprise-licensing.md`.
    #[serde(rename = "plugin_release_id")]
    pub installed_release_id: String,
    pub plugin_version: String,
    pub features: Vec<String>,
    pub plugin_sha256: String,
    pub plugin_path: Option<String>,
    #[serde(default)]
    pub preferences_schema: Option<enterprise_protocol::PluginPreferencesSchema>,
    /// The installed release's sandbox; `None` for a legacy plugin.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sandbox: Option<enterprise_protocol::PluginSandbox>,
    /// The installed release's MCP tools; `None` when it declares none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tools: Option<enterprise_protocol::PluginTools>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub engine_routes: Option<enterprise_protocol::EngineRoutes>,
    /// Last installation/handshake failure, without changing the license state.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub installation_error: Option<String>,
}

/// State for a public GitHub plugin installed without a license lease. Stored
/// separately from `plugin_license:<code>` so free distribution never becomes
/// a synthetic license or entitlement.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct PublicPluginInstallState {
    fingerprint: Fingerprint,
    #[serde(default)]
    repository_id: Option<String>,
    #[serde(default)]
    repository_url: Option<String>,
    installed_release_id: String,
    plugin_version: String,
    features: Vec<String>,
    plugin_sha256: String,
    size: u64,
    plugin_path: String,
    preferences_schema: Option<enterprise_protocol::PluginPreferencesSchema>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    sandbox: Option<enterprise_protocol::PluginSandbox>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    tools: Option<enterprise_protocol::PluginTools>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    engine_routes: Option<enterprise_protocol::EngineRoutes>,
    installed_at: String,
}

/// Local development artifact installed from a mounted source. Kept separate
/// from license and GitHub state: it starts a host but grants no features.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct DevelopmentPluginInstallState {
    fingerprint: Fingerprint,
    plugin_sha256: String,
    size: u64,
    plugin_path: String,
    installed_at: String,
    /// From the source's release manifest at rebuild time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    sandbox: Option<enterprise_protocol::PluginSandbox>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    tools: Option<enterprise_protocol::PluginTools>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    engine_routes: Option<enterprise_protocol::EngineRoutes>,
}

/// A version update available for installation - of the plugin itself, never of
/// `pom_core` (see `crate::pom_core_update::CoreUpdate`, the deliberately
/// separate sibling type).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct PluginUpdateInfo {
    pub release_id: String,
    pub version: String,
    pub changelog: Option<String>,
}

/// The stable contract the Plugins screen reads. One entry per catalog
/// `plugin_code`, even when the operator never activated that plugin - that is
/// how the screen shows "available for purchase" next to the already active
/// ones.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct PluginStatus {
    pub code: String,
    /// `true` only when the plugin's host was installed and is ready.
    pub active: bool,
    pub state: LicenseState,
    pub features: Vec<String>,
    pub manage_url: String,
    pub plugin_version: Option<String>,
    pub lease_expires_at: Option<String>,
    /// Validity of the LICENSE, distinct from the technical `lease_expires_at`
    /// above (the lease renews on every heartbeat and usually expires in days;
    /// the purchased license usually expires in months or years). Read from
    /// `LicenseStatusResponse::license_expires_at` (`GET /v1/licenses/status`),
    /// never from the lease - showing the lease as if it were the license's
    /// validity is the confusion this field exists to avoid.
    pub license_expires_at: Option<String>,
    pub activation_count: Option<u32>,
    pub max_activations: Option<u32>,
    pub licensed_plugins: Vec<String>,
    pub plugin_usage: Vec<enterprise_protocol::PluginUsage>,
    pub activation_candidates: Vec<enterprise_protocol::ActivationCandidate>,
    pub installed_at: Option<String>,
    pub update_checked_at: Option<String>,
    pub available_update: Option<PluginUpdateInfo>,
    /// Installation failure shown separately from the license validity state.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub installation_error: Option<String>,
    #[serde(default)]
    pub public_install: bool,
    /// True when the running artifact was built from a local development source.
    #[serde(default)]
    pub development_install: bool,
    /// URL of the local GitHub source used by the public installation, if installed.
    #[serde(default)]
    pub github_repository: Option<String>,
    #[serde(default)]
    pub preferences_schema: Option<enterprise_protocol::PluginPreferencesSchema>,
    #[serde(default)]
    pub preferences: Option<enterprise_protocol::PluginPreferences>,
    /// The sandbox the installed release declares. `None` is a legacy plugin,
    /// which runs without a sandbox; the Plugins screen says so.
    #[serde(default)]
    pub sandbox: Option<enterprise_protocol::PluginSandbox>,
    /// Whether the plugin's host runs inside that sandbox. Always `false`
    /// until `pom-plugin-host` applies it (phase 2 of the sandbox plan): the
    /// screen must not claim an isolation the node does not give yet.
    #[serde(default)]
    pub sandbox_enforced: bool,
    /// The engine routes the installed release declares (`engine_routes`),
    /// listed on the plugin's card; `None` when it declares none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub engine_routes: Option<enterprise_protocol::EngineRoutes>,
    /// The level the running host reported: `baseline` or `pid_namespace`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sandbox_level: Option<enterprise_protocol::SandboxLevel>,
    /// The operator lets this plugin run without its sandbox on this machine.
    #[serde(default)]
    pub sandbox_off: bool,
    /// On-demand plugin on this machine: the operator's choice, else the
    /// manifest's `lifecycle: "on_demand"`.
    #[serde(default)]
    pub on_demand: bool,
    /// The manifest's own lifecycle: `on_demand` or `resident`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lifecycle_default: Option<String>,
    /// The operator's choice for this machine, when it overrides the manifest.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lifecycle_override: Option<String>,
    /// `true` when the host process is running. An on-demand plugin can
    /// be `active` (installed and licensed) with `running` false.
    #[serde(default)]
    pub running: bool,
}

impl PluginStatus {
    fn inactive(code: &str) -> Self {
        Self {
            code: code.to_owned(),
            active: false,
            state: LicenseState::NeedsActivation,
            features: Vec::new(),
            manage_url: enterprise_protocol::PLUGIN_MANAGE_URL.to_owned(),
            plugin_version: None,
            lease_expires_at: None,
            license_expires_at: None,
            activation_count: None,
            max_activations: None,
            licensed_plugins: Vec::new(),
            plugin_usage: Vec::new(),
            activation_candidates: Vec::new(),
            installed_at: None,
            update_checked_at: None,
            available_update: None,
            installation_error: None,
            public_install: false,
            development_install: false,
            github_repository: None,
            preferences_schema: None,
            preferences: None,
            sandbox: None,
            sandbox_enforced: false,
            engine_routes: None,
            sandbox_level: None,
            sandbox_off: false,
            on_demand: false,
            lifecycle_default: None,
            lifecycle_override: None,
            running: false,
        }
    }

    pub(crate) fn has_feature(&self, feature: &str) -> bool {
        self.active && self.features.iter().any(|value| value == feature)
    }
}

#[derive(Debug, Clone)]
struct PendingActivation {
    response: ActivationResponse,
    fingerprint: Fingerprint,
}

/// State and lifecycle of ONE plugin (`plugin_code`). Each instance is
/// self-contained: its own activation, lease, heartbeat, process host and
/// version update check, independent of any other plugin. `PluginManager` keeps
/// one per catalog entry.
pub(crate) struct PluginRuntime {
    code: String,
    service: Arc<dyn LicenseService>,
    fingerprint: Fingerprint,
    status: Arc<RwLock<PluginStatus>>,
    pending: Arc<Mutex<Option<PendingActivation>>>,
    persisted: Arc<Mutex<Option<PersistedPluginState>>>,
    database: Option<Arc<crate::db::PomDb>>,
    host: Arc<Mutex<Option<crate::plugin_host::PluginHost>>>,
    /// Explicitly models a ready host in tests that do not spawn a process.
    #[cfg(test)]
    mock_host_ready: std::sync::atomic::AtomicBool,
    update_lock: Arc<Mutex<()>>,
    public_install: Arc<Mutex<Option<PublicPluginInstallState>>>,
    development_install: Arc<Mutex<Option<DevelopmentPluginInstallState>>>,
    /// Context the node hands to every plugin host (`host.configure`), shared
    /// with the [`PluginManager`]. `None` until the gateway is ready.
    host_context: HostContext,
    /// The folders of the node context the running host's sandbox was started
    /// with (`sandbox_context_dirs`); `None` for a host without a sandbox. A
    /// sandbox cannot be widened in place, so a context that names other folders
    /// restarts the host (`reconfigure_running_host`).
    sandbox_dirs: Arc<std::sync::Mutex<Option<Vec<String>>>>,
    /// Last `ui.manifest` the host returned, raw and already validated. Saved
    /// in the database so the menu of an on-demand plugin keeps existing
    /// while its process is stopped (the manifest can only be requested from a running host).
    ui_manifest_raw: Arc<Mutex<Option<serde_json::Value>>>,
    /// The shell assets of the current manifest were copied from the host
    /// already; reset when the manifest changes.
    shell_assets_kept: std::sync::atomic::AtomicBool,
    /// `lifecycle: "on_demand"` of the last known manifest. It comes from the cache, so
    /// it applies at boot, before any process starts.
    on_demand: std::sync::atomic::AtomicBool,
    /// The operator's lifecycle for this machine: 0 none (the manifest
    /// decides), 1 on demand, 2 resident (`set_lifecycle`).
    lifecycle_override: std::sync::atomic::AtomicU8,
    /// The operator's choice to run it without its sandbox (`set_sandbox_off`).
    sandbox_off: std::sync::atomic::AtomicBool,
    /// A resident plugin the operator stopped (`close_on_demand`): neither the
    /// heartbeat nor an update brings its process back until it is opened
    /// again. In memory only, so the next start of POM starts it, as always on
    /// promises.
    operator_stopped: std::sync::atomic::AtomicBool,
    /// This plugin's secret for the node's loopback API (`crate::plugin_host_api`),
    /// new at every start of the node and handed over in `host.configure`.
    host_api_token: String,
    /// Set by the manager: fired when what this plugin offers as MCP tools may
    /// have changed (activation, deactivation, update, license stop).
    tools_changed: std::sync::OnceLock<tokio::sync::broadcast::Sender<()>>,
}

/// What the node hands to each plugin host through the `host.configure` operation.
type HostContext = Arc<StdRwLock<Option<serde_json::Value>>>;

/// Plugins that always run, whatever their manifest or the operator says: the
/// logs plugin (the business pack) records every request and serves the
/// quota, so a stopped process would leave gaps in both.
pub(crate) const ALWAYS_ON_PLUGINS: &[&str] = &["logs"];

impl PluginRuntime {
    fn new(
        code: &str,
        service: Arc<dyn LicenseService>,
        fingerprint: Fingerprint,
        database: Option<Arc<crate::db::PomDb>>,
        host_context: HostContext,
    ) -> Self {
        let public_install = database
            .as_ref()
            .and_then(|database| {
                database
                    .local_setting_json(&format!("{PUBLIC_INSTALL_SETTING_PREFIX}{code}"))
                    .ok()
                    .flatten()
            })
            .and_then(|value| serde_json::from_str(&value).ok());
        let development_install = database
            .as_ref()
            .and_then(|database| {
                database
                    .local_setting_json(&format!("{DEVELOPMENT_INSTALL_SETTING_PREFIX}{code}"))
                    .ok()
                    .flatten()
            })
            .and_then(|value| serde_json::from_str(&value).ok());
        let ui_manifest_raw = database
            .as_ref()
            .and_then(|database| {
                database
                    .local_setting_json(&format!("{UI_MANIFEST_SETTING_PREFIX}{code}"))
                    .ok()
                    .flatten()
            })
            .and_then(|value| serde_json::from_str::<serde_json::Value>(&value).ok());
        let on_demand = manifest_is_on_demand(ui_manifest_raw.as_ref());
        let lifecycle_override = database
            .as_ref()
            .and_then(|database| {
                database
                    .local_setting_json(&format!("{LIFECYCLE_SETTING_PREFIX}{code}"))
                    .ok()
                    .flatten()
            })
            .and_then(|value| serde_json::from_str::<String>(&value).ok())
            .map_or(0, |value| match value.as_str() {
                "on_demand" => 1,
                "resident" => 2,
                _ => 0,
            });
        let sandbox_off = database
            .as_ref()
            .and_then(|database| {
                database
                    .local_setting_json(&format!("{UNSANDBOXED_SETTING_PREFIX}{code}"))
                    .ok()
                    .flatten()
            })
            .is_some_and(|value| value == "true");
        Self {
            code: code.to_owned(),
            service,
            fingerprint,
            status: Arc::new(RwLock::new(PluginStatus::inactive(code))),
            pending: Arc::new(Mutex::new(None)),
            persisted: Arc::new(Mutex::new(None)),
            database,
            host: Arc::new(Mutex::new(None)),
            #[cfg(test)]
            mock_host_ready: std::sync::atomic::AtomicBool::new(false),
            update_lock: Arc::new(Mutex::new(())),
            public_install: Arc::new(Mutex::new(public_install)),
            development_install: Arc::new(Mutex::new(development_install)),
            host_context,
            sandbox_dirs: Arc::new(std::sync::Mutex::new(None)),
            ui_manifest_raw: Arc::new(Mutex::new(ui_manifest_raw)),
            shell_assets_kept: std::sync::atomic::AtomicBool::new(false),
            on_demand: std::sync::atomic::AtomicBool::new(on_demand),
            lifecycle_override: std::sync::atomic::AtomicU8::new(lifecycle_override),
            sandbox_off: std::sync::atomic::AtomicBool::new(sandbox_off),
            operator_stopped: std::sync::atomic::AtomicBool::new(false),
            host_api_token: hex::encode(rand::random::<[u8; 32]>()),
            tools_changed: std::sync::OnceLock::new(),
        }
    }

    /// Whether the plugin runs on demand on this machine: the operator's
    /// choice (`set_lifecycle`) when there is one, else the manifest's
    /// `lifecycle`. Boot, heartbeat, open and close all read it.
    fn on_demand(&self) -> bool {
        if ALWAYS_ON_PLUGINS.contains(&self.code.as_str()) {
            return false;
        }
        match self
            .lifecycle_override
            .load(std::sync::atomic::Ordering::Acquire)
        {
            1 => true,
            2 => false,
            _ => self.manifest_on_demand(),
        }
    }

    /// Whether the process is meant to be down: an on-demand plugin, or a
    /// resident one the operator stopped. Its menu and manifest come from the
    /// cache, and it counts as ready without a process.
    fn stopped_by_choice(&self) -> bool {
        self.on_demand()
            || self
                .operator_stopped
                .load(std::sync::atomic::Ordering::Acquire)
    }

    /// The manifest's own `lifecycle: "on_demand"`.
    fn manifest_on_demand(&self) -> bool {
        self.on_demand.load(std::sync::atomic::Ordering::Acquire)
    }

    /// The operator's lifecycle for this machine, if any.
    fn lifecycle_override(&self) -> Option<&'static str> {
        match self
            .lifecycle_override
            .load(std::sync::atomic::Ordering::Acquire)
        {
            1 => Some("on_demand"),
            2 => Some("resident"),
            _ => None,
        }
    }

    /// Sets how this plugin loads on this machine (`Some(true)` on demand,
    /// `Some(false)` always on, `None` back to the manifest), kept in
    /// `pom.db`. Turning it always on starts the process now, as boot would;
    /// turning it on demand leaves a running process up, to be closed when
    /// the operator wants.
    pub(crate) async fn set_lifecycle(&self, on_demand: Option<bool>) -> Result<(), String> {
        if on_demand == Some(true) && ALWAYS_ON_PLUGINS.contains(&self.code.as_str()) {
            return Err("this plugin is always on and cannot load on demand".into());
        }
        let key = format!("{LIFECYCLE_SETTING_PREFIX}{}", self.code);
        if let Some(database) = &self.database {
            let saved = match on_demand {
                Some(true) => database.save_local_setting(&key, &"on_demand"),
                Some(false) => database.save_local_setting(&key, &"resident"),
                None => database.delete_local_setting(&key).map(|_| ()),
            };
            saved.map_err(|error| format!("the choice could not be saved: {error}"))?;
        }
        self.lifecycle_override.store(
            match on_demand {
                Some(true) => 1,
                Some(false) => 2,
                None => 0,
            },
            std::sync::atomic::Ordering::Release,
        );
        if !self.on_demand() {
            self.operator_stopped
                .store(false, std::sync::atomic::Ordering::Release);
        }
        if !self.on_demand() && self.status.read().await.active && self.host.lock().await.is_none()
        {
            self.start_installed_host().await?;
        }
        Ok(())
    }

    /// Whether the operator lets this plugin run without its sandbox here.
    fn sandbox_off(&self) -> bool {
        self.sandbox_off.load(std::sync::atomic::Ordering::Acquire)
    }

    /// Lets this plugin run without its sandbox on this machine, or puts it
    /// back in, kept in `pom.db`. A running process is restarted, and one that
    /// failed to start is tried again, so the choice applies at once.
    async fn set_sandbox_off(&self, off: bool) -> Result<(), String> {
        if off == self.sandbox_off() {
            return Ok(());
        }
        if let Some(database) = &self.database {
            let key = format!("{UNSANDBOXED_SETTING_PREFIX}{}", self.code);
            let saved = if off {
                database.save_local_setting(&key, &true)
            } else {
                database.delete_local_setting(&key).map(|_| ())
            };
            saved.map_err(|error| format!("the choice could not be saved: {error}"))?;
        }
        self.sandbox_off
            .store(off, std::sync::atomic::Ordering::Release);
        let was_running = {
            let _guard = self.update_lock.lock().await;
            let mut running = self.host.lock().await;
            match running.take() {
                Some(host) => {
                    if let Err(error) = host.stop().await {
                        *running = Some(host);
                        return Err(format!("the process could not be stopped: {error:#}"));
                    }
                    true
                }
                None => false,
            }
        };
        if was_running {
            self.start_installed_host().await
        } else {
            self.retry_failed_start().await
        }
    }

    /// Starts the plugin host and already hands it the node context, if any.
    fn plugin_database_path(&self) -> std::path::PathBuf {
        let database_path = self.database.as_ref().map(|database| database.path());
        plugin_database_path_for(&self.code, database_path)
    }

    async fn start_host(
        &self,
        path: &std::path::Path,
    ) -> anyhow::Result<crate::plugin_host::PluginHost> {
        let declared = self.installed_sandbox().await;
        self.start_host_in(path, declared).await
    }

    /// Starts the host of an artifact whose install state is not stored yet:
    /// `start_host` reads the sandbox from the stored state, which during an
    /// install still names the previous artifact (or none), so the new release
    /// must hand in its own.
    async fn start_host_in(
        &self,
        path: &std::path::Path,
        declared: Option<enterprise_protocol::PluginSandbox>,
    ) -> anyhow::Result<crate::plugin_host::PluginHost> {
        let database_path = self.plugin_database_path();
        let sandbox = match declared {
            Some(sandbox) if !sandbox_switched_off() && !self.sandbox_off() => {
                let context = self
                    .host_context
                    .read()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .clone()
                    .unwrap_or_default();
                // The model folders, and the folder the node hands an
                // inference service for its sessions (`session_dir`, under
                // the KV snapshots), are written by the plugin.
                let model_dirs = sandbox_context_dirs(&context);
                *self
                    .sandbox_dirs
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner) =
                    Some(context_folders(&context));
                sandbox_launch(
                    &self.code,
                    path,
                    &database_path,
                    &sandbox,
                    context["workspace_root"].as_str(),
                    &model_dirs,
                    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
                        .map(std::path::PathBuf::from)
                        .as_deref(),
                )?
            }
            _ => {
                *self
                    .sandbox_dirs
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
                None
            }
        };
        #[cfg(windows)]
        if let Some(launch) = sandbox.as_ref() {
            let policy = launch.policy.clone();
            let host = crate::plugin_host::host_executable()?;
            tokio::task::spawn_blocking(move || {
                crate::plugin_sandbox_windows::prepare(&policy, &host)
            })
            .await??;
        }
        let database_path = if sandbox.is_some() {
            database_path
        } else {
            unsandboxed_database(&self.code, &database_path)
        };
        let host = crate::plugin_host::PluginHost::start(
            &self.code,
            path,
            &database_path,
            sandbox.as_ref(),
        )
        .await?;
        self.configure_host(&host).await;
        self.flush_stale_confirms(&host).await;
        Ok(host)
    }

    /// The sandbox the artifact that runs declares: a development build
    /// replaces the release.
    async fn installed_sandbox(&self) -> Option<enterprise_protocol::PluginSandbox> {
        if let Some(development) = self
            .development_install
            .lock()
            .await
            .as_ref()
            .filter(|installed| installed.fingerprint == self.fingerprint)
        {
            return development.sandbox.clone();
        }
        if let Some(persisted) = self.persisted.lock().await.as_ref() {
            return persisted.sandbox.clone();
        }
        self.public_install
            .lock()
            .await
            .as_ref()
            .filter(|installed| installed.fingerprint == self.fingerprint)
            .and_then(|installed| installed.sandbox.clone())
    }

    /// Whether the installed artifact asks for the node's `/mcp`
    /// (`sandbox.mcp`), which the operator approved with its sandbox.
    async fn asks_for_mcp(&self) -> bool {
        self.installed_sandbox()
            .await
            .is_some_and(|sandbox| sandbox.mcp)
    }

    fn notify_tools_changed(&self) {
        if let Some(sender) = self.tools_changed.get() {
            let _ = sender.send(());
        }
    }

    /// The MCP tools the artifact that runs declares (see `installed_sandbox`).
    pub(crate) async fn installed_tools(&self) -> Option<enterprise_protocol::PluginTools> {
        if let Some(development) = self
            .development_install
            .lock()
            .await
            .as_ref()
            .filter(|installed| installed.fingerprint == self.fingerprint)
        {
            return development.tools.clone();
        }
        if let Some(persisted) = self.persisted.lock().await.as_ref() {
            return persisted.tools.clone();
        }
        self.public_install
            .lock()
            .await
            .as_ref()
            .filter(|installed| installed.fingerprint == self.fingerprint)
            .and_then(|installed| installed.tools.clone())
    }

    /// The engine routes the installed release declares in its manifest
    /// (`engine_routes`); `None` when it declares none.
    pub(crate) async fn installed_engine_routes(
        &self,
    ) -> Option<enterprise_protocol::EngineRoutes> {
        if let Some(development) = self
            .development_install
            .lock()
            .await
            .as_ref()
            .filter(|installed| installed.fingerprint == self.fingerprint)
        {
            return development.engine_routes.clone();
        }
        if let Some(persisted) = self.persisted.lock().await.as_ref() {
            return persisted.engine_routes.clone();
        }
        self.public_install
            .lock()
            .await
            .as_ref()
            .filter(|installed| installed.fingerprint == self.fingerprint)
            .and_then(|installed| installed.engine_routes.clone())
    }

    /// Confirmations that were open when the node last stopped
    /// (`Confirms::mark_stale_at_boot`) reach the plugin as
    /// `notification.answer {action: "expired", by: null}` when its host starts.
    async fn flush_stale_confirms(&self, host: &crate::plugin_host::PluginHost) {
        let Some(database) = &self.database else {
            return;
        };
        let key = format!("{STALE_CONFIRMS_PREFIX}{}", self.code);
        let stale: Vec<String> = database
            .local_setting_json(&key)
            .ok()
            .flatten()
            .and_then(|value| serde_json::from_str(&value).ok())
            .unwrap_or_default();
        let mut delivered = true;
        for notice_id in stale {
            let envelope = plugin_event_envelope(
                "notification.answer",
                &self.code,
                serde_json::json!({ "notice_id": notice_id, "action": "expired", "by": null }),
            );
            let request = serde_json::json!({ "operation": "host.event", "event": envelope });
            if let Err(error) = host.query(request).await {
                tracing::warn!(plugin_code = %self.code, %error, "expired confirmation not delivered; retried at the next host start");
                delivered = false;
            }
        }
        if delivered {
            let _ = database.delete_local_setting(&key);
        }
    }

    /// `host.configure`: the local OpenAI endpoint and model key, plus any
    /// MCP credential selected for this plugin. A plugin that does not know the operation
    /// answers with an error, and that is not a failure - it simply does not need
    /// it.
    async fn configure_host(&self, host: &crate::plugin_host::PluginHost) {
        let context = self
            .host_context
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        let Some(context) = context else {
            return;
        };
        let mut payload = plugin_host_context(context, &self.code);
        if let Some(object) = payload.as_object_mut() {
            object.insert("operation".into(), "host.configure".into());
            // The shared context names where the node's API is; the secret is this plugin's own.
            if let Some(base_url) = object.remove("host_api_base_url") {
                let mut host_api =
                    serde_json::json!({"base_url": base_url, "token": self.host_api_token});
                if let Some(socket) = object.remove("host_api_socket") {
                    host_api["socket_path"] = socket;
                }
                object.insert("host_api".into(), host_api);
            }
            let licensed_schema = self
                .persisted
                .lock()
                .await
                .as_ref()
                .and_then(|state| state.preferences_schema.clone());
            let schema = match licensed_schema {
                Some(schema) => Some(schema),
                None => self
                    .public_install
                    .lock()
                    .await
                    .as_ref()
                    .and_then(|state| state.preferences_schema.clone()),
            };
            if let Some(schema) = schema {
                object.insert(
                    "preferences".into(),
                    serde_json::to_value(self.preferences_for(&schema)).unwrap_or_default(),
                );
            }
        }
        if let Err(error) = host.query(payload).await {
            tracing::debug!(plugin_code = %self.code, %error, "plugin did not accept host.configure");
        }
    }

    #[cfg(test)]
    async fn stop_host_for_test(&self) {
        if let Some(host) = self.host.lock().await.take() {
            let _ = host.stop().await;
        }
    }

    /// Hands the context to the running host again, after the node changed it.
    async fn reconfigure_running_host(&self) {
        let host = self.host.lock().await.clone();
        let Some(host) = host else {
            return;
        };
        if self.sandbox_needs_restart() {
            // A host started before the node context (at boot) has a sandbox
            // without the model folders: it could not read a model to load.
            tracing::info!(plugin_code = %self.code, "the node's folders changed: restarting the plugin host so its sandbox grants them");
            if let Err(error) = self.restart_host().await {
                tracing::warn!(plugin_code = %self.code, %error, "the plugin host could not be restarted");
            }
            return;
        }
        self.configure_host(&host).await;
    }

    /// The running host's sandbox was started with other folders than the
    /// node context names now.
    fn sandbox_needs_restart(&self) -> bool {
        let launched = self
            .sandbox_dirs
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        let Some(launched) = launched else {
            return false;
        };
        let context = self
            .host_context
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
            .unwrap_or_default();
        launched != context_folders(&context)
    }

    async fn restart_host(&self) -> Result<(), String> {
        {
            let _guard = self.update_lock.lock().await;
            if let Some(host) = self.host.lock().await.take() {
                if let Err(error) = host.stop().await {
                    *self.host.lock().await = Some(host);
                    return Err(format!("the process could not be stopped: {error:#}"));
                }
            }
        }
        self.start_installed_host().await
    }

    fn setting_key(&self) -> String {
        format!("{PERSISTED_SETTING_PREFIX}{}", self.code)
    }

    fn preferences_key(&self) -> String {
        format!("{PREFERENCES_SETTING_PREFIX}{}", self.code)
    }

    fn public_install_key(&self) -> String {
        format!("{PUBLIC_INSTALL_SETTING_PREFIX}{}", self.code)
    }

    fn development_install_key(&self) -> String {
        format!("{DEVELOPMENT_INSTALL_SETTING_PREFIX}{}", self.code)
    }

    fn preferences_for(
        &self,
        schema: &enterprise_protocol::PluginPreferencesSchema,
    ) -> enterprise_protocol::PluginPreferences {
        let mut preferences = default_preferences(schema);
        if let Some(database) = &self.database {
            if let Ok(Some(json)) = database.local_setting_json(&self.preferences_key()) {
                if let Ok(saved) =
                    serde_json::from_str::<enterprise_protocol::PluginPreferences>(&json)
                {
                    if validate_preferences(schema, &saved).is_ok() {
                        preferences = merge_preferences(schema, saved);
                    }
                }
            }
        }
        preferences
    }

    pub(crate) async fn status(&self) -> PluginStatus {
        let mut status = self.status.read().await.clone();
        status.on_demand = self.on_demand();
        status.lifecycle_default = Some(
            if self.manifest_on_demand() {
                "on_demand"
            } else {
                "resident"
            }
            .to_owned(),
        );
        status.lifecycle_override = self.lifecycle_override().map(str::to_owned);
        status.running = self.host.lock().await.is_some();
        let public_install = self
            .public_install
            .lock()
            .await
            .clone()
            .filter(|installed| installed.fingerprint == self.fingerprint);
        let development_install = self
            .development_install
            .lock()
            .await
            .clone()
            .filter(|installed| installed.fingerprint == self.fingerprint);
        status.development_install = development_install.is_some();
        status.sandbox = self.installed_sandbox().await;
        status.engine_routes = self.installed_engine_routes().await;
        let level = self
            .host
            .lock()
            .await
            .as_ref()
            .and_then(crate::plugin_host::PluginHost::sandbox_level);
        status.sandbox_enforced = status.sandbox.is_some() && level.is_some();
        status.sandbox_level = level;
        status.sandbox_off = self.sandbox_off();
        status.github_repository = public_install
            .as_ref()
            .and_then(|installed| installed.repository_url.clone());
        if let Some(installed_version) = status
            .plugin_version
            .as_deref()
            .and_then(|version| semver::Version::parse(version).ok())
        {
            if status
                .available_update
                .as_ref()
                .and_then(|update| semver::Version::parse(&update.version).ok())
                .is_some_and(|version| version <= installed_version)
            {
                status.available_update = None;
            }
        }
        if let Some(persisted) = self.persisted.lock().await.as_ref() {
            if let Some(schema) = &persisted.preferences_schema {
                status.preferences_schema = Some(schema.clone());
                status.preferences = Some(self.preferences_for(schema));
            }
        } else if let Some(installed) = public_install.as_ref() {
            status.public_install = true;
            status.plugin_version = Some(installed.plugin_version.clone());
            status.features = installed.features.clone();
            status.installed_at = Some(installed.installed_at.clone());
            if let Some(schema) = &installed.preferences_schema {
                status.preferences_schema = Some(schema.clone());
                status.preferences = Some(self.preferences_for(schema));
            }
        }
        status
    }

    #[cfg(test)]
    pub(crate) async fn persisted_state(&self) -> Option<PersistedPluginState> {
        self.persisted.lock().await.clone()
    }

    #[cfg(test)]
    async fn persisted_with_semver(
        &self,
    ) -> Result<(PersistedPluginState, semver::Version), LicenseClientError> {
        let persisted = self.persisted.lock().await.clone().ok_or_else(|| {
            LicenseClientError::new(LicenseErrorCode::LeaseUnknown, "Local activation missing.")
        })?;
        let version = semver::Version::parse(&persisted.plugin_version)
            .map_err(|_| update_unavailable("installed plugin version is not valid SemVer"))?;
        Ok((persisted, version))
    }

    async fn save_preferences(
        &self,
        values: enterprise_protocol::PluginPreferences,
    ) -> Result<(), LicenseClientError> {
        if !self.status.read().await.active {
            return Err(LicenseClientError::new(
                LicenseErrorCode::FeatureNotEntitled,
                "Activate the plugin before editing its preferences.",
            ));
        }
        let licensed_schema = self
            .persisted
            .lock()
            .await
            .as_ref()
            .and_then(|persisted| persisted.preferences_schema.clone());
        let schema = match licensed_schema {
            Some(schema) => schema,
            None => self
                .public_install
                .lock()
                .await
                .as_ref()
                .and_then(|installed| installed.preferences_schema.clone())
                .ok_or_else(|| update_unavailable("this release declares no preferences"))?,
        };
        prepare_storage_directory(&schema, &values).map_err(|message| {
            LicenseClientError::new(LicenseErrorCode::UpdateUnavailable, message)
        })?;
        validate_preferences(&schema, &values).map_err(|message| {
            LicenseClientError::new(LicenseErrorCode::UpdateUnavailable, message)
        })?;
        let values = merge_preferences(&schema, values);
        if let Some(database) = &self.database {
            database
                .save_local_setting(&self.preferences_key(), &values)
                .map_err(|error| {
                    LicenseClientError::new(LicenseErrorCode::ServerError, error.to_string())
                })?;
        }
        self.reconfigure_running_host().await;
        self.send_host_event(plugin_event_envelope(
            "preferences.changed",
            &self.code,
            serde_json::json!({ "preferences": values }),
        ))
        .await;
        Ok(())
    }

    /// Delivers a `pom-plugin-events/v1` event to the plugin's native backend
    /// (`host.event` operation). A plugin that does not know the operation
    /// answers with an error, which is ignored as in `host.configure`.
    pub(crate) async fn send_host_event(&self, envelope: serde_json::Value) {
        let host = self.host.lock().await.clone();
        let Some(host) = host else {
            return;
        };
        let request = serde_json::json!({ "operation": "host.event", "event": envelope });
        if let Err(error) = host.query(request).await {
            tracing::debug!(plugin_code = %self.code, %error, "plugin did not accept host.event");
        }
    }

    /// Restores the persisted state (if any) and, if the plugin already had an
    /// installed binary and the license is still valid (online or within the
    /// offline grace), brings the process host back up. Runs once when the
    /// runtime is constructed.
    async fn restore(self: &Arc<Self>) {
        let Some(persisted) = self
            .database
            .as_ref()
            .and_then(|database| {
                database
                    .local_setting_json(&self.setting_key())
                    .ok()
                    .flatten()
            })
            .and_then(|json| serde_json::from_str::<PersistedPluginState>(&json).ok())
            .filter(|state| state.fingerprint == self.fingerprint)
        else {
            self.restore_public_install().await;
            if !self.status.read().await.active {
                self.restore_development_install().await;
            }
            return;
        };
        *self.persisted.lock().await = Some(persisted.clone());
        let restore_error = persisted.installation_error.clone().unwrap_or_else(|| {
            "The plugin has no installed binary. Reactivate it to repeat the installation.".into()
        });
        let Some(path) = persisted.plugin_path.clone().map(std::path::PathBuf::from) else {
            let mut status = self.status.write().await;
            status.state = LicenseState::Unavailable;
            status.licensed_plugins = persisted.licensed_plugins.clone();
            status.license_expires_at = persisted.license_expires_at.clone();
            status.installation_error = Some(restore_error);
            return;
        };
        if !path.is_file() || self.database.is_none() {
            let mut status = self.status.write().await;
            status.state = LicenseState::Unavailable;
            status.licensed_plugins = persisted.licensed_plugins.clone();
            status.license_expires_at = persisted.license_expires_at.clone();
            status.installation_error = Some(if path.is_file() {
                "The local POM database is not available to start the plugin host.".into()
            } else {
                "The installed plugin binary is missing. Reactivate it to download it again.".into()
            });
            return;
        }
        let this = self.clone();
        tokio::spawn(async move {
            let remote_state = this.service.status(&persisted, &this.fingerprint).await;
            let mut restored = persisted.clone();
            let allowed = match remote_state {
                Ok(remote) => {
                    let status = remote.payload;
                    let usage = plugin_usage_for_code(&this.code, &status.plugin_usage)
                        .map(|entry| (entry.activation_count, entry.max_activations));
                    let allowed = status.activation_id == persisted.activation_id
                        && status.lease_id == persisted.lease_id
                        && status
                            .licensed_plugins
                            .iter()
                            .any(|code| code == &this.code)
                        && matches!(status.state.as_str(), "active" | "grace");
                    if allowed {
                        restored.licensed_plugins = status.licensed_plugins;
                        restored.plugin_usage = status.plugin_usage;
                        restored.activation_candidates = status.activation_candidates;
                        restored.license_expires_at = status.license_expires_at;
                        restored.activation_count = usage.map(|(count, _)| count);
                        restored.max_activations = usage.map(|(_, maximum)| maximum);
                        restored.lease_expires_at = status.lease_expires_at;
                        if let Some(database) = &this.database {
                            let _ = database.save_local_setting(&this.setting_key(), &restored);
                        }
                    }
                    allowed
                }
                Err(_) => lease_allows_offline(&persisted),
            };
            if !allowed {
                {
                    let mut status = this.status.write().await;
                    status.active = false;
                    status.state = LicenseState::Expired;
                }
                this.restore_development_install().await;
                return;
            }
            *this.persisted.lock().await = Some(restored.clone());
            this.ensure_host_running(&restored).await;
            this.restore_ready(&restored).await;
        });
    }

    async fn restore_public_install(&self) {
        let _guard = self.update_lock.lock().await;
        if self.status.read().await.active {
            return;
        }
        let Some(installed) = self.public_install.lock().await.clone() else {
            return;
        };
        if installed.fingerprint != self.fingerprint || self.database.is_none() {
            return;
        }
        let path = std::path::Path::new(&installed.plugin_path);
        let Ok(bytes) = std::fs::read(path) else {
            tracing::warn!(plugin_code = %self.code, "installed public plugin binary is missing");
            if let Some(database) = &self.database {
                let _ = database.delete_local_setting(&self.public_install_key());
            }
            *self.public_install.lock().await = None;
            return;
        };
        let expected = installed
            .plugin_sha256
            .strip_prefix("sha256:")
            .unwrap_or(&installed.plugin_sha256);
        if bytes.len() as u64 != installed.size
            || !hex::encode(sha2::Sha256::digest(&bytes)).eq_ignore_ascii_case(expected)
        {
            tracing::error!(plugin_code = %self.code, "installed public plugin integrity does not match");
            if let Some(database) = &self.database {
                let _ = database.delete_local_setting(&self.public_install_key());
            }
            *self.public_install.lock().await = None;
            let _ = std::fs::remove_file(path);
            return;
        }
        // An on-demand plugin stays installed and active without a process until opened.
        let host = if self.on_demand() {
            Ok(None)
        } else {
            self.start_host(path).await.map(Some)
        };
        match host {
            Ok(host) => {
                *self.host.lock().await = host;
                let mut status = self.status.write().await;
                status.active = true;
                status.state = LicenseState::Active;
                status.public_install = true;
                status.features = installed.features;
                status.plugin_version = Some(installed.plugin_version);
                status.installed_at = Some(installed.installed_at);
                status.licensed_plugins.clear();
                status.lease_expires_at = None;
                status.license_expires_at = None;
                status.activation_count = None;
                status.max_activations = None;
                status.plugin_usage.clear();
                status.activation_candidates.clear();
                status.available_update = None;
                status.installation_error = None;
            }
            Err(error) => {
                tracing::warn!(plugin_code = %self.code, %error, "installed public plugin could not be started");
                let mut status = self.status.write().await;
                status.active = false;
                status.state = LicenseState::Unavailable;
                status.installation_error = Some(error.to_string());
            }
        }
    }

    async fn restore_development_install(&self) {
        let _guard = self.update_lock.lock().await;
        if self.status.read().await.active {
            return;
        }
        let Some(installed) = self.development_install.lock().await.clone() else {
            return;
        };
        if installed.fingerprint != self.fingerprint || self.database.is_none() {
            return;
        }
        let path = std::path::Path::new(&installed.plugin_path);
        let Ok(bytes) = std::fs::read(path) else {
            tracing::warn!(plugin_code = %self.code, "local development binary is missing");
            if let Some(database) = &self.database {
                let _ = database.delete_local_setting(&self.development_install_key());
            }
            *self.development_install.lock().await = None;
            return;
        };
        if bytes.len() as u64 != installed.size
            || !hex::encode(sha2::Sha256::digest(&bytes))
                .eq_ignore_ascii_case(&installed.plugin_sha256)
        {
            tracing::error!(plugin_code = %self.code, "local development plugin integrity does not match");
            if let Some(database) = &self.database {
                let _ = database.delete_local_setting(&self.development_install_key());
            }
            *self.development_install.lock().await = None;
            let _ = std::fs::remove_file(path);
            return;
        }
        let host = if self.on_demand() {
            Ok(None)
        } else {
            self.start_host(path).await.map(Some)
        };
        match host {
            Ok(host) => {
                *self.host.lock().await = host;
                let mut status = self.status.write().await;
                status.active = true;
                status.state = LicenseState::NeedsActivation;
                status.features.clear();
                status.plugin_version = None;
                status.installed_at = Some(installed.installed_at);
                status.development_install = true;
                status.installation_error = None;
            }
            Err(error) => {
                tracing::warn!(plugin_code = %self.code, %error, "local development plugin could not be started");
                let mut status = self.status.write().await;
                status.state = LicenseState::NeedsActivation;
                status.development_install = true;
                status.installation_error = Some(error.to_string());
            }
        }
    }

    async fn restore_ready(&self, persisted: &PersistedPluginState) {
        // On demand, "ready" means installed and licensed: the process starts when opened.
        let host_ready = self.host.lock().await.is_some() || self.stopped_by_choice();
        let development_install = self.development_install.lock().await.is_some();
        let mut status = self.status.write().await;
        status.active = host_ready;
        status.development_install = development_install;
        status.state = LicenseState::Active;
        status.features = persisted.features.clone();
        status.plugin_version = Some(persisted.plugin_version.clone());
        status.lease_expires_at = Some(persisted.lease_expires_at.clone());
        status.license_expires_at = persisted.license_expires_at.clone();
        status.activation_count = persisted.activation_count;
        status.max_activations = persisted.max_activations;
        status.licensed_plugins = persisted.licensed_plugins.clone();
        status.plugin_usage = persisted.plugin_usage.clone();
        status.activation_candidates = persisted.activation_candidates.clone();
        status.installed_at = persisted.installed_at.clone();
        status.update_checked_at = persisted.update_checked_at.clone();
        status.available_update = None;
        status.installation_error = if host_ready {
            None
        } else {
            persisted.installation_error.clone().or_else(|| {
                Some("The plugin host did not become ready. Check the error and try again.".into())
            })
        };
    }

    /// Full flow: validates the key for this plugin_code, installs the binary
    /// and starts the host. Single entry point used both in production and in
    /// this module's tests.
    async fn activate_and_install(&self, license_key: &str) -> Result<(), LicenseClientError> {
        let result = self.activate_and_install_inner(license_key).await;
        self.notify_tools_changed();
        result
    }

    async fn activate_and_install_inner(
        &self,
        license_key: &str,
    ) -> Result<(), LicenseClientError> {
        let _guard = self.update_lock.lock().await;
        self.activate(license_key).await?;
        let result = self.install_pending_activation().await;
        if let Err(error) = &result {
            self.record_installation_failure(error.to_string()).await;
        }
        result
    }

    async fn install_pending_activation(&self) -> Result<(), LicenseClientError> {
        let pending = self.pending.lock().await.clone().ok_or_else(|| {
            LicenseClientError::new(
                LicenseErrorCode::LeaseUnknown,
                "No activation waiting for the download.",
            )
        })?;
        let manifest = self
            .service
            .manifest(
                &self.code,
                &pending.response.lease_token,
                &pending.response.lease_id,
                &self.fingerprint.platform,
                &self.fingerprint.arch,
            )
            .await?;
        validate_manifest(&self.code, &pending.response, &manifest.manifest)?;
        let bytes = self.service.download(&manifest.download).await?;
        validate_download(&manifest.manifest, &bytes)?;
        let path = plugin_path(
            &self.code,
            &manifest.manifest.release_id,
            &self.fingerprint.platform,
            &self.fingerprint.arch,
        )?;
        install_plugin_atomically(&path, &bytes)?;
        let previous_development = self.development_install.lock().await.clone();
        let old_host = self.host.lock().await.take();
        if let Some(host) = old_host {
            if let Err(error) = host.stop().await {
                *self.host.lock().await = Some(host);
                let _ = std::fs::remove_file(&path);
                return Err(LicenseClientError::new(
                    LicenseErrorCode::ServerError,
                    format!("previous local host could not be stopped: {error}"),
                ));
            }
        }
        let previous_path =
            match previous_development.as_ref() {
                Some(previous) => Some(std::path::PathBuf::from(&previous.plugin_path)),
                None => self.persisted.lock().await.as_ref().and_then(|previous| {
                    previous.plugin_path.as_ref().map(std::path::PathBuf::from)
                }),
            };
        let host = match self
            .start_host_in(&path, manifest.manifest.sandbox.clone())
            .await
        {
            Ok(host) => host,
            Err(error) => {
                if let Some(previous_path) = previous_path.as_deref().filter(|path| path.is_file())
                {
                    if let Ok(host) = self.start_host(previous_path).await {
                        *self.host.lock().await = Some(host);
                    }
                }
                let _ = std::fs::remove_file(&path);
                return Err(LicenseClientError::new(
                    LicenseErrorCode::ServerError,
                    format!("{error:#}"),
                ));
            }
        };
        *self.host.lock().await = Some(host);
        let mut persisted = self.persisted.lock().await.clone().ok_or_else(|| {
            LicenseClientError::new(LicenseErrorCode::LeaseUnknown, "Local activation missing.")
        })?;
        persisted.installed_release_id = manifest.manifest.release_id;
        persisted.plugin_version = manifest.manifest.version.clone();
        persisted.plugin_sha256 = manifest.manifest.sha256.clone();
        persisted.plugin_path = Some(path.to_string_lossy().into_owned());
        persisted.preferences_schema = manifest.manifest.preferences.clone();
        persisted.sandbox = manifest.manifest.sandbox.clone();
        persisted.tools = manifest.manifest.tools.clone();
        persisted.engine_routes = manifest.manifest.engine_routes.clone();
        persisted.installation_error = None;
        persisted.last_success_at = Some(chrono::Utc::now().to_rfc3339());
        if let Some(database) = &self.database {
            if let Err(error) = database.save_local_setting(&self.setting_key(), &persisted) {
                if let Some(host) = self.host.lock().await.take() {
                    let _ = host.stop().await;
                }
                let _ = std::fs::remove_file(&path);
                return Err(LicenseClientError::new(
                    LicenseErrorCode::ServerError,
                    error.to_string(),
                ));
            }
            database
                .delete_local_setting(&self.development_install_key())
                .map_err(|error| {
                    LicenseClientError::new(LicenseErrorCode::ServerError, error.to_string())
                })?;
        }
        *self.development_install.lock().await = None;
        *self.persisted.lock().await = Some(persisted);
        if let Some(previous) =
            previous_development.filter(|previous| previous.plugin_path != path.to_string_lossy())
        {
            let _ = std::fs::remove_file(previous.plugin_path);
        }
        self.mark_plugin_ready(&manifest.manifest.version).await
    }

    async fn record_installation_failure(&self, error: String) {
        if let Some(host) = self.host.lock().await.take() {
            let _ = host.stop().await;
        }
        let mut persisted = self.persisted.lock().await;
        if let Some(state) = persisted.as_mut() {
            state.installation_error = Some(error.clone());
            if let Some(database) = &self.database {
                if let Err(save_error) = database.save_local_setting(&self.setting_key(), state) {
                    tracing::warn!(plugin_code = %self.code, error = %save_error, "plugin installation failure could not be persisted");
                }
            }
        }
        drop(persisted);

        let mut status = self.status.write().await;
        status.active = false;
        status.state = LicenseState::Active;
        status.features.clear();
        status.plugin_version = None;
        status.installed_at = None;
        status.available_update = None;
        status.installation_error = Some(error);
    }

    /// Only the license step (validate + activate + lease persistence), with no
    /// manifest, download or host - deliberately `pub(crate)` so that this
    /// module's tests can set up a "ready" plugin with `mark_plugin_ready`
    /// without depending on the real `pom-plugin-host` binary, exactly as the
    /// integration with that process is tested separately
    /// (`cargo test -p pom-plugin-host`, `-p enterprise-plugin-fixture`).
    pub(crate) async fn activate(&self, license_key: &str) -> Result<(), LicenseClientError> {
        if self.public_install.lock().await.is_some() {
            return Err(update_unavailable(
                "uninstall the public installation before activating a license for this plugin",
            ));
        }
        if license_key.trim().is_empty() {
            return Err(LicenseClientError::new(
                LicenseErrorCode::InvalidKey,
                "Enter a license key.",
            ));
        }
        let request_id = uuid::Uuid::new_v4().to_string();
        let idempotency_key = format!(
            "activate:{}:{}:{}",
            self.code,
            stable_digest(license_key),
            self.fingerprint.hash
        );
        let request = RequestEnvelope::new(
            request_id,
            idempotency_key,
            client_info(),
            ActivationPayload {
                license_key: license_key.to_owned(),
                plugin_code: self.code.clone(),
                fingerprint_scheme: self.fingerprint.scheme.clone(),
                fingerprint: self.fingerprint.hash.clone(),
                installation_id_hash: Some(self.fingerprint.installation_id_hash.clone()),
                node_id: self.fingerprint.node_id.clone(),
                cluster_id_hash: None,
                requested_features: Vec::new(),
            },
        );
        let response = self.service.activate(request).await?;
        self.service.verify_grant(&response.payload).await?;
        if response.payload.grant.body.is_empty()
            || response.payload.grant.signature.is_empty()
            || response.payload.plugin_manifest.plugin_abi
                != enterprise_protocol::PLUGIN_ABI_VERSION
        {
            return Err(LicenseClientError::new(
                LicenseErrorCode::ServerError,
                "The activation response does not contain a valid grant or ABI.",
            ));
        }

        let response = response.payload;
        let usage = plugin_usage_for_code(&self.code, &response.plugin_usage);
        let activation_count = usage.map(|entry| entry.activation_count);
        let max_activations = usage.map(|entry| entry.max_activations);
        let features = features_for_code(&self.code, &response.plugin_manifest.feature_set);
        if features.is_empty() {
            return Err(LicenseClientError::new(
                LicenseErrorCode::FeatureNotEntitled,
                "The installed release declares no feature for this plugin.",
            ));
        }
        *self.pending.lock().await = Some(PendingActivation {
            response: response.clone(),
            fingerprint: self.fingerprint.clone(),
        });
        let persisted = PersistedPluginState {
            license_id: response.license_id,
            activation_id: response.activation_id,
            activation_token: response.activation_token,
            lease_id: response.lease_id,
            lease_token: response.lease_token,
            fingerprint: self.fingerprint.clone(),
            signed_grant: response.grant,
            licensed_plugins: response.licensed_plugins.clone(),
            plugin_usage: response.plugin_usage.clone(),
            activation_candidates: response.activation_candidates.clone(),
            license_expires_at: response.license_expires_at.clone(),
            activation_count,
            max_activations,
            lease_expires_at: response.lease_expires_at,
            heartbeat_due_at: response.heartbeat_due_at,
            grace_seconds: response.grace_seconds,
            last_success_at: None,
            installed_at: None,
            update_checked_at: None,
            installed_release_id: response.plugin_release_id,
            plugin_version: response.plugin_manifest.version.clone(),
            features,
            plugin_sha256: response.plugin_manifest.sha256,
            plugin_path: None,
            preferences_schema: response.plugin_manifest.preferences.clone(),
            sandbox: response.plugin_manifest.sandbox.clone(),
            tools: response.plugin_manifest.tools.clone(),
            engine_routes: response.plugin_manifest.engine_routes.clone(),
            installation_error: None,
        };
        if let Some(database) = &self.database {
            database
                .save_local_setting(&self.setting_key(), &persisted)
                .map_err(|error| {
                    LicenseClientError::new(LicenseErrorCode::ServerError, error.to_string())
                })?;
        }
        *self.persisted.lock().await = Some(persisted);
        let mut status = self.status.write().await;
        status.active = false;
        status.state = LicenseState::Active;
        status.features = Vec::new();
        status.plugin_version = None;
        status.lease_expires_at = None;
        status.license_expires_at = response.license_expires_at;
        status.activation_count = activation_count;
        status.max_activations = max_activations;
        status.licensed_plugins = response.licensed_plugins;
        status.plugin_usage = response.plugin_usage;
        status.activation_candidates = response.activation_candidates;
        status.installed_at = None;
        status.update_checked_at = None;
        status.available_update = None;
        status.installation_error = None;
        Ok(())
    }

    async fn deactivate(&self) -> Result<(), LicenseClientError> {
        let result = self.deactivate_inner().await;
        if result.is_ok() {
            self.forget_sandbox().await;
        }
        self.notify_tools_changed();
        result
    }

    /// Windows: takes back what the plugin's AppContainer was given and
    /// deletes its profile, once the plugin is uninstalled. The home and its
    /// data stay, as on every system; a reinstall grants them again.
    async fn forget_sandbox(&self) {
        #[cfg(windows)]
        {
            let database = self.plugin_database_path();
            let Some(data_dir) = database.parent().map(std::path::Path::to_path_buf) else {
                return;
            };
            let record = sandbox_grants_record(&data_dir, &self.code);
            if !record.exists() {
                return;
            }
            let home = data_dir.join(&self.code).to_string_lossy().into_owned();
            let name = enterprise_protocol::app_container_name(&self.code, &home);
            let code = self.code.clone();
            let removed =
                tokio::task::spawn_blocking(move || pom_appcontainer::remove(&name, &record)).await;
            match removed {
                Ok(Ok(())) => tracing::info!(plugin_code = %code, "plugin sandbox removed"),
                Ok(Err(error)) => {
                    tracing::warn!(plugin_code = %code, %error, "plugin sandbox not fully removed")
                }
                Err(error) => {
                    tracing::warn!(plugin_code = %code, %error, "plugin sandbox removal cancelled")
                }
            }
        }
    }

    async fn deactivate_inner(&self) -> Result<(), LicenseClientError> {
        let public_install = self.public_install.lock().await.clone();
        let development_install = self.development_install.lock().await.clone();
        let status_snapshot = self.status.read().await.clone();
        let licensed_install = status_snapshot
            .licensed_plugins
            .iter()
            .any(|code| code == &self.code)
            && matches!(
                status_snapshot.state,
                LicenseState::Active | LicenseState::Degraded
            );
        if development_install.is_some() && public_install.is_none() && !licensed_install {
            let _guard = self.update_lock.lock().await;
            let installed = self.development_install.lock().await.clone();
            if let Some(host) = self.host.lock().await.take() {
                if let Err(error) = host.stop().await {
                    *self.host.lock().await = Some(host);
                    return Err(LicenseClientError::new(
                        LicenseErrorCode::ServerError,
                        format!("local plugin could not be stopped: {error}"),
                    ));
                }
            }
            if let Some(database) = &self.database {
                database
                    .delete_local_setting(&self.development_install_key())
                    .map_err(|error| {
                        LicenseClientError::new(LicenseErrorCode::ServerError, error.to_string())
                    })?;
            }
            *self.development_install.lock().await = None;
            *self.status.write().await = PluginStatus::inactive(&self.code);
            if let Some(installed) = installed {
                let _ = std::fs::remove_file(installed.plugin_path);
            }
            return Ok(());
        }
        if public_install.is_some() {
            let _guard = self.update_lock.lock().await;
            let Some(installed) = self.public_install.lock().await.clone() else {
                return Ok(());
            };
            if let Some(host) = self.host.lock().await.take() {
                if let Err(error) = host.stop().await {
                    *self.host.lock().await = Some(host);
                    return Err(LicenseClientError::new(
                        LicenseErrorCode::ServerError,
                        format!("public plugin could not be stopped: {error}"),
                    ));
                }
            }
            if let Some(database) = &self.database {
                if let Err(error) = database
                    .delete_local_setting(&self.public_install_key())
                    .and_then(|_| database.delete_local_setting(&self.development_install_key()))
                {
                    if std::path::Path::new(&installed.plugin_path).is_file() {
                        match self
                            .start_host(std::path::Path::new(&installed.plugin_path))
                            .await
                        {
                            Ok(host) => *self.host.lock().await = Some(host),
                            Err(restart_error) => {
                                tracing::error!(plugin_code = %self.code, error = %restart_error, "public plugin host could not restart after uninstall state persistence failed")
                            }
                        }
                    }
                    return Err(LicenseClientError::new(
                        LicenseErrorCode::ServerError,
                        error.to_string(),
                    ));
                }
            }
            *self.public_install.lock().await = None;
            *self.development_install.lock().await = None;
            *self.status.write().await = PluginStatus::inactive(&self.code);
            if let Err(error) = std::fs::remove_file(&installed.plugin_path) {
                if error.kind() != std::io::ErrorKind::NotFound {
                    tracing::warn!(plugin_code = %self.code, %error, "public plugin binary could not be removed after uninstall");
                }
            }
            return Ok(());
        }
        let persisted = self.persisted.lock().await.clone().ok_or_else(|| {
            LicenseClientError::new(LicenseErrorCode::LeaseUnknown, "No active license.")
        })?;
        if let Err(error) = self
            .service
            .deactivate(
                &persisted.activation_id,
                &persisted.activation_token,
                &self.fingerprint,
            )
            .await
        {
            // A server that does not know the activation (replaced, or with its
            // database rebuilt) has no slot to free; refusing here would leave the
            // plugin stuck to a license no server recognizes.
            if error.code() != LicenseErrorCode::LeaseUnknown {
                return Err(error);
            }
            tracing::warn!(plugin_code = %self.code, activation_id = %persisted.activation_id, "license server does not know this activation; removing it locally");
        }
        if let Some(host) = self.host.lock().await.take() {
            let _ = host.stop().await;
        }
        if let Some(database) = &self.database {
            database
                .delete_local_setting(&self.setting_key())
                .and_then(|_| database.delete_local_setting(&self.development_install_key()))
                .map_err(|error| {
                    LicenseClientError::new(LicenseErrorCode::ServerError, error.to_string())
                })?;
        }
        *self.pending.lock().await = None;
        *self.persisted.lock().await = None;
        *self.development_install.lock().await = None;
        *self.status.write().await = PluginStatus::inactive(&self.code);
        if let Some(installed) = development_install {
            let _ = std::fs::remove_file(installed.plugin_path);
        }
        Ok(())
    }

    /// Restarts the plugin host when the license is active but the host is not
    /// running (for example, after a temporary revocation stopped it and a
    /// subsequent heartbeat restored the license). Only marks the plugin ready
    /// after the handshake; failures keep `active` false and publish
    /// `installation_error`.
    /// Used both in the boot restore (`restore`) and in the heartbeat's
    /// self-heal (`heartbeat`) - same logic, in a single place.
    async fn clear_installation_failure(&self) {
        let mut persisted = self.persisted.lock().await;
        if let Some(state) = persisted.as_mut() {
            state.installation_error = None;
            if let Some(database) = &self.database {
                if let Err(error) = database.save_local_setting(&self.setting_key(), state) {
                    tracing::warn!(plugin_code = %self.code, %error, "plugin installation-ready state could not be persisted");
                }
            }
        }
        drop(persisted);
        let mut status = self.status.write().await;
        status.active = true;
        status.installation_error = None;
    }

    async fn ensure_host_running(&self, persisted: &PersistedPluginState) {
        // On demand, or a resident plugin the operator stopped, neither boot nor
        // heartbeat starts the process: only `open_on_demand` does.
        if self.stopped_by_choice() || self.host.lock().await.is_some() {
            return;
        }
        let Some(path) = persisted.plugin_path.clone().map(std::path::PathBuf::from) else {
            return;
        };
        if !path.is_file() {
            self.record_installation_failure(
                "The installed plugin binary is missing. Reactivate it to download it again."
                    .into(),
            )
            .await;
            return;
        }
        if self.database.is_none() {
            self.record_installation_failure(
                "The local POM database is not available to start the plugin host.".into(),
            )
            .await;
            return;
        }
        match self.start_host(&path).await {
            Ok(host) => {
                *self.host.lock().await = Some(host);
                self.clear_installation_failure().await;
                tracing::info!(plugin_code = %self.code, "plugin host restarted after the license became active again");
            }
            Err(error) => {
                tracing::warn!(plugin_code = %self.code, error = %error, "plugin host could not be restarted after the license became active again");
                self.record_installation_failure(error.to_string()).await;
            }
        }
    }

    pub(crate) async fn ingest_audit_event(&self, event: crate::reqlog::AuditEvent) -> bool {
        let Some(host) = self.host.lock().await.clone() else {
            tracing::warn!(
                plugin_code = %self.code,
                "audit event dropped: the plugin host is not running (license inactive or waiting for restore)"
            );
            return false;
        };
        let event = match event {
            crate::reqlog::AuditEvent::Begin(request) => {
                serde_json::json!({"type": "begin", "request": request})
            }
            crate::reqlog::AuditEvent::Complete { id, completion } => {
                serde_json::json!({"type": "complete", "id": id, "completion": completion})
            }
        };
        // The plugin answers late when it is busy, and an answer that comes after the host's timeout is lost. Both
        // events are idempotent in the plugin (`begin` upserts the row, `complete` updates it), so sending again is
        // safe; a completion lost for good leaves the request `incomplete` forever.
        for (attempt, pause) in AUDIT_RETRY_PAUSES.iter().enumerate() {
            match host.ingest(event.clone()).await {
                Ok(()) => return true,
                Err(error) => {
                    tracing::warn!(
                        plugin_code = %self.code,
                        attempt = attempt + 1,
                        error = %error,
                        "audit event did not enter the plugin; trying again"
                    );
                    tokio::time::sleep(*pause).await;
                }
            }
        }
        match host.ingest(event).await {
            Ok(()) => true,
            Err(error) => {
                tracing::warn!(plugin_code = %self.code, error = %error, "audit event did not enter the plugin");
                false
            }
        }
    }

    /// Hands the plugin one event of its own kind (`{"type": ...}`). The
    /// caller decides how loudly to report a refusal: a stream of events
    /// would otherwise log one warning per event.
    pub(crate) async fn ingest_event(&self, event: serde_json::Value) -> Result<(), String> {
        if !self.status().await.active {
            return Err("plugin inactive on this node".into());
        }
        let Some(host) = self.host.lock().await.clone() else {
            return Err("plugin host is not running".into());
        };
        host.ingest(event).await.map_err(|error| error.to_string())
    }

    pub(crate) async fn query_audit(
        &self,
        operation: &str,
        query: serde_json::Value,
    ) -> Option<serde_json::Value> {
        self.query_audit_with_timeout(operation, query, None).await
    }

    /// [`Self::query_audit`] with an explicit IPC timeout (`None`: the host's
    /// default).
    pub(crate) async fn query_audit_with_timeout(
        &self,
        operation: &str,
        query: serde_json::Value,
        timeout: Option<std::time::Duration>,
    ) -> Option<serde_json::Value> {
        self.query_or_reason(operation, query, timeout).await.ok()
    }

    /// The plugin's answer, or why there is none: it is not running here, or
    /// its own refusal.
    async fn query_or_reason(
        &self,
        operation: &str,
        query: serde_json::Value,
        timeout: Option<std::time::Duration>,
    ) -> Result<serde_json::Value, String> {
        const INACTIVE: &str = "the plugin is not active on this machine";
        if !self.status().await.active {
            return Err(INACTIVE.into());
        }
        let host = self.host.lock().await.clone().ok_or(INACTIVE)?;
        let mut payload = query;
        if let Some(object) = payload.as_object_mut() {
            object.insert(
                "operation".into(),
                serde_json::Value::String(operation.into()),
            );
        }
        let result = match timeout {
            Some(timeout) => host.query_with_timeout(payload, timeout).await,
            None => host.query(payload).await,
        };
        match result {
            Ok(result) => Ok(result),
            Err(error) => {
                tracing::warn!(plugin_code = %self.code, error = %error, "plugin query failed");
                Err(error.to_string())
            }
        }
    }

    /// Like `query_audit`, for an operation a plugin is free not to implement:
    /// a refusal is expected and stays out of the warning log.
    pub(crate) async fn query_optional(
        &self,
        operation: &str,
        query: serde_json::Value,
    ) -> Option<serde_json::Value> {
        if !self.status().await.active {
            return None;
        }
        let host = self.host.lock().await.clone()?;
        let mut payload = query;
        if let Some(object) = payload.as_object_mut() {
            object.insert(
                "operation".into(),
                serde_json::Value::String(operation.into()),
            );
        }
        match host.query(payload).await {
            Ok(result) => Some(result),
            Err(error) => {
                tracing::debug!(plugin_code = %self.code, operation, %error, "plugin did not answer the optional operation");
                None
            }
        }
    }

    /// The plugin's UI manifest, requested from the host (`ui.manifest`) and
    /// validated. `None` when inactive, without a host, without UI or with an
    /// invalid manifest.
    pub(crate) async fn ui_manifest(&self) -> Option<crate::plugin_ui::PluginUiManifest> {
        // On-demand plugin with its process stopped: the menu uses the saved manifest.
        if self.stopped_by_choice() && self.host.lock().await.is_none() {
            let raw = self.ui_manifest_raw.lock().await.clone()?;
            return crate::plugin_ui::PluginUiManifest::parse(&self.code, raw).ok();
        }
        // A query that times out (the plugin is busy) must not hide an installed plugin's menu: the last valid
        // manifest, kept in memory and in the database, stands in until the next answer.
        let Some(value) = self.query_audit("ui.manifest", serde_json::json!({})).await else {
            let raw = self.ui_manifest_raw.lock().await.clone()?;
            return crate::plugin_ui::PluginUiManifest::parse(&self.code, raw).ok();
        };
        match crate::plugin_ui::PluginUiManifest::parse(&self.code, value.clone()) {
            Ok(manifest) => {
                self.remember_ui_manifest(value, manifest.lifecycle.is_on_demand())
                    .await;
                Some(manifest)
            }
            Err(error) => {
                tracing::warn!(plugin_code = %self.code, %error, "plugin UI manifest refused");
                None
            }
        }
    }

    /// Stores the newly validated manifest (in memory and in the database) only when it
    /// changed, because the menu requests it on every query.
    async fn remember_ui_manifest(&self, raw: serde_json::Value, on_demand: bool) {
        self.on_demand
            .store(on_demand, std::sync::atomic::Ordering::Release);
        let mut cached = self.ui_manifest_raw.lock().await;
        if cached.as_ref() == Some(&raw) {
            return;
        }
        if let Some(database) = &self.database {
            let key = format!("{UI_MANIFEST_SETTING_PREFIX}{}", self.code);
            if let Err(error) = database.save_local_setting(&key, &raw) {
                tracing::warn!(plugin_code = %self.code, %error, "UI manifest could not be saved");
            }
        }
        *cached = Some(raw);
        // A new manifest may name other catalogs or another icon.
        self.shell_assets_kept
            .store(false, std::sync::atomic::Ordering::Release);
    }

    fn shell_asset_key(&self, path: &str) -> String {
        format!("{UI_ASSET_SETTING_PREFIX}{}:{path}", self.code)
    }

    /// The kept copy of a shell asset (`{content_type, base64}`, as `ui.asset`
    /// answers), for when the host cannot answer: an on-demand plugin whose
    /// process is stopped still has its menu, so its labels and icon must load.
    pub(crate) fn shell_asset(&self, path: &str) -> Option<serde_json::Value> {
        let text = self
            .database
            .as_ref()?
            .local_setting_json(&self.shell_asset_key(path))
            .ok()
            .flatten()?;
        serde_json::from_str(&text).ok()
    }

    /// Keeps the host's answer for a shell asset, when it differs.
    pub(crate) fn keep_shell_asset(&self, path: &str, reply: &serde_json::Value) {
        let Some(database) = &self.database else {
            return;
        };
        if self.shell_asset(path).as_ref() == Some(reply) {
            return;
        }
        if let Err(error) = database.save_local_setting(&self.shell_asset_key(path), reply) {
            tracing::warn!(plugin_code = %self.code, %path, %error, "plugin UI asset could not be kept");
        }
    }

    /// Copies every shell asset of `manifest` from the running host, once per
    /// manifest, so they are there the next time the process is stopped.
    async fn keep_shell_assets(&self, manifest: &crate::plugin_ui::PluginUiManifest) {
        if self.host.lock().await.is_none()
            || self
                .shell_assets_kept
                .swap(true, std::sync::atomic::Ordering::AcqRel)
        {
            return;
        }
        for path in manifest.shell_assets() {
            let Some(reply) = self
                .query_audit("ui.asset", serde_json::json!({ "path": path }))
                .await
            else {
                // Asked again with the next manifest read.
                self.shell_assets_kept
                    .store(false, std::sync::atomic::Ordering::Release);
                continue;
            };
            if crate::plugin_ui::decode_asset(&reply).is_ok() {
                self.keep_shell_asset(&path, &reply);
            }
        }
    }

    /// Starts the process of an installed and active plugin that is down: an
    /// on-demand one, or a resident one the operator stopped. A resident plugin
    /// already running is left as it is. Does not touch the license: only the host.
    pub(crate) async fn open_on_demand(&self) -> Result<(), String> {
        self.operator_stopped
            .store(false, std::sync::atomic::Ordering::Release);
        self.start_installed_host().await
    }

    /// Starts the installed plugin's process when it is not running.
    async fn start_installed_host(&self) -> Result<(), String> {
        if !self.status.read().await.active {
            return Err("the plugin is not active on this node".into());
        }
        let _guard = self.update_lock.lock().await;
        if self.host.lock().await.is_some() {
            return Ok(());
        }
        let path = self
            .installed_plugin_path()
            .await
            .ok_or("the plugin has no installed binary")?;
        let host = self
            .start_host(&path)
            .await
            .map_err(|error| format!("{error:#}"))?;
        *self.host.lock().await = Some(host);
        self.clear_installation_failure().await;
        Ok(())
    }

    /// The card's "Try again" after `installation_error`: starts what is
    /// already installed, or finishes an activation whose install failed. The
    /// license is not asked for again.
    async fn retry_failed_start(&self) -> Result<(), String> {
        {
            let status = self.status.read().await;
            if status.active || status.installation_error.is_none() {
                return Ok(());
            }
        }
        let persisted = self.persisted.lock().await.clone();
        if let Some(persisted) = persisted {
            let _guard = self.update_lock.lock().await;
            if persisted.plugin_path.is_some() {
                self.ensure_host_running(&persisted).await;
                if self.host.lock().await.is_some() {
                    let started = self.persisted.lock().await.clone().unwrap_or(persisted);
                    self.restore_ready(&started).await;
                }
            } else if self.pending.lock().await.is_some() {
                if let Err(error) = self.install_pending_activation().await {
                    self.record_installation_failure(error.to_string()).await;
                }
            }
        } else if self.public_install.lock().await.is_some() {
            self.restore_public_install().await;
        } else {
            self.restore_development_install().await;
        }
        self.notify_tools_changed();
        let status = self.status.read().await;
        if status.active {
            return Ok(());
        }
        Err(status
            .installation_error
            .clone()
            .unwrap_or_else(|| "the plugin did not start".into()))
    }

    /// Stops the plugin's process. The plugin stays installed and active, and
    /// comes back with `open_on_demand`. A resident plugin may be stopped too:
    /// it stays down until opened again or until POM starts again (always on
    /// is how it loads with POM, not a lock); only `ALWAYS_ON_PLUGINS` refuse.
    pub(crate) async fn close_on_demand(&self) -> Result<(), String> {
        if ALWAYS_ON_PLUGINS.contains(&self.code.as_str()) {
            return Err("this plugin is always on and cannot be stopped".into());
        }
        let _guard = self.update_lock.lock().await;
        if !self.on_demand() {
            self.operator_stopped
                .store(true, std::sync::atomic::Ordering::Release);
        }
        if let Some(host) = self.host.lock().await.take() {
            if let Err(error) = host.stop().await {
                *self.host.lock().await = Some(host);
                self.operator_stopped
                    .store(false, std::sync::atomic::Ordering::Release);
                return Err(format!("the process could not be stopped: {error:#}"));
            }
        }
        Ok(())
    }

    /// Path of the binary of the current installation, in the order boot restore
    /// picks it: license, then public installation, then local.
    async fn installed_plugin_path(&self) -> Option<std::path::PathBuf> {
        if let Some(path) = self
            .persisted
            .lock()
            .await
            .as_ref()
            .and_then(|persisted| persisted.plugin_path.clone())
        {
            return Some(path.into());
        }
        if let Some(installed) = self.public_install.lock().await.as_ref() {
            return Some(installed.plugin_path.clone().into());
        }
        self.development_install
            .lock()
            .await
            .as_ref()
            .map(|installed| installed.plugin_path.clone().into())
    }

    pub(crate) async fn mark_plugin_ready(
        &self,
        plugin_version: &str,
    ) -> Result<(), LicenseClientError> {
        let pending = self.pending.lock().await.take().ok_or_else(|| {
            LicenseClientError::new(
                LicenseErrorCode::LeaseUnknown,
                "No activation waiting for the host.",
            )
        })?;
        if pending.fingerprint != self.fingerprint {
            return Err(LicenseClientError::new(
                LicenseErrorCode::FingerprintMismatch,
                "The activation does not belong to this installation.",
            ));
        }
        let features = features_for_code(&self.code, &pending.response.plugin_manifest.feature_set);
        if features.is_empty() {
            return Err(LicenseClientError::new(
                LicenseErrorCode::FeatureNotEntitled,
                "The installed release declares no feature for this plugin.",
            ));
        }
        let installed_at = chrono::Utc::now().to_rfc3339();
        let mut persisted_guard = self.persisted.lock().await;
        let mut persisted = persisted_guard.clone().ok_or_else(|| {
            LicenseClientError::new(LicenseErrorCode::LeaseUnknown, "Local activation missing.")
        })?;
        persisted.installed_at = Some(installed_at.clone());
        if let Some(database) = &self.database {
            database
                .save_local_setting(&self.setting_key(), &persisted)
                .map_err(|error| {
                    LicenseClientError::new(LicenseErrorCode::ServerError, error.to_string())
                })?;
        }
        *persisted_guard = Some(persisted);
        drop(persisted_guard);
        let mut status = self.status.write().await;
        status.active = true;
        status.state = LicenseState::Active;
        status.features = features;
        status.plugin_version = Some(plugin_version.to_owned());
        status.lease_expires_at = Some(pending.response.lease_expires_at);
        status.installed_at = Some(installed_at);
        status.installation_error = None;
        status.available_update = None;
        Ok(())
    }

    #[cfg(test)]
    async fn mark_heartbeat_failure(&self, within_grace: bool) {
        let mut status = self.status.write().await;
        if !status.active {
            return;
        }
        status.state = if within_grace {
            LicenseState::Degraded
        } else {
            status.active = false;
            status.available_update = None;
            LicenseState::Expired
        };
    }

    pub(crate) async fn heartbeat(&self, nonce: &str) -> Result<(), LicenseClientError> {
        let result = self.heartbeat_inner(nonce).await;
        if result.is_err() {
            // A refused lease can stop the host.
            self.notify_tools_changed();
        }
        result
    }

    async fn heartbeat_inner(&self, nonce: &str) -> Result<(), LicenseClientError> {
        let persisted = self.persisted.lock().await.clone().ok_or_else(|| {
            LicenseClientError::new(LicenseErrorCode::LeaseUnknown, "No local lease.")
        })?;
        let request = RequestEnvelope::new(
            uuid::Uuid::new_v4().to_string(),
            format!("heartbeat:{}:{nonce}", persisted.lease_id),
            client_info(),
            HeartbeatPayload {
                activation_id: persisted.activation_id,
                lease_id: persisted.lease_id,
                fingerprint_scheme: self.fingerprint.scheme.clone(),
                fingerprint: self.fingerprint.hash.clone(),
                node_id: self.fingerprint.node_id.clone(),
                nonce: nonce.to_owned(),
                client_time: chrono::Utc::now().to_rfc3339(),
            },
        );
        match self
            .service
            .heartbeat(request, &persisted.lease_token)
            .await
        {
            Ok(response) => {
                let HeartbeatResponse {
                    lease_token,
                    licensed_plugins,
                    license_expires_at,
                    plugin_usage,
                    activation_candidates,
                    lease_expires_at,
                    heartbeat_due_at,
                    grace_seconds,
                    plugin_release_id,
                    release_changed,
                    available_release_id,
                    grant,
                    ..
                } = response.payload;
                let usage = plugin_usage_for_code(&self.code, &plugin_usage);
                let activation_count = usage.map(|entry| entry.activation_count);
                let max_activations = usage.map(|entry| entry.max_activations);
                // The heartbeat brings no manifest, so the features stay those of
                // the installed release. What it brings is the list of plugins the
                // license still grants: if this one left the list, the plugin
                // loses its features right away.
                let features = if licensed_plugins.iter().any(|code| *code == self.code) {
                    persisted.features.clone()
                } else {
                    Vec::new()
                };
                let mut persisted = self.persisted.lock().await;
                let mut updated_persisted = None;
                if let Some(state) = persisted.as_mut() {
                    state.lease_token = lease_token;
                    state.lease_expires_at = lease_expires_at.clone();
                    state.license_expires_at = license_expires_at.clone();
                    state.activation_count = activation_count;
                    state.max_activations = max_activations;
                    state.licensed_plugins = licensed_plugins.clone();
                    state.plugin_usage = plugin_usage.clone();
                    state.activation_candidates = activation_candidates.clone();
                    state.heartbeat_due_at = heartbeat_due_at;
                    state.grace_seconds = grace_seconds;
                    // `installed_release_id` is NOT written here: the heartbeat neither
                    // downloads nor verifies anything, and `detect_update` compares the
                    // manifest against exactly this field - writing it here corrupted
                    // that very comparison (see the comment on the field in
                    // `PersistedPluginState`). The heartbeat's `plugin_release_id`/
                    // `release_changed`/`available_release_id` are still consumed, but
                    // only to feed `status.available_update` (below), never this
                    // baseline.
                    state.signed_grant = grant;
                    state.features = features.clone();
                    state.last_success_at = Some(chrono::Utc::now().to_rfc3339());
                    if let Some(database) = &self.database {
                        let _ = database.save_local_setting(&self.setting_key(), state);
                    }
                    updated_persisted = Some(state.clone());
                }
                drop(persisted);
                if release_changed {
                    tracing::info!(
                        plugin_code = %self.code,
                        plugin_release_id = %plugin_release_id,
                        available_release_id = ?available_release_id,
                        "heartbeat indicated a plugin release change"
                    );
                }
                let host_running = self.host.lock().await.is_some();
                #[cfg(test)]
                let host_running = host_running
                    || self
                        .mock_host_ready
                        .load(std::sync::atomic::Ordering::Relaxed);
                let mut status = self.status.write().await;
                let license_was_active = status.state == LicenseState::Active;
                // On demand, installed and licensed is enough; the process starts when opened.
                status.active = host_running || self.stopped_by_choice();
                status.state = LicenseState::Active;
                status.features = features;
                status.lease_expires_at = Some(lease_expires_at);
                status.license_expires_at = license_expires_at;
                status.activation_count = activation_count;
                status.max_activations = max_activations;
                status.licensed_plugins = licensed_plugins;
                status.plugin_usage = plugin_usage;
                status.activation_candidates = activation_candidates;
                drop(status);
                if !license_was_active {
                    tracing::info!(
                        plugin_code = %self.code,
                        "plugin license became active again after a successful heartbeat"
                    );
                }
                if let Some(persisted) = updated_persisted {
                    self.ensure_host_running(&persisted).await;
                }
                // The heartbeat signaled a new release; re-query the manifest (via
                // `detect_update`, now with the comparison baseline intact) to
                // publish `status.available_update` with the real version and
                // changelog, without waiting for the next manual click on "Update".
                // This also covers the periodic heartbeat supervisor
                // (`spawn_heartbeat_supervisor`), which never called
                // `detect_update` on its own.
                if release_changed {
                    if let Err(error) = self.detect_update().await {
                        tracing::warn!(
                            plugin_code = %self.code,
                            error = %error,
                            "update detection after the heartbeat failed"
                        );
                    }
                }
                Ok(())
            }
            Err(error) => {
                let mut status = self.status.write().await;
                let stop_host = matches!(
                    error.code,
                    LicenseErrorCode::Revoked
                        | LicenseErrorCode::Suspended
                        | LicenseErrorCode::Expired
                );
                match error.code {
                    LicenseErrorCode::Revoked | LicenseErrorCode::Suspended => {
                        status.active = false;
                        status.state = LicenseState::Revoked;
                    }
                    LicenseErrorCode::Expired => {
                        status.active = false;
                        status.state = LicenseState::Expired;
                    }
                    _ if status.active => {
                        status.state = LicenseState::Degraded;
                    }
                    _ => {}
                }
                if !status.active {
                    status.available_update = None;
                }
                drop(status);
                if stop_host {
                    if let Some(host) = self.host.lock().await.take() {
                        let _ = host.stop().await;
                    }
                }
                Err(error)
            }
        }
    }

    fn spawn_heartbeat_supervisor(self: &Arc<Self>) {
        let runtime = self.clone();
        tokio::spawn(async move {
            loop {
                let delay = runtime.heartbeat_delay().await;
                tokio::time::sleep(delay).await;
                if runtime.persisted.lock().await.is_none() {
                    continue;
                }
                if let Err(error) = runtime.heartbeat(&uuid::Uuid::new_v4().to_string()).await {
                    tracing::warn!(plugin_code = %runtime.code, error = %error, "plugin heartbeat failed");
                } else if let Err(error) = runtime.detect_update().await {
                    tracing::warn!(plugin_code = %runtime.code, error = %error, "plugin update detection failed");
                }
            }
        });
    }

    async fn heartbeat_delay(&self) -> std::time::Duration {
        let persisted = self.persisted.lock().await.clone();
        let Some(persisted) = persisted else {
            return std::time::Duration::from_secs(300);
        };
        let Some(due_at) = chrono::DateTime::parse_from_rfc3339(&persisted.heartbeat_due_at).ok()
        else {
            return std::time::Duration::from_secs(24 * 60 * 60);
        };
        let seconds = (due_at.with_timezone(&chrono::Utc) - chrono::Utc::now()).num_seconds();
        std::time::Duration::from_secs(seconds.max(30) as u64)
    }

    /// Re-queries `/v1/licenses/status` to publish an updated
    /// `license_expires_at` - the validity of the LICENSE, distinct from the
    /// technical `lease_expires_at` the heartbeat already renews. Called only by
    /// the manual click on "Update" (`PluginManager::refresh`), not by the
    /// periodic supervisor: the heartbeat already covers the recurring health
    /// check, and this is an extra call to the same endpoint `restore()` uses at
    /// startup. A failure here never brings down the calling `refresh` - it is
    /// enrichment, not proof of validity.
    async fn refresh_license_status(&self) -> Result<(), LicenseClientError> {
        let persisted = self.persisted.lock().await.clone().ok_or_else(|| {
            LicenseClientError::new(LicenseErrorCode::LeaseUnknown, "No local lease.")
        })?;
        let response = self.service.status(&persisted, &self.fingerprint).await?;
        let mut status = self.status.write().await;
        status.license_expires_at = response.payload.license_expires_at;
        Ok(())
    }

    /// This plugin's OWN version update check - not shared with other plugins or
    /// with `pom_core`. It only publishes the notice in the status; download,
    /// swap and host restart are reserved for the operator's explicit
    /// confirmation in `apply_update`.
    pub(crate) async fn detect_update(&self) -> Result<(), LicenseClientError> {
        let _guard = self.update_lock.lock().await;
        if !self.status().await.active {
            return Ok(());
        }
        let persisted = self.persisted.lock().await.clone().ok_or_else(|| {
            LicenseClientError::new(
                LicenseErrorCode::LeaseUnknown,
                "local lease missing to check the plugin update",
            )
        })?;
        let manifest = self
            .service
            .manifest(
                &self.code,
                &persisted.lease_token,
                &persisted.lease_id,
                &self.fingerprint.platform,
                &self.fingerprint.arch,
            )
            .await?;
        validate_manifest_for_runtime(&self.code, &manifest.manifest)?;
        let available =
            (manifest.manifest.release_id != persisted.installed_release_id).then(|| {
                PluginUpdateInfo {
                    release_id: manifest.manifest.release_id.clone(),
                    version: manifest.manifest.version.clone(),
                    changelog: manifest.manifest.changelog.clone(),
                }
            });
        let update_checked_at = chrono::Utc::now().to_rfc3339();
        let mut persisted_guard = self.persisted.lock().await;
        let has_persisted = if let Some(state) = persisted_guard.as_mut() {
            state.update_checked_at = Some(update_checked_at.clone());
            if let Some(database) = &self.database {
                database
                    .save_local_setting(&self.setting_key(), state)
                    .map_err(|error| {
                        LicenseClientError::new(LicenseErrorCode::ServerError, error.to_string())
                    })?;
            }
            true
        } else {
            false
        };
        drop(persisted_guard);
        if !has_persisted {
            return Err(LicenseClientError::new(
                LicenseErrorCode::LeaseUnknown,
                "local lease missing while saving the update check",
            ));
        }
        let mut status = self.status.write().await;
        if status.active {
            if let Some(update) = &available {
                tracing::info!(
                    plugin_code = %self.code,
                    release_id = %update.release_id,
                    version = %update.version,
                    "new plugin release found"
                );
            }
            status.update_checked_at = Some(update_checked_at);
            status.available_update = available;
        }
        Ok(())
    }

    /// Downloads, installs and restarts the host only with the release the
    /// operator confirmed on the Plugins screen. Re-queries the manifest so as
    /// not to reuse metadata from an old detection.
    pub(crate) async fn apply_update(
        &self,
        requested_release_id: &str,
    ) -> Result<(), LicenseClientError> {
        let result = self.apply_update_inner(requested_release_id).await;
        self.notify_tools_changed();
        result
    }

    async fn apply_update_inner(
        &self,
        requested_release_id: &str,
    ) -> Result<(), LicenseClientError> {
        let _guard = self.update_lock.lock().await;
        let status = self.status().await;
        if !status.active {
            return Err(LicenseClientError::new(
                LicenseErrorCode::FeatureNotEntitled,
                "this plugin must be active to be updated",
            ));
        }
        let requested_release_id = requested_release_id.trim();
        let Some(available) = status.available_update.as_ref() else {
            return Err(update_unavailable("no update of this plugin is available"));
        };
        if available.release_id != requested_release_id {
            return Err(update_unavailable(
                "the confirmed update is no longer the available update",
            ));
        }
        let persisted = self.persisted.lock().await.clone().ok_or_else(|| {
            LicenseClientError::new(
                LicenseErrorCode::LeaseUnknown,
                "local lease missing to update the plugin",
            )
        })?;
        let manifest = self
            .service
            .manifest(
                &self.code,
                &persisted.lease_token,
                &persisted.lease_id,
                &self.fingerprint.platform,
                &self.fingerprint.arch,
            )
            .await?;
        if manifest.manifest.release_id != requested_release_id {
            return Err(update_unavailable(
                "the confirmed update is no longer a new available release",
            ));
        }
        validate_manifest_for_runtime(&self.code, &manifest.manifest)?;
        let bytes = self.service.download(&manifest.download).await?;
        validate_download(&manifest.manifest, &bytes)?;
        let path = plugin_path(
            &self.code,
            &manifest.manifest.release_id,
            &self.fingerprint.platform,
            &self.fingerprint.arch,
        )?;
        install_plugin_atomically(&path, &bytes)?;
        if let Some(host) = self.host.lock().await.take() {
            let _ = host.stop().await;
        }
        let host = self
            .start_host_in(&path, manifest.manifest.sandbox.clone())
            .await
            .map_err(|error| {
                LicenseClientError::new(LicenseErrorCode::ServerError, error.to_string())
            })?;
        *self.host.lock().await = Some(host);
        let mut persisted = persisted;
        persisted.installation_error = None;
        persisted.installed_release_id = manifest.manifest.release_id.clone();
        persisted.plugin_version = manifest.manifest.version.clone();
        persisted.plugin_sha256 = manifest.manifest.sha256.clone();
        persisted.plugin_path = Some(path.to_string_lossy().into_owned());
        persisted.preferences_schema = manifest.manifest.preferences.clone();
        persisted.sandbox = manifest.manifest.sandbox.clone();
        persisted.tools = manifest.manifest.tools.clone();
        persisted.engine_routes = manifest.manifest.engine_routes.clone();
        persisted.installed_at = Some(chrono::Utc::now().to_rfc3339());
        persisted.last_success_at = Some(chrono::Utc::now().to_rfc3339());
        if let Some(database) = &self.database {
            database
                .save_local_setting(&self.setting_key(), &persisted)
                .map_err(|error| {
                    LicenseClientError::new(LicenseErrorCode::ServerError, error.to_string())
                })?;
        }
        *self.persisted.lock().await = Some(persisted.clone());
        let mut status = self.status.write().await;
        status.plugin_version = Some(manifest.manifest.version);
        status.installed_at = persisted.installed_at.clone();
        status.available_update = None;
        status.installation_error = None;
        drop(status);
        self.reconfigure_running_host().await;
        Ok(())
    }

    async fn install_public_github_release(
        &self,
        repository: &crate::plugin_github::GithubRepository,
        downloaded: crate::plugin_github::DownloadedRelease,
    ) -> Result<(), LicenseClientError> {
        let result = self
            .install_public_github_release_inner(repository, downloaded)
            .await;
        self.notify_tools_changed();
        result
    }

    async fn install_public_github_release_inner(
        &self,
        repository: &crate::plugin_github::GithubRepository,
        downloaded: crate::plugin_github::DownloadedRelease,
    ) -> Result<(), LicenseClientError> {
        let _guard = self.update_lock.lock().await;
        if self.persisted.lock().await.is_some() {
            return Err(update_unavailable(
                "this plugin code is already installed through the license mechanism",
            ));
        }
        let manifest = downloaded.manifest;
        if manifest.plugin_code != self.code {
            return Err(update_unavailable("manifest belongs to another plugin"));
        }
        if let Some(preferences) = &manifest.preferences {
            crate::plugin_github::validate_preferences_schema(preferences)
                .map_err(|error| LicenseClientError::new(LicenseErrorCode::ServerError, error))?;
        }
        crate::plugin_github::validate_integrity(&manifest, &downloaded.bytes, None)
            .map_err(|error| LicenseClientError::new(LicenseErrorCode::UpdateUnavailable, error))?;
        let digest = manifest
            .sha256
            .strip_prefix("sha256:")
            .unwrap_or(&manifest.sha256);
        let installed_id = format!("github-{}-{digest}", manifest.release_id);
        let path = plugin_path(
            &self.code,
            &installed_id,
            &self.fingerprint.platform,
            &self.fingerprint.arch,
        )?;
        let already_installed = std::fs::read(&path).ok().is_some_and(|bytes| {
            crate::plugin_github::validate_integrity(&manifest, &bytes, None).is_ok()
        });
        if !already_installed {
            if path.exists() {
                std::fs::remove_file(&path).map_err(io_error)?;
            }
            install_plugin_atomically(&path, &downloaded.bytes)?;
        }
        let previous = self.public_install.lock().await.clone();
        let previous_development = self.development_install.lock().await.clone();
        let old_path = previous
            .as_ref()
            .filter(|previous| previous.fingerprint == self.fingerprint)
            .map(|previous| std::path::PathBuf::from(&previous.plugin_path))
            .or_else(|| {
                previous_development
                    .as_ref()
                    .filter(|previous| previous.fingerprint == self.fingerprint)
                    .map(|previous| std::path::PathBuf::from(&previous.plugin_path))
            });
        let installed = PublicPluginInstallState {
            fingerprint: self.fingerprint.clone(),
            repository_id: Some(repository.id.clone()),
            repository_url: Some(repository.repository_url.clone()),
            installed_release_id: installed_id,
            plugin_version: manifest.version.clone(),
            features: features_for_code(&self.code, &manifest.feature_set),
            plugin_sha256: manifest.sha256.clone(),
            size: manifest.size,
            plugin_path: path.to_string_lossy().into_owned(),
            preferences_schema: manifest.preferences.clone(),
            sandbox: manifest.sandbox.clone(),
            tools: manifest.tools.clone(),
            engine_routes: manifest.engine_routes.clone(),
            installed_at: chrono::Utc::now().to_rfc3339(),
        };
        if let Some(old_host) = self.host.lock().await.take() {
            if let Err(error) = old_host.stop().await {
                *self.host.lock().await = Some(old_host);
                return Err(LicenseClientError::new(
                    LicenseErrorCode::ServerError,
                    format!("the previous plugin host could not be stopped: {error}"),
                ));
            }
        }
        let host = match self.start_host_in(&path, installed.sandbox.clone()).await {
            Ok(host) => host,
            Err(error) => {
                if let Some(old_path) = old_path.as_deref().filter(|path| path.is_file()) {
                    match self.start_host(old_path).await {
                        Ok(host) => *self.host.lock().await = Some(host),
                        Err(restart_error) => {
                            tracing::error!(plugin_code = %self.code, error = %restart_error, "previous public plugin host could not be restored after selected release failed to start")
                        }
                    }
                }
                return Err(LicenseClientError::new(
                    LicenseErrorCode::ServerError,
                    error.to_string(),
                ));
            }
        };
        if let Some(database) = &self.database {
            if let Err(error) = database.save_local_setting(&self.public_install_key(), &installed)
            {
                let _ = host.stop().await;
                if let Some(old_path) = old_path.as_deref().filter(|path| path.is_file()) {
                    match self.start_host(old_path).await {
                        Ok(host) => *self.host.lock().await = Some(host),
                        Err(restart_error) => {
                            tracing::error!(plugin_code = %self.code, error = %restart_error, "previous public plugin host could not be restored after selected release state failed to persist")
                        }
                    }
                }
                return Err(LicenseClientError::new(
                    LicenseErrorCode::ServerError,
                    error.to_string(),
                ));
            }
            database
                .delete_local_setting(&self.development_install_key())
                .map_err(|error| {
                    LicenseClientError::new(LicenseErrorCode::ServerError, error.to_string())
                })?;
        }
        *self.host.lock().await = Some(host);
        *self.development_install.lock().await = None;
        *self.public_install.lock().await = Some(installed.clone());
        let mut status = self.status.write().await;
        status.active = true;
        status.state = LicenseState::Active;
        status.public_install = true;
        status.development_install = false;
        status.features = installed.features.clone();
        status.plugin_version = Some(installed.plugin_version.clone());
        status.lease_expires_at = None;
        status.license_expires_at = None;
        status.activation_count = None;
        status.max_activations = None;
        status.licensed_plugins.clear();
        status.plugin_usage.clear();
        status.activation_candidates.clear();
        status.installed_at = Some(installed.installed_at);
        status.available_update = None;
        status.installation_error = None;
        if let Some(old_path) = old_path.filter(|path| {
            path.as_path() != std::path::Path::new(&installed.plugin_path)
                && path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name.starts_with("dev-"))
        }) {
            let _ = std::fs::remove_file(old_path);
        }
        Ok(())
    }

    /// Installs a development artifact without changing license or GitHub
    /// entitlement. In a local-only install the host is active, but its
    /// feature list stays empty and the license state remains
    /// `NeedsActivation`.
    async fn install_development_artifact(
        &self,
        bytes: &[u8],
        sandbox: Option<enterprise_protocol::PluginSandbox>,
        tools: Option<enterprise_protocol::PluginTools>,
        engine_routes: Option<enterprise_protocol::EngineRoutes>,
    ) -> Result<String, LicenseClientError> {
        let result = self
            .install_development_artifact_inner(bytes, sandbox, tools, engine_routes)
            .await;
        self.notify_tools_changed();
        result
    }

    async fn install_development_artifact_inner(
        &self,
        bytes: &[u8],
        sandbox: Option<enterprise_protocol::PluginSandbox>,
        tools: Option<enterprise_protocol::PluginTools>,
        engine_routes: Option<enterprise_protocol::EngineRoutes>,
    ) -> Result<String, LicenseClientError> {
        let _guard = self.update_lock.lock().await;
        if bytes.is_empty() || bytes.len() as u64 > 512 * 1024 * 1024 {
            return Err(update_unavailable("invalid development plugin"));
        }

        let mut licensed = self.persisted.lock().await.clone();
        let mut public = self.public_install.lock().await.clone();
        let previous_development = self.development_install.lock().await.clone();
        let digest = hex::encode(sha2::Sha256::digest(bytes));
        let release_id = format!(
            "dev-{}-{}",
            chrono::Utc::now().timestamp_millis(),
            &digest[..16]
        );
        let path = plugin_path(
            &self.code,
            &release_id,
            &self.fingerprint.platform,
            &self.fingerprint.arch,
        )?;
        install_plugin_atomically(&path, bytes)?;
        let installed_at = chrono::Utc::now().to_rfc3339();
        let old_path = licensed
            .as_ref()
            .and_then(|state| state.plugin_path.as_ref())
            .map(std::path::PathBuf::from)
            .or_else(|| {
                public
                    .as_ref()
                    .map(|state| state.plugin_path.clone().into())
            })
            .or_else(|| {
                previous_development
                    .as_ref()
                    .map(|state| state.plugin_path.clone().into())
            });
        let old_host = self.host.lock().await.take();
        if let Some(host) = old_host {
            if let Err(error) = host.stop().await {
                *self.host.lock().await = Some(host);
                let _ = std::fs::remove_file(&path);
                return Err(LicenseClientError::new(
                    LicenseErrorCode::ServerError,
                    format!("the previous plugin host could not be stopped: {error}"),
                ));
            }
        }
        let host = match self.start_host_in(&path, sandbox.clone()).await {
            Ok(host) => host,
            Err(error) => {
                if let Some(old_path) = old_path.as_deref().filter(|path| path.is_file()) {
                    match self.start_host(old_path).await {
                        Ok(host) => *self.host.lock().await = Some(host),
                        Err(restart_error) => {
                            tracing::error!(plugin_code = %self.code, error = %restart_error, "previous plugin host could not be restored after development rebuild failed")
                        }
                    }
                }
                let _ = std::fs::remove_file(&path);
                return Err(LicenseClientError::new(
                    LicenseErrorCode::ServerError,
                    error.to_string(),
                ));
            }
        };

        if let Some(state) = licensed.as_mut() {
            state.plugin_path = Some(path.to_string_lossy().into_owned());
            state.plugin_sha256 = format!("sha256:{digest}");
            state.installed_at = Some(installed_at.clone());
        }
        if let Some(state) = public.as_mut() {
            state.plugin_path = path.to_string_lossy().into_owned();
            state.plugin_sha256 = format!("sha256:{digest}");
            state.size = bytes.len() as u64;
            state.installed_at = installed_at.clone();
        }
        let development = DevelopmentPluginInstallState {
            fingerprint: self.fingerprint.clone(),
            plugin_sha256: digest,
            size: bytes.len() as u64,
            plugin_path: path.to_string_lossy().into_owned(),
            installed_at: installed_at.clone(),
            sandbox,
            tools,
            engine_routes,
        };

        let save_result = if let Some(database) = &self.database {
            let result = if let Some(state) = &licensed {
                database.save_local_setting(&self.setting_key(), state)
            } else {
                Ok(())
            };
            result
                .and_then(|()| {
                    if let Some(state) = &public {
                        database.save_local_setting(&self.public_install_key(), state)
                    } else {
                        Ok(())
                    }
                })
                .and_then(|()| {
                    database.save_local_setting(&self.development_install_key(), &development)
                })
        } else {
            Ok(())
        };
        if let Err(error) = save_result {
            let _ = host.stop().await;
            if let Some(old_path) = old_path.as_deref().filter(|path| path.is_file()) {
                match self.start_host(old_path).await {
                    Ok(host) => *self.host.lock().await = Some(host),
                    Err(restart_error) => {
                        tracing::error!(plugin_code = %self.code, error = %restart_error, "previous plugin host could not be restored after development state persistence failed")
                    }
                }
            }
            let _ = std::fs::remove_file(&path);
            return Err(LicenseClientError::new(
                LicenseErrorCode::ServerError,
                error.to_string(),
            ));
        }

        *self.host.lock().await = Some(host);
        *self.development_install.lock().await = Some(development);
        if let Some(state) = licensed {
            *self.persisted.lock().await = Some(state);
        }
        if let Some(state) = public {
            *self.public_install.lock().await = Some(state.clone());
            self.status.write().await.installed_at = Some(state.installed_at);
        } else {
            self.status.write().await.installed_at = Some(installed_at.clone());
        }
        let has_license_or_github_install =
            self.persisted.lock().await.is_some() || self.public_install.lock().await.is_some();
        {
            let mut status = self.status.write().await;
            status.active = true;
            status.development_install = true;
            if !has_license_or_github_install {
                status.state = LicenseState::NeedsActivation;
                status.features.clear();
                status.public_install = false;
                status.licensed_plugins.clear();
                status.lease_expires_at = None;
                status.activation_count = None;
                status.max_activations = None;
            } else if !matches!(status.state, LicenseState::Active | LicenseState::Degraded) {
                status.features.clear();
            }
            status.installation_error = None;
        }
        if let Some(old_path) = old_path.filter(|old_path| {
            old_path.as_path() != path.as_path()
                && old_path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name.starts_with("dev-"))
        }) {
            let _ = std::fs::remove_file(old_path);
        }
        Ok(installed_at)
    }
}

/// Dynamic collection of [`PluginRuntime`], one per granted or restored
/// `plugin_code`. It is the only entry point of the rest of the backend into the
/// plugin licensing system - `crate::backend::gateway::GatewayState` keeps an
/// `Arc<PluginManager>`.
pub(crate) struct PluginManager {
    fingerprint: Fingerprint,
    service: Arc<dyn LicenseService>,
    database: Option<Arc<crate::db::PomDb>>,
    runtimes: Arc<StdRwLock<HashMap<String, Arc<PluginRuntime>>>>,
    host_context: HostContext,
    github_client: crate::plugin_github::GithubReleaseClient,
    github_repositories: StdRwLock<HashMap<String, crate::plugin_github::GithubRepository>>,
    github_repositories_lock: Mutex<()>,
    events: Arc<PluginEventHub>,
    tools_changed: tokio::sync::broadcast::Sender<()>,
    /// Plugin notices that carry confirmation buttons and await an answer.
    confirms: Arc<Confirms>,
}

/// The open confirmation notices, and what closing one needs: the event
/// queue, the runtimes (resolved by code at delivery) and the local store
/// that keeps the open ids per plugin across a node restart.
struct Confirms {
    pending: StdMutex<HashMap<String, PendingConfirm>>,
    events: Arc<PluginEventHub>,
    runtimes: Arc<StdRwLock<HashMap<String, Arc<PluginRuntime>>>>,
    database: Option<Arc<crate::db::PomDb>>,
    /// The answer that closed each recent confirmation (`{action, actions?,
    /// text?, by}`), for whoever waits on it in this process (`pom.ask_user`).
    answers: StdMutex<HashMap<String, serde_json::Value>>,
    answered: tokio::sync::Notify,
}

/// The origin of the node's own questions (`pom.ask_user`), in the place of a plugin code.
pub(crate) const CORE_NOTICE_ORIGIN: &str = "pom";

/// Local setting with the confirmation ids a plugin has open, kept so a node
/// restart can tell the plugin they expired.
const OPEN_CONFIRMS_PREFIX: &str = "plugin_open_confirms:";
/// Ids that were open when the node last stopped; the plugin gets them as
/// `expired` when its host next starts.
const STALE_CONFIRMS_PREFIX: &str = "plugin_stale_confirms:";
/// How long a closed confirmation is kept, so a late answer is `409`; after
/// it the entry is dropped and a late answer is `404`.
const CLOSED_CONFIRM_GRACE: std::time::Duration = std::time::Duration::from_secs(600);

impl Confirms {
    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, PendingConfirm>> {
        self.pending
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Writes the plugin's open ids to the local store (none: the key goes).
    /// The node's own questions are not kept: nobody waits on them after a restart.
    fn persist(&self, plugin: &str) {
        let Some(database) = &self.database else {
            return;
        };
        if plugin == CORE_NOTICE_ORIGIN {
            return;
        }
        // The lock is held across computing and writing, so an older snapshot
        // can never be written after a newer one.
        let pending = self.lock();
        let open: Vec<String> = pending
            .iter()
            .filter(|(_, pending)| pending.plugin == plugin && !pending.closed)
            .map(|(id, _)| id.clone())
            .collect();
        let key = format!("{OPEN_CONFIRMS_PREFIX}{plugin}");
        let result = if open.is_empty() {
            database.delete_local_setting(&key).map(|_| ())
        } else {
            database.save_local_setting(&key, &open)
        };
        if let Err(error) = result {
            tracing::warn!(plugin_code = %plugin, %error, "could not save open confirmations");
        }
        drop(pending);
    }

    /// At node start: every id still recorded as open was open when the node
    /// stopped. They move to the stale list the runtime flushes as `expired`.
    fn mark_stale_at_boot(database: &crate::db::PomDb) {
        let keys = database
            .local_setting_keys_with_prefix(OPEN_CONFIRMS_PREFIX)
            .unwrap_or_default();
        for key in keys {
            let plugin = &key[OPEN_CONFIRMS_PREFIX.len()..];
            let read = |key: &str| -> Vec<String> {
                database
                    .local_setting_json(key)
                    .ok()
                    .flatten()
                    .and_then(|value| serde_json::from_str(&value).ok())
                    .unwrap_or_default()
            };
            let stale_key = format!("{STALE_CONFIRMS_PREFIX}{plugin}");
            let mut stale = read(&stale_key);
            stale.extend(read(&key));
            // The open key goes only once the stale list is safely written.
            match database.save_local_setting(&stale_key, &stale) {
                Ok(()) => {
                    let _ = database.delete_local_setting(&key);
                }
                Err(error) => {
                    tracing::warn!(plugin_code = %plugin, %error, "could not mark open confirmations stale");
                }
            }
        }
    }

    /// Closes a pending confirmation once and delivers `notification.answer`
    /// to the plugin's native backend (its runtime resolved now) and screens.
    async fn close(
        self: &Arc<Self>,
        notice_id: &str,
        action: &str,
        by: serde_json::Value,
        reply: Option<&NoticeReply>,
    ) -> Result<(), NoticeAnswerError> {
        let plugin = {
            let mut pending = self.lock();
            let entry = pending
                .get_mut(notice_id)
                .ok_or(NoticeAnswerError::NotFound)?;
            if entry.closed {
                return Err(NoticeAnswerError::Closed);
            }
            entry.closed = true;
            entry.plugin.clone()
        };
        self.persist(&plugin);
        let confirms = self.clone();
        let id = notice_id.to_owned();
        tokio::spawn(async move {
            tokio::time::sleep(CLOSED_CONFIRM_GRACE).await;
            confirms.lock().remove(&id);
            confirms
                .answers
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .remove(&id);
        });
        // `actions` (more than one choice) and `text` (a free answer) are
        // added only when given, so a plugin reading `action` sees no change.
        let mut answer = serde_json::json!({ "notice_id": notice_id, "action": action, "by": by });
        if let Some(reply) = reply {
            if reply.actions.len() > 1 {
                answer["actions"] = serde_json::json!(reply.actions);
            }
            if let Some(text) = &reply.text {
                answer["text"] = serde_json::json!(text);
            }
        }
        self.answers
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(notice_id.to_owned(), answer.clone());
        self.answered.notify_waiters();
        let envelope = plugin_event_envelope("notification.answer", &plugin, answer);
        self.events.push(envelope.clone());
        let runtime = self
            .runtimes
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(&plugin)
            .cloned();
        if let Some(runtime) = runtime {
            runtime.send_host_event(envelope).await;
        }
        Ok(())
    }
}

/// A button on a plugin notice (`notify.actions`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct NoticeAction {
    pub id: String,
    pub label: String,
    /// The option the asker recommends; the interface marks it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub recommended: bool,
}

/// A plugin notice with buttons the operator has not answered yet.
#[derive(Debug, Clone)]
struct PendingConfirm {
    plugin: String,
    actions: Vec<String>,
    closed: bool,
    /// More than one option may be chosen (`pom.ask_user`'s `multiple`).
    multiple: bool,
    /// A free text answer is taken (`pom.ask_user`'s `allow_text`).
    text: bool,
}

/// An answer beyond one button: several options, a free text, or both.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct NoticeReply {
    pub actions: Vec<String>,
    pub text: Option<String>,
}

/// What `pom.ask_user` asks: a question with 0 to 6 options.
#[derive(Debug, Clone)]
pub(crate) struct CoreQuestion {
    pub question: String,
    pub details: Option<String>,
    pub options: Vec<String>,
    /// Index into `options` of the recommended one.
    pub recommended: Option<usize>,
    pub multiple: bool,
    pub allow_text: bool,
    pub expires_in_s: u64,
}

/// The most options `pom.ask_user` offers (a plugin's notice keeps 3).
pub(crate) const MAX_QUESTION_OPTIONS: usize = 10;
/// The longest `pom.ask_user` question: a model writes a sentence or two, the
/// bell folds it and its details open on a click.
pub(crate) const MAX_QUESTION_BYTES: usize = 1000;
/// The longest `pom.ask_user` option: a model describes each choice in a
/// sentence; the bell and the Chat wrap it (a plugin's actions keep 40).
pub(crate) const MAX_QUESTION_OPTION_CHARS: usize = 300;
/// The longest free text answer.
const MAX_ANSWER_TEXT_CHARS: usize = 4000;

/// What is wrong with a `pom.ask_user` question, in words the model can fix.
pub(crate) fn question_problem(question: &CoreQuestion) -> Option<String> {
    let title = question.question.trim();
    if title.is_empty() {
        return Some("the question is empty".into());
    }
    if title.len() > MAX_QUESTION_BYTES {
        return Some(format!(
            "the question has {} bytes, at most {MAX_QUESTION_BYTES}: put the rest in details",
            title.len()
        ));
    }
    if question
        .details
        .as_ref()
        .is_some_and(|details| details.len() > MAX_NOTICE_BODY_BYTES)
    {
        return Some(format!("details are at most {MAX_NOTICE_BODY_BYTES} bytes"));
    }
    if question.options.len() > MAX_QUESTION_OPTIONS {
        return Some(format!(
            "{} options, at most {MAX_QUESTION_OPTIONS}",
            question.options.len()
        ));
    }
    if question.options.is_empty() && !question.allow_text {
        return Some("no options: give options or allow_text true".into());
    }
    if let Some((number, _)) = question.options.iter().enumerate().find(|(_, label)| {
        label.trim().is_empty() || label.chars().count() > MAX_QUESTION_OPTION_CHARS
    }) {
        return Some(format!(
            "option {} is empty or longer than {MAX_QUESTION_OPTION_CHARS} characters",
            number + 1
        ));
    }
    if question
        .recommended
        .is_some_and(|index| index >= question.options.len())
    {
        return Some(format!(
            "recommended must be the number of an option (1 to {})",
            question.options.len()
        ));
    }
    if !(1..=MAX_CONFIRM_EXPIRY_S).contains(&question.expires_in_s) {
        return Some(format!("expires_in_s is 60 to {MAX_CONFIRM_EXPIRY_S}"));
    }
    None
}

/// How long a confirmation waits when the plugin names no expiry.
pub(crate) const DEFAULT_CONFIRM_EXPIRY_S: u64 = 900;
/// The longest expiry a plugin may ask for (a day).
const MAX_CONFIRM_EXPIRY_S: u64 = 86_400;
const MAX_NOTICE_ACTIONS: usize = 3;
const MAX_ACTION_LABEL_CHARS: usize = 40;

/// `^[a-z][a-z0-9_]{0,31}$`; `expired` is reserved for the node.
fn valid_action_id(value: &str) -> bool {
    value.len() <= 32
        && value
            .bytes()
            .next()
            .is_some_and(|byte| byte.is_ascii_lowercase())
        && value
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
        && value != "expired"
}

/// Why answering a confirmation failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NoticeAnswerError {
    /// No notice with buttons by that id was ever raised here.
    NotFound,
    /// Answered already, or expired.
    Closed,
    /// Not one of the notice's buttons, several for a single choice, or a
    /// text the notice does not take.
    InvalidAction,
}

/// The largest `payload` of a plugin-to-plugin message.
pub(crate) const MAX_PLUGIN_MESSAGE_BYTES: usize = 64 * 1024;
const MAX_NOTICE_TITLE_BYTES: usize = 200;
const MAX_NOTICE_BODY_BYTES: usize = 4000;

/// Why a plugin message or notice was not delivered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PluginMessageError {
    Invalid,
    TooLarge,
    NotInstalled,
    NotRunning,
}

/// A message `type`: what the receiving plugin dispatches on.
fn valid_message_type(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 64
        && value
            .bytes()
            .next()
            .is_some_and(|byte| byte.is_ascii_alphanumeric())
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
}

/// How many `pom-plugin-events/v1` events the node keeps for the interface to
/// read through `GET /api/ui/plugins/events`.
const PLUGIN_EVENT_BACKLOG: usize = 100;

/// Short queue of node events for the plugins. Each published event goes to the
/// native backend of every running host (`host.event`) and stays here, with a
/// sequence number, for the interface to relay to the screens.
#[derive(Default)]
struct PluginEventHub {
    next: std::sync::atomic::AtomicU64,
    recent: StdRwLock<std::collections::VecDeque<(u64, serde_json::Value)>>,
}

impl PluginEventHub {
    fn push(&self, envelope: serde_json::Value) -> u64 {
        let seq = self.next.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
        let mut recent = self
            .recent
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        recent.push_back((seq, envelope));
        while recent.len() > PLUGIN_EVENT_BACKLOG {
            recent.pop_front();
        }
        seq
    }

    fn after(&self, after: Option<u64>) -> (u64, Vec<(u64, serde_json::Value)>) {
        let latest = self.next.load(std::sync::atomic::Ordering::SeqCst);
        let Some(after) = after else {
            return (latest, Vec::new());
        };
        let recent = self
            .recent
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let events = recent
            .iter()
            .filter(|(seq, _)| *seq > after)
            .cloned()
            .collect();
        (latest, events)
    }
}

impl PluginManager {
    /// Publishes a node event to all plugins: stores it in the queue read by the
    /// interface and delivers `host.event` to each running host, without waiting
    /// for them.
    pub(crate) fn publish_event(&self, event_type: &str, payload: serde_json::Value) -> u64 {
        let envelope = plugin_event_envelope(event_type, "*", payload);
        let seq = self.events.push(envelope.clone());
        for runtime in self.runtime_values() {
            let envelope = envelope.clone();
            tokio::spawn(async move { runtime.send_host_event(envelope).await });
        }
        seq
    }

    /// `plugin.message` from one plugin to another on this machine
    /// (`POST /api/plugin-host/message`): to the target's native backend
    /// (`host.event`) and, through the queue the interface reads, to the
    /// target's screens only. `from` is the sender's token, never a field the
    /// sender fills. Answers the message id.
    pub(crate) async fn send_plugin_message(
        &self,
        from: &str,
        target: &str,
        message_type: &str,
        payload: serde_json::Value,
    ) -> Result<String, PluginMessageError> {
        if !is_valid_plugin_code(target) || !valid_message_type(message_type) {
            return Err(PluginMessageError::Invalid);
        }
        if serde_json::to_vec(&payload).map_or(true, |bytes| bytes.len() > MAX_PLUGIN_MESSAGE_BYTES)
        {
            return Err(PluginMessageError::TooLarge);
        }
        let runtime = self
            .runtime_for(target)
            .ok_or(PluginMessageError::NotInstalled)?;
        let status = runtime.status().await;
        if !status.active {
            return Err(PluginMessageError::NotInstalled);
        }
        if !status.running {
            return Err(PluginMessageError::NotRunning);
        }
        let id = uuid::Uuid::new_v4().simple().to_string();
        let envelope = plugin_event_envelope(
            "plugin.message",
            target,
            serde_json::json!({ "id": id, "from": from, "type": message_type, "payload": payload }),
        );
        self.events.push(envelope.clone());
        runtime.send_host_event(envelope).await;
        Ok(id)
    }

    /// A notice a plugin's own process raises (`POST /api/plugin-host/notify`):
    /// the interface shows it like the screen's `notification.notify` with
    /// `scope: "local"`, in the bell and as a toast. Answers the notice id.
    ///
    /// With `actions` (1 to 3) the bell
    /// shows them, the first answer ([`Self::answer_notice`]) wins and reaches
    /// the plugin as the native event `notification.answer {notice_id, action,
    /// by}`; after `expires_in_s` without an answer it gets `action: "expired"`.
    /// Without actions it is a plain notice.
    pub(crate) fn plugin_confirm(
        &self,
        from: &str,
        title: &str,
        body: Option<&str>,
        level: &str,
        actions: &[NoticeAction],
        expires_in_s: u64,
    ) -> Result<String, PluginMessageError> {
        let title = title.trim();
        let mut seen = HashSet::new();
        if title.is_empty()
            || title.len() > MAX_NOTICE_TITLE_BYTES
            || body.is_some_and(|body| body.len() > MAX_NOTICE_BODY_BYTES)
            || !matches!(level, "info" | "success" | "warning" | "error")
            || actions.len() > MAX_NOTICE_ACTIONS
            || !(1..=MAX_CONFIRM_EXPIRY_S).contains(&expires_in_s)
            || actions.iter().any(|action| {
                !valid_action_id(&action.id)
                    || !seen.insert(action.id.as_str())
                    || action.label.trim().is_empty()
                    || action.label.chars().count() > MAX_ACTION_LABEL_CHARS
            })
        {
            return Err(PluginMessageError::Invalid);
        }
        let id = uuid::Uuid::new_v4().simple().to_string();
        let mut payload = serde_json::json!({
            "message_id": id,
            "plugin_code": from,
            "title": title,
            "body": body.unwrap_or_default(),
            "level": level,
            "sent_at": chrono::Utc::now().to_rfc3339(),
        });
        if !actions.is_empty() {
            let expires_at = chrono::Utc::now() + chrono::Duration::seconds(expires_in_s as i64);
            payload["actions"] = serde_json::json!(actions);
            payload["expires_at"] = serde_json::json!(expires_at.to_rfc3339());
            self.confirms.lock().insert(
                id.clone(),
                PendingConfirm {
                    plugin: from.to_owned(),
                    actions: actions.iter().map(|action| action.id.clone()).collect(),
                    closed: false,
                    multiple: false,
                    text: false,
                },
            );
            self.confirms.persist(from);
            let confirms = self.confirms.clone();
            let notice_id = id.clone();
            tokio::spawn(async move {
                tokio::time::sleep(std::time::Duration::from_secs(expires_in_s)).await;
                let _ = confirms
                    .close(&notice_id, "expired", serde_json::Value::Null, None)
                    .await;
            });
        }
        self.events
            .push(plugin_event_envelope("plugin.notice", from, payload));
        Ok(id)
    }

    /// The operator's answer to a plugin notice with buttons
    /// (`POST /api/ui/notifications/:id/answer`). Only the first answer counts.
    pub(crate) async fn answer_notice(
        &self,
        notice_id: &str,
        action: &str,
        by: &str,
    ) -> Result<(), NoticeAnswerError> {
        {
            let confirms = self.confirms.lock();
            let pending = confirms.get(notice_id).ok_or(NoticeAnswerError::NotFound)?;
            if pending.closed {
                return Err(NoticeAnswerError::Closed);
            }
            if !pending.actions.iter().any(|known| known == action) {
                return Err(NoticeAnswerError::InvalidAction);
            }
        }
        self.confirms
            .close(notice_id, action, serde_json::json!(by), None)
            .await
    }

    /// An answer with several options and/or a free text (the bell's answer
    /// to a `pom.ask_user` question). `action` stays the first chosen option,
    /// or `text` when only a text was given.
    pub(crate) async fn answer_notice_with(
        &self,
        notice_id: &str,
        reply: NoticeReply,
        by: &str,
    ) -> Result<(), NoticeAnswerError> {
        let reply = NoticeReply {
            actions: reply.actions,
            text: reply
                .text
                .map(|text| text.trim().to_owned())
                .filter(|text| !text.is_empty()),
        };
        {
            let confirms = self.confirms.lock();
            let pending = confirms.get(notice_id).ok_or(NoticeAnswerError::NotFound)?;
            if pending.closed {
                return Err(NoticeAnswerError::Closed);
            }
            let mut seen = HashSet::new();
            let known = reply.actions.iter().all(|action| {
                pending.actions.iter().any(|known| known == action) && seen.insert(action)
            });
            let text_ok = match &reply.text {
                None => true,
                Some(text) => pending.text && text.chars().count() <= MAX_ANSWER_TEXT_CHARS,
            };
            if !known
                || !text_ok
                || (reply.actions.len() > 1 && !pending.multiple)
                || (reply.actions.is_empty() && reply.text.is_none())
            {
                return Err(NoticeAnswerError::InvalidAction);
            }
        }
        let action = reply
            .actions
            .first()
            .cloned()
            .unwrap_or_else(|| "text".to_owned());
        self.confirms
            .close(notice_id, &action, serde_json::json!(by), Some(&reply))
            .await
    }

    /// Raises the node's own question (`pom.ask_user`) in the bell: options
    /// `opt_1`..`opt_6`, the recommended one marked, and the payload fields
    /// `multiple` and `allow_text` the interface reads. Answers the notice id.
    pub(crate) fn ask_user(&self, question: &CoreQuestion) -> Result<String, PluginMessageError> {
        if question_problem(question).is_some() {
            return Err(PluginMessageError::Invalid);
        }
        let title = question.question.trim();
        let actions: Vec<NoticeAction> = question
            .options
            .iter()
            .enumerate()
            .map(|(index, label)| NoticeAction {
                id: format!("opt_{}", index + 1),
                label: label.trim().to_owned(),
                recommended: question.recommended == Some(index),
            })
            .collect();
        let id = uuid::Uuid::new_v4().simple().to_string();
        let expires_at =
            chrono::Utc::now() + chrono::Duration::seconds(question.expires_in_s as i64);
        let payload = serde_json::json!({
            "message_id": id,
            "plugin_code": CORE_NOTICE_ORIGIN,
            "title": title,
            "body": question.details.as_deref().unwrap_or_default(),
            "level": "info",
            "sent_at": chrono::Utc::now().to_rfc3339(),
            "actions": actions,
            "expires_at": expires_at.to_rfc3339(),
            "multiple": question.multiple,
            "allow_text": question.allow_text,
        });
        self.confirms.lock().insert(
            id.clone(),
            PendingConfirm {
                plugin: CORE_NOTICE_ORIGIN.to_owned(),
                actions: actions.iter().map(|action| action.id.clone()).collect(),
                closed: false,
                multiple: question.multiple,
                text: question.allow_text,
            },
        );
        let confirms = self.confirms.clone();
        let notice_id = id.clone();
        let expires_in_s = question.expires_in_s;
        tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_secs(expires_in_s)).await;
            let _ = confirms
                .close(&notice_id, "expired", serde_json::Value::Null, None)
                .await;
        });
        self.events.push(plugin_event_envelope(
            "plugin.notice",
            CORE_NOTICE_ORIGIN,
            payload,
        ));
        Ok(id)
    }

    /// Waits up to `timeout` for the answer to the node's own question:
    /// `Ok(Some(answer))` once answered or expired, `Ok(None)` while it is still
    /// open, `Err(NotFound)` for an id this node never asked (or forgot).
    pub(crate) async fn wait_answer(
        &self,
        notice_id: &str,
        timeout: std::time::Duration,
    ) -> Result<Option<serde_json::Value>, NoticeAnswerError> {
        let deadline = tokio::time::Instant::now() + timeout;
        loop {
            let notified = self.confirms.answered.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            if let Some(answer) = self
                .confirms
                .answers
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .get(notice_id)
            {
                return Ok(Some(answer.clone()));
            }
            match self.confirms.lock().get(notice_id) {
                Some(pending) if pending.plugin == CORE_NOTICE_ORIGIN => {}
                _ => return Err(NoticeAnswerError::NotFound),
            }
            if tokio::time::timeout_at(deadline, notified).await.is_err() {
                return Ok(None);
            }
        }
    }

    /// Events with a sequence greater than `after`. Without `after`, only the
    /// current sequence: whoever opens the interface does not receive the past
    /// again.
    pub(crate) fn events_after(&self, after: Option<u64>) -> (u64, Vec<(u64, serde_json::Value)>) {
        self.events.after(after)
    }

    /// `restore_on_boot` turns on re-reading each plugin's persisted state (see
    /// [`PluginRuntime::restore`]). In production it is always `true`: it is what
    /// brings an already activated plugin back up after a `pom` restart. Tests
    /// pass `false` because the restore is a concurrent task that overwrites the
    /// in-memory state from the database at an instant the test does not control
    /// - leaving it on would make any scenario that builds state by hand
    /// non-deterministic, without covering anything more.
    fn from_codes(
        plugin_codes: impl IntoIterator<Item = String>,
        service: Arc<dyn LicenseService>,
        fingerprint: Fingerprint,
        database: Option<Arc<crate::db::PomDb>>,
        restore_on_boot: bool,
    ) -> Arc<Self> {
        Self::from_codes_with_github(
            plugin_codes,
            service,
            fingerprint,
            database,
            restore_on_boot,
            crate::plugin_github::GithubReleaseClient::new()
                .with_license_fallback(&license_base_url()),
        )
    }

    fn from_codes_with_github(
        plugin_codes: impl IntoIterator<Item = String>,
        service: Arc<dyn LicenseService>,
        fingerprint: Fingerprint,
        database: Option<Arc<crate::db::PomDb>>,
        restore_on_boot: bool,
        github_client: crate::plugin_github::GithubReleaseClient,
    ) -> Arc<Self> {
        let host_context = HostContext::default();
        let runtimes = plugin_codes
            .into_iter()
            .filter(|code| is_valid_plugin_code(code))
            .map(|code| {
                let runtime = Arc::new(PluginRuntime::new(
                    &code,
                    service.clone(),
                    fingerprint.clone(),
                    database.clone(),
                    host_context.clone(),
                ));
                (code, runtime)
            })
            .collect::<HashMap<_, _>>();
        let github_repositories = database
            .as_ref()
            .and_then(|database| {
                database
                    .local_setting_json(GITHUB_REPOSITORIES_SETTING)
                    .ok()
                    .flatten()
            })
            .and_then(|value| serde_json::from_str(&value).ok())
            .unwrap_or_default();
        if let Some(database) = &database {
            Confirms::mark_stale_at_boot(database);
        }
        let runtimes = Arc::new(StdRwLock::new(runtimes));
        let events: Arc<PluginEventHub> = Arc::default();
        let confirms = Arc::new(Confirms {
            pending: StdMutex::default(),
            events: events.clone(),
            runtimes: runtimes.clone(),
            database: database.clone(),
            answers: StdMutex::default(),
            answered: tokio::sync::Notify::new(),
        });
        let manager = Arc::new(Self {
            fingerprint,
            service,
            database,
            runtimes,
            host_context,
            github_client,
            github_repositories: StdRwLock::new(github_repositories),
            github_repositories_lock: Mutex::new(()),
            events,
            tools_changed: tokio::sync::broadcast::channel(16).0,
            confirms,
        });
        for runtime in manager.runtime_values() {
            let _ = runtime.tools_changed.set(manager.tools_changed.clone());
            if restore_on_boot {
                tokio::spawn({
                    let runtime = runtime.clone();
                    async move { runtime.restore().await }
                });
            }
            runtime.spawn_heartbeat_supervisor();
        }
        manager
    }

    pub(crate) fn runtime_with_database(
        node_id: &str,
        database: Arc<crate::db::PomDb>,
    ) -> Arc<Self> {
        let fingerprint = machine_fingerprint(node_id);
        let plugin_codes = match database.local_setting_keys_with_prefix(PERSISTED_SETTING_PREFIX) {
            Ok(mut keys) => {
                keys.extend(
                    database
                        .local_setting_keys_with_prefix(PUBLIC_INSTALL_SETTING_PREFIX)
                        .unwrap_or_default(),
                );
                keys.extend(
                    database
                        .local_setting_keys_with_prefix(DEVELOPMENT_INSTALL_SETTING_PREFIX)
                        .unwrap_or_default(),
                );
                keys.into_iter()
                    .filter_map(|key| {
                        key.strip_prefix(PERSISTED_SETTING_PREFIX)
                            .or_else(|| key.strip_prefix(PUBLIC_INSTALL_SETTING_PREFIX))
                            .or_else(|| key.strip_prefix(DEVELOPMENT_INSTALL_SETTING_PREFIX))
                            .map(str::to_owned)
                    })
                    .filter(|code| is_valid_plugin_code(code))
                    .collect::<HashSet<_>>()
                    .into_iter()
                    .collect::<Vec<_>>()
            }
            Err(error) => {
                tracing::warn!(error = %error, "local plugin licenses could not be enumerated at startup");
                Vec::new()
            }
        };
        Self::from_codes(
            plugin_codes,
            Arc::new(HttpLicenseService::new(license_base_url())),
            fingerprint,
            Some(database),
            true,
        )
    }

    #[cfg(test)]
    pub(crate) fn runtime(node_id: &str) -> Arc<Self> {
        let fingerprint = machine_fingerprint(node_id);
        Self::from_codes(
            Vec::new(),
            Arc::new(HttpLicenseService::new(license_base_url())),
            fingerprint,
            None,
            true,
        )
    }

    #[cfg(test)]
    pub(crate) fn test_manager(
        plugin_codes: &[&str],
        service: Arc<dyn LicenseService>,
    ) -> Arc<Self> {
        Self::from_codes(
            plugin_codes.iter().map(|code| (*code).to_owned()),
            service,
            test_fingerprint(),
            None,
            false,
        )
    }

    /// Like `test_manager`, but with a real `PomDb` to persist each plugin's code
    /// and state.
    #[cfg(test)]
    pub(crate) fn test_manager_with_database(
        plugin_codes: &[&str],
        service: Arc<dyn LicenseService>,
        database: Arc<crate::db::PomDb>,
    ) -> Arc<Self> {
        Self::from_codes(
            plugin_codes.iter().map(|code| (*code).to_owned()),
            service,
            test_fingerprint(),
            Some(database),
            false,
        )
    }

    #[cfg(test)]
    pub(crate) fn test_manager_with_github_database(
        plugin_codes: &[&str],
        service: Arc<dyn LicenseService>,
        database: Arc<crate::db::PomDb>,
        api_base: &str,
    ) -> Arc<Self> {
        Self::test_manager_with_github_database_for_target(
            plugin_codes,
            service,
            database,
            api_base,
            "linux",
            "x86_64",
        )
    }

    #[cfg(test)]
    pub(crate) fn test_manager_with_github_database_for_target(
        plugin_codes: &[&str],
        service: Arc<dyn LicenseService>,
        database: Arc<crate::db::PomDb>,
        api_base: &str,
        os: &str,
        arch: &str,
    ) -> Arc<Self> {
        let github = crate::plugin_github::GithubReleaseClient::with_api_base(api_base)
            .expect("test GitHub API endpoint");
        Self::from_codes_with_github(
            plugin_codes.iter().map(|code| (*code).to_owned()),
            service,
            test_fingerprint_for(os, arch),
            Some(database),
            false,
            github,
        )
    }

    pub(crate) fn fingerprint(&self) -> &Fingerprint {
        &self.fingerprint
    }

    /// Replaces the context handed to the plugin hosts and hands it again to those
    /// already running. Hosts started later receive the new one on startup.
    pub(crate) async fn set_host_context(&self, context: serde_json::Value) {
        {
            let mut current = self
                .host_context
                .write()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if current.as_ref() == Some(&context) {
                return;
            }
            *current = Some(context);
        }
        for runtime in self.runtime_values() {
            runtime.reconfigure_running_host().await;
        }
    }

    /// The plugin a loopback API token belongs to (`crate::plugin_host_api`).
    pub(crate) fn code_for_host_api_token(&self, token: &str) -> Option<String> {
        use subtle::ConstantTimeEq;
        if token.is_empty() {
            return None;
        }
        self.runtime_values()
            .into_iter()
            .find(|runtime| bool::from(runtime.host_api_token.as_bytes().ct_eq(token.as_bytes())))
            .map(|runtime| runtime.code.clone())
    }

    #[cfg(test)]
    pub(crate) fn host_api_token_for_test(&self, code: &str) -> String {
        self.runtime_for(code)
            .map(|runtime| runtime.host_api_token.clone())
            .unwrap_or_default()
    }

    /// Resident memory of a running plugin's host and everything it started
    /// (`process_memory`); `None` when stopped or not measurable here.
    pub(crate) async fn memory_bytes(&self, code: &str) -> Option<u64> {
        let runtime = self.runtime_for(code)?;
        let pid = runtime.host.lock().await.as_ref()?.pid().await?;
        crate::process_memory::resident_tree_bytes(pid)
    }

    /// The engine route `path` of plugin `code`, as its installed release's
    /// manifest declares it; `None` when the plugin is not active or does not
    /// declare it.
    pub(crate) async fn engine_route_spec(
        &self,
        code: &str,
        path: &str,
    ) -> Option<enterprise_protocol::EngineRouteSpec> {
        let runtime = self.runtime_for(code)?;
        if !runtime.status().await.active {
            return None;
        }
        runtime.installed_engine_routes().await?.get(path).cloned()
    }

    pub(crate) fn runtime_for(&self, code: &str) -> Option<Arc<PluginRuntime>> {
        self.runtimes
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(code)
            .cloned()
    }

    fn get_or_create_runtime(&self, code: &str) -> Result<Arc<PluginRuntime>, LicenseClientError> {
        if !is_valid_plugin_code(code) {
            return Err(LicenseClientError::new(
                LicenseErrorCode::ServerError,
                "the server returned an invalid plugin_code",
            ));
        }
        let mut runtimes = self
            .runtimes
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(runtime) = runtimes.get(code) {
            return Ok(runtime.clone());
        }
        let runtime = Arc::new(PluginRuntime::new(
            code,
            self.service.clone(),
            self.fingerprint.clone(),
            self.database.clone(),
            self.host_context.clone(),
        ));
        let _ = runtime.tools_changed.set(self.tools_changed.clone());
        runtimes.insert(code.to_owned(), runtime.clone());
        drop(runtimes);
        runtime.spawn_heartbeat_supervisor();
        Ok(runtime)
    }

    fn runtime_values(&self) -> Vec<Arc<PluginRuntime>> {
        self.runtimes
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .values()
            .cloned()
            .collect()
    }

    pub(crate) async fn status(&self, code: &str) -> Option<PluginStatus> {
        match self.runtime_for(code) {
            Some(runtime) => Some(runtime.status().await),
            None => None,
        }
    }

    /// Local status of the plugins already known to this instance, ordered by
    /// code. The commercial catalog and the GitHub repositories are separate
    /// lists.
    pub(crate) async fn all_statuses(&self) -> Vec<PluginStatus> {
        let runtimes = self.runtime_values();
        let mut statuses = Vec::with_capacity(runtimes.len());
        for runtime in runtimes {
            statuses.push(runtime.status().await);
        }
        statuses.sort_by(|a, b| a.code.cmp(&b.code));
        statuses
    }

    pub(crate) fn github_repositories(&self) -> Vec<crate::plugin_github::GithubRepository> {
        let mut repositories = self
            .github_repositories
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .values()
            .cloned()
            .collect::<Vec<_>>();
        repositories.sort_by(|left, right| left.repository_url.cmp(&right.repository_url));
        repositories
    }

    pub(crate) async fn development_plugin_sources(
        &self,
    ) -> crate::plugin_dev::MountedPluginSources {
        let statuses = self
            .all_statuses()
            .await
            .into_iter()
            .map(|status| {
                (
                    status.code,
                    status.active,
                    status.public_install,
                    status.development_install,
                )
            })
            .collect::<Vec<_>>();
        crate::plugin_dev::list_mounted_sources(
            std::path::Path::new(crate::plugin_dev::DEV_PLUGIN_ROOT),
            &statuses,
        )
    }

    pub(crate) async fn rebuild_and_install_development_plugin(
        &self,
        repository: &str,
    ) -> Result<crate::plugin_dev::RebuildInstallResult, crate::plugin_dev::DevPluginError> {
        let build_root = crate::config::project_root().join(".pom-dev-plugin-builds");
        let built = crate::plugin_dev::build_source(
            std::path::Path::new(crate::plugin_dev::DEV_PLUGIN_ROOT),
            &build_root,
            repository,
            &crate::plugin_dev::CargoCommandRunner,
        )
        .await?;
        let runtime = self
            .get_or_create_runtime(&built.plugin_code)
            .map_err(|_| crate::plugin_dev::DevPluginError {
                code: crate::plugin_dev::DevPluginErrorCode::InvalidSource,
                stage: Some(crate::plugin_dev::BuildStage::Inspect),
                exit_code: None,
            })?;
        let installed_at = runtime
            .install_development_artifact(
                &built.bytes,
                built.sandbox.clone(),
                built.tools.clone(),
                built.engine_routes.clone(),
            )
            .await
            .map_err(|_| crate::plugin_dev::DevPluginError {
                code: crate::plugin_dev::DevPluginErrorCode::InstallFailed,
                stage: Some(crate::plugin_dev::BuildStage::Install),
                exit_code: None,
            })?;
        Ok(crate::plugin_dev::RebuildInstallResult {
            repository: built.repository,
            plugin_code: built.plugin_code,
            build_ms: built.elapsed_ms,
            installed_at,
        })
    }

    fn persist_github_repositories(
        &self,
        repositories: &HashMap<String, crate::plugin_github::GithubRepository>,
    ) -> Result<(), LicenseClientError> {
        if let Some(database) = &self.database {
            database
                .save_local_setting(GITHUB_REPOSITORIES_SETTING, repositories)
                .map_err(|error| {
                    LicenseClientError::new(LicenseErrorCode::ServerError, error.to_string())
                })?;
        }
        *self
            .github_repositories
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = repositories.clone();
        Ok(())
    }

    pub(crate) async fn add_github_repository(
        &self,
        repository_url: &str,
    ) -> Result<crate::plugin_github::GithubRepository, LicenseClientError> {
        let repository = self
            .inspect_github_repository(repository_url, true)
            .await
            .map_err(|error| LicenseClientError::new(LicenseErrorCode::UpdateUnavailable, error))?;
        let _guard = self.github_repositories_lock.lock().await;
        let current = self
            .github_repositories
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        if current.contains_key(&repository.id) {
            return Err(update_unavailable(
                "this GitHub repository was already registered",
            ));
        }
        let mut next = current;
        next.insert(repository.id.clone(), repository.clone());
        self.persist_github_repositories(&next)?;
        Ok(repository)
    }

    /// GitHub's inspection of a repository, or, with `fallback`, the license
    /// server's listing of the same plugin when GitHub refuses it.
    async fn inspect_github_repository(
        &self,
        repository_url: &str,
        fallback: bool,
    ) -> Result<crate::plugin_github::GithubRepository, String> {
        let (os, arch) = (&self.fingerprint.platform, &self.fingerprint.arch);
        match self
            .github_client
            .inspect_repository(repository_url, os, arch)
            .await
        {
            Ok(repository) => Ok(repository),
            Err(github_error) if fallback => self
                .github_client
                .inspect_from_license_server(repository_url, os, arch, &github_error)
                .await
                .map_err(|license_error| {
                    format!("{github_error}; license server fallback: {license_error}")
                }),
            Err(error) => Err(error),
        }
    }

    pub(crate) async fn refresh_github_repository(
        &self,
        id: &str,
    ) -> Result<crate::plugin_github::GithubRepository, LicenseClientError> {
        let current = self
            .github_repositories
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        let previous = current
            .get(id)
            .cloned()
            .ok_or_else(|| update_unavailable("unknown GitHub repository"))?;
        // A repository listed by the license server is refreshed from it when
        // GitHub still fails; one read from GitHub keeps its saved inspection.
        let refreshed = self
            .inspect_github_repository(
                &previous.repository_url,
                previous.manifest_path == "license-server",
            )
            .await;
        let _guard = self.github_repositories_lock.lock().await;
        let current = self
            .github_repositories
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        let Some(previous) = current.get(id).cloned() else {
            return Err(update_unavailable("GitHub repository was removed"));
        };
        match refreshed {
            Ok(repository) => {
                let mut next = current;
                next.insert(id.to_owned(), repository.clone());
                self.persist_github_repositories(&next)?;
                Ok(repository)
            }
            Err(error) => {
                let mut retained = previous;
                retained.check_error = Some(error.clone());
                let mut next = current;
                next.insert(id.to_owned(), retained);
                self.persist_github_repositories(&next)?;
                Err(LicenseClientError::new(
                    LicenseErrorCode::UpdateUnavailable,
                    error,
                ))
            }
        }
    }

    pub(crate) async fn remove_github_repository(
        &self,
        id: &str,
    ) -> Result<(), LicenseClientError> {
        let _guard = self.github_repositories_lock.lock().await;
        let current = self
            .github_repositories
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        if !current.contains_key(id) {
            return Err(update_unavailable("unknown GitHub repository"));
        }
        let mut next = current;
        next.remove(id);
        self.persist_github_repositories(&next)
    }

    pub(crate) async fn install_github_repository_release(
        &self,
        id: &str,
        release_id: &str,
    ) -> Result<(), LicenseClientError> {
        let current = self
            .github_repositories
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        // The repository as it was inspected when added or refreshed: the
        // release list the screen offered comes from it. Inspecting it again
        // here cost several more API calls per install, out of 60 per hour
        // per IP without a token; the release itself is still read fresh, and
        // a release no longer published fails there.
        let repository = current
            .get(id)
            .cloned()
            .ok_or_else(|| update_unavailable("unknown GitHub repository"))?;
        let downloaded = self
            .github_client
            .download_release(
                &repository,
                release_id,
                &self.fingerprint.platform,
                &self.fingerprint.arch,
            )
            .await
            .map_err(|error| LicenseClientError::new(LicenseErrorCode::UpdateUnavailable, error))?;
        let plugin_code = &repository.manifest.plugin_code;
        if let Some(database) = &self.database {
            let license_state = database
                .local_setting_json(&format!("{PERSISTED_SETTING_PREFIX}{plugin_code}"))
                .map_err(|error| {
                    LicenseClientError::new(LicenseErrorCode::ServerError, error.to_string())
                })?;
            if license_state.is_some() {
                return Err(update_unavailable(
                    "this plugin code already has a local installation through the license mechanism",
                ));
            }
        }
        let runtime = self.get_or_create_runtime(plugin_code)?;
        if runtime.persisted.lock().await.is_some() {
            return Err(update_unavailable(
                "this plugin code is already installed through the license mechanism; deactivate it before installing another source",
            ));
        }
        if let Some(installed) = runtime.public_install.lock().await.as_ref() {
            if installed.repository_id.as_deref() != Some(repository.id.as_str()) {
                return Err(update_unavailable(
                    "this plugin code is already installed from another GitHub repository",
                ));
            }
        }
        let _guard = self.github_repositories_lock.lock().await;
        let current = self
            .github_repositories
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        if !current.contains_key(id) {
            return Err(update_unavailable(
                "GitHub repository was removed during the installation",
            ));
        }
        let mut next = current;
        next.insert(id.to_owned(), repository.clone());
        self.persist_github_repositories(&next)?;
        drop(_guard);
        runtime
            .install_public_github_release(&repository, downloaded)
            .await
    }

    pub(crate) async fn save_preferences(
        &self,
        code: &str,
        preferences: enterprise_protocol::PluginPreferences,
    ) -> Result<(), LicenseClientError> {
        let runtime = self
            .runtime_for(code)
            .ok_or_else(|| update_unavailable("unknown plugin"))?;
        runtime.save_preferences(preferences).await
    }

    pub(crate) async fn ingest_audit_event(
        &self,
        code: &str,
        event: crate::reqlog::AuditEvent,
    ) -> bool {
        match self.runtime_for(code) {
            Some(runtime) => runtime.ingest_audit_event(event).await,
            None => false,
        }
    }

    pub(crate) async fn ingest_event(
        &self,
        code: &str,
        event: serde_json::Value,
    ) -> Result<(), String> {
        match self.runtime_for(code) {
            Some(runtime) => runtime.ingest_event(event).await,
            None => Err("unknown plugin on this node".into()),
        }
    }

    /// The known plugins, each with whether its installed artifact asks for
    /// the node's `/mcp` (`sandbox.mcp`), by code.
    pub(crate) async fn mcp_requests(&self) -> Vec<(String, bool)> {
        let mut requests = Vec::new();
        for runtime in self.runtime_values() {
            requests.push((runtime.code.clone(), runtime.asks_for_mcp().await));
        }
        requests.sort();
        requests
    }

    /// Fired when what plugins offer as MCP tools may have changed: an
    /// activation, deactivation, update or license stop.
    pub(crate) fn tools_changed(&self) -> tokio::sync::broadcast::Receiver<()> {
        self.tools_changed.subscribe()
    }

    /// The tools each active plugin declares, by code (see `plugin_tools`).
    pub(crate) async fn active_tools(&self) -> Vec<(String, enterprise_protocol::PluginTools)> {
        let mut found = Vec::new();
        for runtime in self.runtime_values() {
            if !runtime.status().await.active {
                continue;
            }
            if let Some(tools) = runtime.installed_tools().await {
                found.push((runtime.code.clone(), tools));
            }
        }
        found.sort_by(|left, right| left.0.cmp(&right.0));
        found
    }

    pub(crate) async fn query_audit(
        &self,
        code: &str,
        operation: &str,
        query: serde_json::Value,
    ) -> Option<serde_json::Value> {
        self.runtime_for(code)?.query_audit(operation, query).await
    }

    /// [`Self::query_audit`] with the reason when the plugin does not answer.
    pub(crate) async fn query_or_reason(
        &self,
        code: &str,
        operation: &str,
        query: serde_json::Value,
    ) -> Result<serde_json::Value, String> {
        self.runtime_for(code)
            .ok_or("the plugin is not installed on this machine")?
            .query_or_reason(operation, query, None)
            .await
    }

    /// [`Self::query_audit`] with an explicit IPC timeout.
    pub(crate) async fn query_audit_with_timeout(
        &self,
        code: &str,
        operation: &str,
        query: serde_json::Value,
        timeout: std::time::Duration,
    ) -> Option<serde_json::Value> {
        self.runtime_for(code)?
            .query_audit_with_timeout(operation, query, Some(timeout))
            .await
    }

    /// Asks every running plugin an optional operation and returns the
    /// answers by `plugin_code`, in code order.
    pub(crate) async fn query_running(&self, operation: &str) -> Vec<(String, serde_json::Value)> {
        let mut answers = Vec::new();
        for runtime in self.runtime_values() {
            if let Some(answer) = runtime
                .query_optional(operation, serde_json::json!({}))
                .await
            {
                answers.push((runtime.code.clone(), answer));
            }
        }
        answers.sort_by(|left, right| left.0.cmp(&right.0));
        answers
    }

    pub(crate) async fn ui_manifest(
        &self,
        code: &str,
    ) -> Option<crate::plugin_ui::PluginUiManifest> {
        let runtime = self.runtime_for(code)?;
        let manifest = runtime.ui_manifest().await?;
        if !runtime
            .shell_assets_kept
            .load(std::sync::atomic::Ordering::Acquire)
        {
            let kept = manifest.clone();
            tokio::spawn(async move { runtime.keep_shell_assets(&kept).await });
        }
        Some(manifest)
    }

    /// See `PluginRuntime::shell_asset`.
    pub(crate) fn shell_asset(&self, code: &str, path: &str) -> Option<serde_json::Value> {
        self.runtime_for(code)?.shell_asset(path)
    }

    /// See `PluginRuntime::keep_shell_asset`.
    pub(crate) fn keep_shell_asset(&self, code: &str, path: &str, reply: &serde_json::Value) {
        if let Some(runtime) = self.runtime_for(code) {
            runtime.keep_shell_asset(path, reply);
        }
    }

    /// Starts the process of an on-demand plugin (menu click).
    pub(crate) async fn open_on_demand(&self, code: &str) -> Result<(), String> {
        match self.runtime_for(code) {
            Some(runtime) => runtime.open_on_demand().await,
            None => Err("unknown plugin on this node".into()),
        }
    }

    /// See `PluginRuntime::retry_failed_start`.
    pub(crate) async fn retry_failed_start(&self, code: &str) -> Result<(), String> {
        match self.runtime_for(code) {
            Some(runtime) => runtime.retry_failed_start().await,
            None => Err("unknown plugin on this node".into()),
        }
    }

    /// See `PluginRuntime::set_sandbox_off`.
    pub(crate) async fn set_sandbox_off(&self, code: &str, off: bool) -> Result<(), String> {
        match self.runtime_for(code) {
            Some(runtime) => runtime.set_sandbox_off(off).await,
            None => Err("unknown plugin on this node".into()),
        }
    }

    /// How a plugin loads on this machine (`PluginRuntime::set_lifecycle`).
    pub(crate) async fn set_lifecycle(
        &self,
        code: &str,
        on_demand: Option<bool>,
    ) -> Result<(), String> {
        match self.runtime_for(code) {
            Some(runtime) => runtime.set_lifecycle(on_demand).await,
            None => Err("unknown plugin on this node".into()),
        }
    }

    /// Stops the process of an on-demand plugin (the X badge).
    pub(crate) async fn close_on_demand(&self, code: &str) -> Result<(), String> {
        match self.runtime_for(code) {
            Some(runtime) => runtime.close_on_demand().await,
            None => Err("unknown plugin on this node".into()),
        }
    }

    /// Validates the key once to find out which `plugin_code`s it grants, creates
    /// the necessary runtimes and activates/installs each of them. Succeeds if at
    /// least one plugin activated; individual failures also stay in
    /// `PluginStatus.installation_error` so the interface can show the reason.
    pub(crate) async fn activate(
        &self,
        license_key: &str,
    ) -> Result<Vec<String>, LicenseClientError> {
        if license_key.trim().is_empty() {
            return Err(LicenseClientError::new(
                LicenseErrorCode::InvalidKey,
                "Enter a license key.",
            ));
        }
        let validate_request = RequestEnvelope::new(
            uuid::Uuid::new_v4().to_string(),
            format!("validate:{}", stable_digest(license_key)),
            client_info(),
            enterprise_protocol::ValidatePayload {
                license_key: license_key.to_owned(),
                requested_features: Vec::new(),
                fingerprint_scheme: Some(self.fingerprint.scheme.clone()),
                fingerprint: Some(self.fingerprint.hash.clone()),
            },
        );
        let validation = self.service.validate(validate_request).await?;
        let mut seen = HashSet::new();
        let mut granted_plugins = Vec::new();
        for code in validation.payload.licensed_plugins {
            if !is_valid_plugin_code(&code) {
                return Err(LicenseClientError::new(
                    LicenseErrorCode::ServerError,
                    "the server returned an invalid plugin_code",
                ));
            }
            if seen.insert(code.clone()) {
                granted_plugins.push(code);
            }
        }
        if granted_plugins.is_empty() {
            return Err(LicenseClientError::new(
                LicenseErrorCode::FeatureNotEntitled,
                "The key grants no plugin.",
            ));
        }
        let mut activated = Vec::new();
        let mut last_error = None;
        for code in granted_plugins {
            let runtime = self.get_or_create_runtime(&code)?;
            match runtime.activate_and_install(license_key).await {
                Ok(()) => activated.push(code),
                Err(error) => {
                    tracing::warn!(plugin_code = %code, error = %error, "plugin activation failed");
                    last_error = Some(error);
                }
            }
        }
        if activated.is_empty() {
            return Err(last_error.unwrap_or_else(|| {
                LicenseClientError::new(
                    LicenseErrorCode::ServerError,
                    "no granted plugin could be activated",
                )
            }));
        }
        Ok(activated)
    }

    pub(crate) async fn deactivate(&self, code: &str) -> Result<(), LicenseClientError> {
        let runtime = self.runtime_for(code).ok_or_else(|| {
            LicenseClientError::new(LicenseErrorCode::ServerError, "unknown plugin")
        })?;
        // Uninstalling a bundled plugin is the operator's choice: it is not put back.
        self.note_bundled_uninstall(code).await;
        runtime.deactivate().await?;
        self.forget_acp_agents(code);
        // Installed again, it starts in its sandbox.
        runtime
            .sandbox_off
            .store(false, std::sync::atomic::Ordering::Release);
        Ok(())
    }

    pub(crate) async fn refresh(&self, code: &str) -> Result<(), LicenseClientError> {
        let runtime = self.runtime_for(code).ok_or_else(|| {
            LicenseClientError::new(LicenseErrorCode::ServerError, "unknown plugin")
        })?;
        if runtime.public_install.lock().await.is_some() {
            return Ok(());
        }
        runtime.heartbeat(&uuid::Uuid::new_v4().to_string()).await?;
        if let Err(error) = runtime.detect_update().await {
            tracing::warn!(plugin_code = %code, error = %error, "plugin update detection failed");
        }
        if let Err(error) = runtime.refresh_license_status().await {
            tracing::warn!(plugin_code = %code, error = %error, "license validity check failed");
        }
        Ok(())
    }

    pub(crate) async fn check_update(&self, code: &str) -> Result<(), LicenseClientError> {
        let runtime = self.runtime_for(code).ok_or_else(|| {
            LicenseClientError::new(LicenseErrorCode::ServerError, "unknown plugin")
        })?;
        if runtime.public_install.lock().await.is_some() {
            return Err(update_unavailable(
                "see the releases on the card of the registered GitHub repository",
            ));
        }
        runtime.detect_update().await
    }

    pub(crate) async fn apply_update(
        &self,
        code: &str,
        release_id: &str,
    ) -> Result<(), LicenseClientError> {
        let runtime = self.runtime_for(code).ok_or_else(|| {
            LicenseClientError::new(LicenseErrorCode::ServerError, "unknown plugin")
        })?;
        if runtime.public_install.lock().await.is_some() {
            return Err(update_unavailable(
                "plugins installed from GitHub are updated from the repository card",
            ));
        }
        runtime.apply_update(release_id).await
    }

    pub(crate) fn peer_proof(
        &self,
        challenge: &crate::enterprise_p2p::PeerFingerprintChallenge,
        signing_key: &ed25519_dalek::SigningKey,
    ) -> crate::enterprise_p2p::PeerFingerprintProof {
        crate::enterprise_p2p::answer_challenge(
            challenge,
            &self.fingerprint,
            env!("CARGO_PKG_VERSION"),
            signing_key,
        )
    }
}

/// Copies the host's plugin installations (public and local development) into
/// an instance's database, bound to the instance's own fingerprint, so the
/// instance starts the same installed binaries (its `plugins/` folder is the
/// host's). Licenses are not copied: an activation belongs to one node.
/// Returns how many entries were adopted.
pub(crate) fn adopt_installs(
    host: &crate::db::PomDb,
    instance: &crate::db::PomDb,
    node_id: &str,
) -> anyhow::Result<usize> {
    let fingerprint = serde_json::to_value(machine_fingerprint(node_id))?;
    let mut adopted = 0;
    for prefix in [
        PUBLIC_INSTALL_SETTING_PREFIX,
        DEVELOPMENT_INSTALL_SETTING_PREFIX,
    ] {
        for key in host.local_setting_keys_with_prefix(prefix)? {
            let Some(text) = host.local_setting_json(&key)? else {
                continue;
            };
            let mut value: serde_json::Value = serde_json::from_str(&text)?;
            let Some(object) = value.as_object_mut() else {
                continue;
            };
            object.insert("fingerprint".into(), fingerprint.clone());
            instance.save_local_setting(&key, &value)?;
            adopted += 1;
        }
    }
    // The operator's lifecycle choice (always on / on demand) and the services
    // an on-demand plugin announced when it last ran: without them an instance
    // whose engine is at rest announces no inference service, and the deploy
    // screen does not offer this machine for it.
    for prefix in [
        UI_MANIFEST_SETTING_PREFIX,
        PREFERENCES_SETTING_PREFIX,
        GITHUB_REPOSITORIES_SETTING,
        INFERENCE_SERVICES_SETTING_PREFIX,
        LIFECYCLE_SETTING_PREFIX,
        UNSANDBOXED_SETTING_PREFIX,
    ] {
        for key in host.local_setting_keys_with_prefix(prefix)? {
            if let Some(text) = host.local_setting_json(&key)? {
                instance
                    .save_local_setting(&key, &serde_json::from_str::<serde_json::Value>(&text)?)?;
            }
        }
    }
    Ok(adopted)
}

fn machine_fingerprint(node_id: &str) -> Fingerprint {
    Fingerprint::from_components(
        std::env::consts::OS,
        std::env::consts::ARCH,
        node_id,
        &machine_component(),
        &board_component(),
        &installation_component(),
    )
}

/// Keeps the `host.configure` context up to date: this node's OpenAI endpoint,
/// chat key, and the first-party agents' separate `/mcp` credentials. Re-evaluated
/// periodically to follow keys that were revoked and recreated; a node that does
/// not yet reach the principal tries again.
fn host_context_payload(
    gateway_port: u16,
    api_key: &str,
    workspace_root: &str,
    model_dirs: &[String],
    plugin_mcp_keys: &HashMap<String, String>,
    host_api_socket: Option<&str>,
) -> serde_json::Value {
    let mut context = serde_json::json!({
        // The whole-model folders (not the slice folder), so a plugin can
        // store and find model files where POM's catalog reads them.
        "model_dirs": model_dirs,
        "gateway": {
            "openai_base_url": format!("http://127.0.0.1:{gateway_port}/v1"),
            "api_key": api_key,
        },
        "workspace_root": workspace_root,
        "host_api_base_url": format!(
            "http://127.0.0.1:{gateway_port}{}",
            crate::plugin_host_api::HOST_API_PREFIX
        ),
    });
    if let Some(socket) = host_api_socket {
        context["host_api_socket"] = serde_json::Value::String(socket.to_owned());
    }
    let mut plugin_mcp = serde_json::Map::new();
    for (plugin_code, key) in plugin_mcp_keys {
        plugin_mcp.insert(
            plugin_code.clone(),
            serde_json::json!({
                "url": format!("http://127.0.0.1:{gateway_port}/mcp"),
                "api_key": key,
            }),
        );
    }
    context["plugin_mcp"] = serde_json::Value::Object(plugin_mcp);
    context
}

/// The shared refresh context contains only per-plugin MCP credentials in
/// memory. Select one here so a host receives its own key, never another
/// plugin's key.
fn plugin_host_context(mut context: serde_json::Value, plugin_code: &str) -> serde_json::Value {
    if let Some(object) = context.as_object_mut() {
        let selected = object
            .remove("plugin_mcp")
            .and_then(|credentials| credentials.get(plugin_code).cloned());
        if let Some(selected) = selected {
            object.insert("mcp".into(), selected);
        }
    }
    context
}

/// The model folders a plugin may store files in: the whole-model folders the
/// image catalog reads, so never an Ollama store (a file written there would
/// never show up).
fn plugin_model_dirs(dirs: &[std::path::PathBuf]) -> Vec<String> {
    crate::catalog::image_roots(dirs)
        .into_iter()
        .map(|(dir, _)| dir.to_string_lossy().into_owned())
        .collect()
}

/// The folder an inference service keeps its conversation sessions in
/// (`plugin_engine` hands it as `session_dir`): under the KV snapshots, so the
/// KV cache clear empties it. Created here, because a sandbox grants only a
/// folder that exists.
fn plugin_session_dir(slot_save_path: Option<String>) -> Option<String> {
    let dir = std::path::Path::new(&slot_save_path?).join(crate::plugin_session::SESSIONS_SUBDIR);
    let _ = std::fs::create_dir_all(&dir);
    Some(dir.to_string_lossy().into_owned())
}

pub(crate) async fn refresh_host_context(
    state: &crate::gateway::GatewayState,
) -> anyhow::Result<()> {
    let (key, _) = crate::admin::node_chat_key(state).await?;
    let workspace_root = state.auth.read().await.workspace_root_path();
    let workspace_root = workspace_root.to_string_lossy();
    let model_dirs = plugin_model_dirs(&state.model_dirs().await);
    let session_dir = plugin_session_dir(state.auth.read().await.slot_save_path_effective());
    // Each plugin whose installed release asks for the node's tools
    // (`sandbox.mcp`, approved with its sandbox) gets its own plugin-tools
    // key; one that no longer asks loses it. One plugin's failure never
    // keeps the context from the others.
    let mut plugin_mcp_keys = HashMap::new();
    for (plugin_code, asks) in state.plugins.mcp_requests().await {
        if !asks {
            if let Err(error) = crate::admin::revoke_plugin_mcp_key(state, &plugin_code).await {
                tracing::warn!(%error, plugin = %plugin_code, "plugin MCP key not revoked");
            }
            continue;
        }
        match crate::admin::plugin_mcp_key(state, &plugin_code).await {
            Ok(Some(key)) => {
                plugin_mcp_keys.insert(plugin_code, key.secret);
            }
            Ok(None) => {}
            Err(error) => {
                tracing::warn!(%error, plugin = %plugin_code, "plugin MCP key not provisioned");
            }
        }
    }
    let mut context = host_context_payload(
        state.gateway_port,
        &key.secret,
        &workspace_root,
        &model_dirs,
        &plugin_mcp_keys,
        crate::plugin_host_api::unix_socket()
            .map(|path| path.to_string_lossy())
            .as_deref(),
    );
    if let Some(dir) = session_dir {
        context["session_dir"] = serde_json::Value::String(dir);
    }
    state.plugins.set_host_context(context).await;
    Ok(())
}

/// Models the network is serving now: the same ones `/v1/models` lists, with
/// each one's deployments and nodes.
pub(crate) fn serving_models(
    peers: &[crate::network::PeerInfo],
) -> std::collections::BTreeMap<String, serde_json::Value> {
    crate::openai::model_ids_from_peers(peers)
        .into_iter()
        .filter(|id| !id.contains('@'))
        .map(|model| {
            let serving = peers
                .iter()
                .filter(|peer| peer.is_alive() && peer.model == model);
            let mut deploy_ids = std::collections::BTreeSet::new();
            let mut node_ids = std::collections::BTreeSet::new();
            for peer in serving {
                if !peer.deploy_id.is_empty() {
                    deploy_ids.insert(peer.deploy_id.clone());
                }
                node_ids.insert(peer.node_id.clone());
            }
            let payload = serde_json::json!({
                "model": model,
                "deploy_ids": deploy_ids,
                "node_ids": node_ids,
            });
            (model, payload)
        })
        .collect()
}

/// Compares two snapshots of `serving_models` and returns the
/// `model.serving`/`model.stopped` events in the order they must go out.
pub(crate) fn serving_transitions(
    before: &std::collections::BTreeMap<String, serde_json::Value>,
    after: &std::collections::BTreeMap<String, serde_json::Value>,
) -> Vec<(&'static str, serde_json::Value)> {
    let mut events = Vec::new();
    for (model, payload) in after {
        if !before.contains_key(model) {
            events.push(("model.serving", payload.clone()));
        }
    }
    for model in before.keys() {
        if !after.contains_key(model) {
            events.push(("model.stopped", serde_json::json!({ "model": model })));
        }
    }
    events
}

/// One installed plugin as another plugin may see it (`GET
/// /api/plugin-host/plugins`): no license, path, token or preference.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct PluginSummary {
    pub code: String,
    pub version: Option<String>,
    pub lifecycle: crate::plugin_ui::Lifecycle,
    pub running: bool,
}

impl PluginManager {
    /// The plugins installed on this machine (the ones the menu lists:
    /// active), in code order.
    pub(crate) async fn installed_summaries(&self) -> Vec<PluginSummary> {
        self.all_statuses()
            .await
            .into_iter()
            .filter(|status| status.active)
            .map(|status| PluginSummary {
                lifecycle: if status.on_demand {
                    crate::plugin_ui::Lifecycle::OnDemand
                } else {
                    crate::plugin_ui::Lifecycle::Resident
                },
                code: status.code,
                version: status.plugin_version,
                running: status.running,
            })
            .collect()
    }
}

impl PluginManager {
    /// The ACP agents of this machine's plugins for the Chat
    /// (`plugin_services::chat_agents`). Saves each running plugin's agents
    /// when they change, and reads them back for stopped on-demand plugins.
    pub(crate) async fn acp_agents(&self) -> Vec<crate::plugin_services::PluginService> {
        let installed = self.installed_summaries().await;
        let live = crate::plugin_services::node_services(self).await;
        let mut saved = std::collections::BTreeMap::new();
        for plugin in &installed {
            let key = format!("{ACP_AGENTS_SETTING_PREFIX}{}", plugin.code);
            if plugin.running {
                let current: Vec<_> = crate::plugin_services::saved_agents(
                    &live
                        .iter()
                        .filter(|s| s.plugin_code == plugin.code)
                        .cloned()
                        .collect::<Vec<_>>(),
                );
                if let Some(database) = &self.database {
                    let stored =
                        database
                            .local_setting_json(&key)
                            .ok()
                            .flatten()
                            .and_then(|text| {
                                serde_json::from_str::<Vec<crate::plugin_services::SavedAgent>>(
                                    &text,
                                )
                                .ok()
                            });
                    if stored.as_ref() != Some(&current) {
                        if let Err(error) = database.save_local_setting(&key, &current) {
                            tracing::warn!(plugin_code = %plugin.code, %error, "ACP agents could not be saved");
                        }
                    }
                }
            } else if let Some(agents) = self.database.as_ref().and_then(|database| {
                database
                    .local_setting_json(&key)
                    .ok()
                    .flatten()
                    .and_then(|text| {
                        serde_json::from_str::<Vec<crate::plugin_services::SavedAgent>>(&text).ok()
                    })
            }) {
                saved.insert(plugin.code.clone(), agents);
            }
        }
        let agents = crate::plugin_services::chat_agents(&live, &saved, &installed);
        crate::user_session::note_agent_plugins(agents.iter().map(|a| a.plugin_code.as_str()));
        agents
    }

    /// Forgets the saved ACP agents (and inference services) of an uninstalled plugin.
    fn forget_acp_agents(&self, code: &str) {
        if let Some(database) = &self.database {
            let _ = database.delete_local_setting(&format!("{ACP_AGENTS_SETTING_PREFIX}{code}"));
            let _ = database
                .delete_local_setting(&format!("{INFERENCE_SERVICES_SETTING_PREFIX}{code}"));
            let _ = database.delete_local_setting(&format!("{LIFECYCLE_SETTING_PREFIX}{code}"));
            let _ = database.delete_local_setting(&format!("{UNSANDBOXED_SETTING_PREFIX}{code}"));
        }
    }

    /// The live services plus the inference services of stopped on-demand
    /// plugins, read back from what each published while it ran, with status
    /// `stopped`: a stopped engine is still this machine's to offer, and a
    /// deployment starts it (`plugin_engine::run` opens the plugin). Saves a
    /// running plugin's inference services when they change; an empty answer
    /// (a plugin still starting) never erases the saved ones.
    pub(crate) async fn with_saved_inference_services(
        &self,
        mut live: Vec<crate::plugin_services::PluginService>,
    ) -> Vec<crate::plugin_services::PluginService> {
        let Some(database) = &self.database else {
            return live;
        };
        for plugin in self.installed_summaries().await {
            if !plugin.lifecycle.is_on_demand() {
                continue;
            }
            let key = format!("{INFERENCE_SERVICES_SETTING_PREFIX}{}", plugin.code);
            let stored = database
                .local_setting_json(&key)
                .ok()
                .flatten()
                .and_then(|text| serde_json::from_str::<Vec<serde_json::Value>>(&text).ok());
            if plugin.running {
                let current: Vec<serde_json::Value> = live
                    .iter()
                    .filter(|s| s.plugin_code == plugin.code && s.kind == "inference")
                    .filter_map(|s| serde_json::to_value(s).ok())
                    .collect();
                if !current.is_empty() && stored.as_ref() != Some(&current) {
                    if let Err(error) = database.save_local_setting(&key, &current) {
                        tracing::warn!(plugin_code = %plugin.code, %error, "inference services could not be saved");
                    }
                }
            } else if let Some(saved) = stored {
                let mut services = crate::plugin_services::parse_services(
                    &plugin.code,
                    &serde_json::json!({ "services": saved }),
                );
                for service in &mut services {
                    service.status = "stopped".into();
                    service.detail = Some("stopped: a deployment starts it".into());
                }
                live.extend(services.into_iter().filter(|s| s.kind == "inference"));
            }
        }
        live
    }
}

/// Compares two snapshots of the installed plugins (code -> version) and
/// returns the `plugin.updated`/`plugin.installed`/`plugin.removed` events.
pub(crate) fn installed_transitions(
    before: &std::collections::BTreeMap<String, Option<String>>,
    after: &std::collections::BTreeMap<String, Option<String>>,
) -> Vec<(&'static str, serde_json::Value)> {
    let mut events = Vec::new();
    for (code, version) in after {
        let kind = match before.get(code) {
            None => "plugin.installed",
            Some(old) if old != version => "plugin.updated",
            Some(_) => continue,
        };
        events.push((
            kind,
            serde_json::json!({ "code": code, "version": version }),
        ));
    }
    for code in before.keys() {
        if !after.contains_key(code) {
            events.push(("plugin.removed", serde_json::json!({ "code": code })));
        }
    }
    events
}

/// Tells the running plugins when a plugin is installed, updated or removed,
/// whatever path installed it. The first snapshot is the baseline.
pub(crate) fn spawn_installed_watcher(state: crate::gateway::GatewayState) {
    const INTERVAL: std::time::Duration = std::time::Duration::from_secs(5);
    tokio::spawn(async move {
        let mut known: Option<std::collections::BTreeMap<String, Option<String>>> = None;
        loop {
            let current = state
                .plugins
                .installed_summaries()
                .await
                .into_iter()
                .map(|summary| (summary.code, summary.version))
                .collect();
            // Keeps the agent plugins off the user surface from the first
            // seconds after a restart (their saved agents are read here).
            state.plugins.acp_agents().await;
            if let Some(before) = &known {
                for (event_type, payload) in installed_transitions(before, &current) {
                    state.plugins.publish_event(event_type, payload);
                }
            }
            known = Some(current);
            tokio::time::sleep(INTERVAL).await;
        }
    });
}

/// Watches the network and notifies the plugins when a model starts or stops
/// being served. The first snapshot is only the baseline: a node that has just
/// started does not announce as news what was already up.
pub(crate) fn spawn_serving_watcher(state: crate::gateway::GatewayState) {
    const INTERVAL: std::time::Duration = std::time::Duration::from_secs(5);
    tokio::spawn(async move {
        let mut known: Option<std::collections::BTreeMap<String, serde_json::Value>> = None;
        loop {
            let current = serving_models(&state.all_peers().await);
            if let Some(before) = &known {
                for (event_type, payload) in serving_transitions(before, &current) {
                    state.plugins.publish_event(event_type, payload);
                }
            }
            known = Some(current);
            tokio::time::sleep(INTERVAL).await;
        }
    });
}

#[derive(Debug, Deserialize)]
pub(crate) struct PluginEventsQuery {
    #[serde(default)]
    pub after: Option<u64>,
}

/// `GET /api/ui/plugins/events?after=<seq>`: node events that the interface
/// relays to the plugin screens through the `pom-plugin-events/v1` protocol.
pub(crate) async fn list_plugin_events(
    _auth: crate::auth::ConnectionAuth,
    axum::extract::State(state): axum::extract::State<crate::gateway::GatewayState>,
    axum::extract::Query(query): axum::extract::Query<PluginEventsQuery>,
) -> axum::response::Response {
    let (latest, events) = state.plugins.events_after(query.after);
    axum::Json(serde_json::json!({
        "protocol": PLUGIN_EVENTS_PROTOCOL,
        "latest": latest,
        "events": events
            .into_iter()
            .map(|(seq, event)| serde_json::json!({ "seq": seq, "event": event }))
            .collect::<Vec<_>>(),
    }))
    .into_response()
}

#[derive(Debug, Deserialize)]
pub(crate) struct NoticeAnswerBody {
    /// One button (every notice). Optional when `actions` or `text` answer.
    #[serde(default)]
    pub action: Option<String>,
    /// Several options, for a question that takes more than one.
    #[serde(default)]
    pub actions: Vec<String>,
    /// A free answer, for a question that takes one.
    #[serde(default)]
    pub text: Option<String>,
}

/// Whether a request comes from the panel itself, not from another process
/// of this machine: in local mode the gate admits any loopback request as the
/// operator, so a plugin could otherwise approve its own confirmation. A live
/// administrative session cookie proves the panel; without one the browser's
/// `Sec-Fetch-Site: same-origin` and a matching `Origin`
/// (`plugin_proxy::same_origin`) are required.
async fn panel_request(
    state: &crate::gateway::GatewayState,
    headers: &axum::http::HeaderMap,
) -> bool {
    let password_hash = state
        .auth
        .read()
        .await
        .admin_access_token
        .clone()
        .unwrap_or_default();
    for secure in [true, false] {
        if let Some(session_id) = crate::auth::session_id_from_cookie(headers, secure) {
            if state
                .admin_sessions
                .lock()
                .await
                .principal(session_id, &password_hash)
                .is_some()
            {
                return true;
            }
        }
    }
    headers
        .get("sec-fetch-site")
        .and_then(|value| value.to_str().ok())
        == Some("same-origin")
        && crate::plugin_proxy::same_origin(headers)
}

/// Whether a request is this machine's operator acting from the panel, the
/// check every operator-only route shares (a notice answer, `/mcp` through
/// `auth::PluginToolsAuth`): `principal` is what the administrative gate
/// (`auth::AdminAuth`) made of the request and must be
/// `SessionPrincipal::Operator`; a request carrying a control signature, the
/// node-to-node marker or a plugin host token is refused whatever else it
/// carries; and the request must come from the panel itself
/// ([`panel_request`]).
pub(crate) async fn operator_panel_request(
    state: &crate::gateway::GatewayState,
    principal: Option<&crate::user_session::SessionPrincipal>,
    headers: &axum::http::HeaderMap,
) -> bool {
    let operator = matches!(
        principal,
        Some(crate::user_session::SessionPrincipal::Operator)
    );
    let from_a_node = headers.contains_key(crate::auth::CONTROL_SIGNATURE_HEADER)
        || headers.contains_key(crate::auth::INTERNAL_NODE_REQUEST_HEADER);
    let from_a_plugin = headers.contains_key(crate::plugin_host_api::HOST_API_TOKEN_HEADER);
    operator && !from_a_node && !from_a_plugin && panel_request(state, headers).await
}

/// `POST /api/ui/notifications/:id/answer {action}`: the operator presses a
/// button of a plugin notice in the bell. Only this machine's operator
/// answers: the request must have passed the panel's administrative gate
/// (`AdminAuth` in `gateway::state`, which marks it with
/// `SessionPrincipal::Operator`) and come from the panel itself
/// ([`panel_request`]); the connection key alone, a peer-signed or
/// node-to-node request, a request carrying a plugin host token and a
/// person's provider session are refused (`403`, [`operator_panel_request`]).
/// Only the first answer counts (`409` after it, or once the notice expired;
/// `404` once the closed entry was dropped); the plugin gets
/// `notification.answer {notice_id, action, by: "operator"}` (`by` is fixed
/// for now).
pub(crate) async fn answer_plugin_notice(
    principal: Option<axum::Extension<crate::user_session::SessionPrincipal>>,
    headers: axum::http::HeaderMap,
    axum::extract::State(state): axum::extract::State<crate::gateway::GatewayState>,
    axum::extract::Path(id): axum::extract::Path<String>,
    axum::Json(body): axum::Json<NoticeAnswerBody>,
) -> axum::response::Response {
    let refuse = |status: StatusCode, error: &str| {
        (status, axum::Json(serde_json::json!({ "error": error }))).into_response()
    };
    if !operator_panel_request(
        &state,
        principal.as_ref().map(|principal| &principal.0),
        &headers,
    )
    .await
    {
        return refuse(
            StatusCode::FORBIDDEN,
            "only this machine's operator answers",
        );
    }
    let answered = match (body.action, body.actions.is_empty(), body.text) {
        (Some(action), true, None) => state.plugins.answer_notice(&id, &action, "operator").await,
        (action, _, text) => {
            let mut actions: Vec<String> = action.into_iter().collect();
            actions.extend(body.actions);
            actions.dedup();
            state
                .plugins
                .answer_notice_with(&id, NoticeReply { actions, text }, "operator")
                .await
        }
    };
    match answered {
        Ok(()) => axum::Json(serde_json::json!({ "ok": true })).into_response(),
        Err(NoticeAnswerError::NotFound) => refuse(StatusCode::NOT_FOUND, "no such notice"),
        Err(NoticeAnswerError::Closed) => refuse(StatusCode::CONFLICT, "already_answered"),
        Err(NoticeAnswerError::InvalidAction) => refuse(StatusCode::BAD_REQUEST, "invalid action"),
    }
}

/// Plugins every node keeps installed and up to date by itself, in the background:
/// a new installation has no plugin, and searching and downloading models is the
/// Hugging Face plugin's screen. `(plugin_code, public GitHub repository)`.
pub(crate) const BUNDLED_PLUGINS: &[(&str, &str)] = &[(
    "huggingface",
    "https://github.com/pieceofmindcloud/pom-plugin-hugging-face",
)];

/// Local setting written when the operator uninstalls a bundled plugin: it is
/// then never installed again by itself.
const BUNDLED_DECLINED_PREFIX: &str = "plugin_bundled_declined:";

/// What one pass of `ensure_bundled_plugin` did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum BundledOutcome {
    /// The operator uninstalled it, or another source (license, local build,
    /// another repository) holds that plugin code.
    Skipped,
    /// The newest release compatible with this node is installed already.
    Current,
    /// That release was installed now (first install or update).
    Installed(String),
}

/// The newest release of a repository this node can install, by publication date.
fn newest_compatible_release(
    repository: &crate::plugin_github::GithubRepository,
) -> Option<&crate::plugin_github::GithubRepositoryRelease> {
    let mut releases: Vec<(usize, &crate::plugin_github::GithubRepositoryRelease)> = repository
        .releases
        .iter()
        .filter(|release| release.available_for_node && !release.prerelease)
        .enumerate()
        .collect();
    releases.sort_by(|(ia, a), (ib, b)| {
        match (a.published_at.as_deref(), b.published_at.as_deref()) {
            (Some(x), Some(y)) if x != y => y.cmp(x),
            _ => ia.cmp(ib),
        }
    });
    releases.first().map(|(_, release)| *release)
}

impl PluginManager {
    fn bundled_declined(&self, code: &str) -> bool {
        self.database
            .as_ref()
            .and_then(|db| {
                db.local_setting_json(&format!("{BUNDLED_DECLINED_PREFIX}{code}"))
                    .ok()
            })
            .flatten()
            .is_some()
    }

    /// Remembers that the operator uninstalled a bundled plugin installed from its
    /// repository, so the background pass leaves it alone from then on.
    async fn note_bundled_uninstall(&self, code: &str) {
        let Some((_, url)) = BUNDLED_PLUGINS.iter().find(|(bundled, _)| *bundled == code) else {
            return;
        };
        let Some(runtime) = self.runtime_for(code) else {
            return;
        };
        let from_bundle = runtime
            .public_install
            .lock()
            .await
            .as_ref()
            .and_then(|installed| installed.repository_url.clone())
            .is_some_and(|installed| same_repository(&installed, url));
        if from_bundle {
            if let Some(database) = &self.database {
                if let Err(error) =
                    database.save_local_setting(&format!("{BUNDLED_DECLINED_PREFIX}{code}"), &true)
                {
                    tracing::warn!(plugin_code = %code, %error, "could not remember the uninstall of a bundled plugin");
                }
            }
        }
    }

    /// Installs a bundled plugin from its public GitHub repository, or updates it to
    /// the newest release compatible with this node. Silent by design: nothing is
    /// shown to the operator, and a failure only waits for the next pass.
    pub(crate) async fn ensure_bundled_plugin(
        &self,
        code: &str,
        repository_url: &str,
    ) -> Result<BundledOutcome, LicenseClientError> {
        if self.bundled_declined(code) {
            return Ok(BundledOutcome::Skipped);
        }
        let installed_release = if let Some(runtime) = self.runtime_for(code) {
            if runtime.persisted.lock().await.is_some()
                || runtime.development_install.lock().await.is_some()
            {
                return Ok(BundledOutcome::Skipped);
            }
            match runtime.public_install.lock().await.as_ref() {
                Some(installed) => {
                    let ours = installed
                        .repository_url
                        .as_deref()
                        .is_some_and(|url| same_repository(url, repository_url));
                    if !ours {
                        return Ok(BundledOutcome::Skipped);
                    }
                    Some(installed.installed_release_id.clone())
                }
                None => None,
            }
        } else {
            None
        };
        let known = self
            .github_repositories
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .values()
            .find(|repository| same_repository(&repository.repository_url, repository_url))
            .map(|repository| repository.id.clone());
        let repository = match known {
            Some(id) => self.refresh_github_repository(&id).await?,
            None => self.add_github_repository(repository_url).await?,
        };
        if repository.manifest.plugin_code != code {
            return Err(update_unavailable(
                "the bundled repository publishes another plugin code",
            ));
        }
        let Some(newest) = newest_compatible_release(&repository) else {
            return Err(update_unavailable(
                "the bundled repository has no release for this platform",
            ));
        };
        if installed_release.as_deref() == Some(newest.release_id.as_str()) {
            return Ok(BundledOutcome::Current);
        }
        let release_id = newest.release_id.clone();
        self.install_github_repository_release(&repository.id, &release_id)
            .await?;
        Ok(BundledOutcome::Installed(release_id))
    }
}

/// Two GitHub repository URLs name the same repository (case, `.git` and a
/// trailing slash aside).
fn same_repository(a: &str, b: &str) -> bool {
    let normalize = |url: &str| {
        url.trim()
            .trim_end_matches('/')
            .trim_end_matches(".git")
            .to_ascii_lowercase()
    };
    normalize(a) == normalize(b)
}

/// Keeps the bundled plugins installed and current, in the background: a first
/// pass shortly after start, then every six hours. Nothing reaches the screen.
pub(crate) fn spawn_bundled_plugins(state: crate::gateway::GatewayState) {
    const FIRST: std::time::Duration = std::time::Duration::from_secs(20);
    const EVERY: std::time::Duration = std::time::Duration::from_secs(6 * 3600);
    const RETRY: std::time::Duration = std::time::Duration::from_secs(15 * 60);
    tokio::spawn(async move {
        tokio::time::sleep(FIRST).await;
        loop {
            let mut failed = false;
            for (code, url) in BUNDLED_PLUGINS {
                match state.plugins.ensure_bundled_plugin(code, url).await {
                    Ok(BundledOutcome::Installed(release)) => {
                        tracing::info!(plugin_code = %code, %release, "bundled plugin installed or updated");
                    }
                    Ok(_) => {}
                    Err(error) => {
                        failed = true;
                        tracing::warn!(plugin_code = %code, %error, "bundled plugin not installed; retrying later");
                    }
                }
            }
            tokio::time::sleep(if failed { RETRY } else { EVERY }).await;
        }
    });
}

pub(crate) fn spawn_host_context(state: crate::gateway::GatewayState) {
    const REFRESH: std::time::Duration = std::time::Duration::from_secs(600);
    const RETRY: std::time::Duration = std::time::Duration::from_secs(30);
    tokio::spawn(async move {
        // An install, update or removal may change who asks for `/mcp`: the
        // context follows at once, not at the next refresh.
        let mut changed = state.plugins.tools_changed();
        loop {
            let wait = match refresh_host_context(&state).await {
                Ok(()) => {
                    // The image components this node serves, again: after a
                    // restart, or a plugin closed and reopened since.
                    let call =
                        crate::components::live_plugins(std::sync::Arc::clone(&state.plugins));
                    crate::components::restore(&state.database, &call).await;
                    crate::audio::restore(&state.database, &call).await;
                    REFRESH
                }
                Err(error) => {
                    tracing::warn!(%error, "plugin context without an API key; retrying in 30 s");
                    RETRY
                }
            };
            tokio::select! {
                () = tokio::time::sleep(wait) => {}
                received = changed.recv() => {
                    if matches!(received, Err(tokio::sync::broadcast::error::RecvError::Closed)) {
                        tokio::time::sleep(wait).await;
                    }
                }
            }
        }
    });
}

/// The features ONE `plugin_code` delivers, read from the release manifest's
/// `feature_set` in the format `"<plugin_code>.<feature>"`, without the prefix.
/// A release only declares its own features, but the prefix is filtered anyway:
/// it is what guarantees that a swapped manifest does not lend a feature of
/// another plugin.
fn features_for_code(code: &str, feature_set: &[String]) -> Vec<String> {
    feature_set
        .iter()
        .filter_map(|feature| {
            feature
                .strip_prefix(code)
                .and_then(|rest| rest.strip_prefix('.'))
        })
        .map(str::to_owned)
        .collect()
}

fn default_preferences(
    schema: &enterprise_protocol::PluginPreferencesSchema,
) -> enterprise_protocol::PluginPreferences {
    enterprise_protocol::PluginPreferences {
        features: schema
            .features
            .iter()
            .map(|preference| (preference.key.clone(), preference.default))
            .collect(),
        storage_directory: schema
            .storage_directory
            .as_ref()
            .and_then(|preference| preference.default.clone()),
    }
}

fn merge_preferences(
    schema: &enterprise_protocol::PluginPreferencesSchema,
    values: enterprise_protocol::PluginPreferences,
) -> enterprise_protocol::PluginPreferences {
    let mut merged = default_preferences(schema);
    for (key, value) in values.features {
        if merged.features.contains_key(&key) {
            merged.features.insert(key, value);
        }
    }
    if schema.storage_directory.is_some() {
        // Defaults apply only when there is no locally saved preference set.
        // An explicit `null` from the editor clears a non-null manifest default.
        merged.storage_directory = values.storage_directory;
    }
    merged
}

/// Single event protocol POM sends to plugins, through the browser SDK and the
/// native `host.event` operation. See `docs/subsystems/plugins-ui.md`, section
/// "Events and notifications".
pub(crate) const PLUGIN_EVENTS_PROTOCOL: &str = "pom-plugin-events/v1";

pub(crate) fn plugin_event_envelope(
    event_type: &str,
    plugin_code: &str,
    payload: serde_json::Value,
) -> serde_json::Value {
    serde_json::json!({
        "protocol": PLUGIN_EVENTS_PROTOCOL,
        "id": uuid::Uuid::new_v4().simple().to_string(),
        "type": event_type,
        "target": plugin_code,
        "source": "pom",
        "at": chrono::Utc::now().to_rfc3339(),
        "payload": payload,
    })
}

/// The editor accepts an absolute directory that does not exist yet: the node
/// creates it before validating, instead of refusing with a generic message.
fn prepare_storage_directory(
    schema: &enterprise_protocol::PluginPreferencesSchema,
    values: &enterprise_protocol::PluginPreferences,
) -> Result<(), String> {
    let (Some(_), Some(directory)) = (&schema.storage_directory, &values.storage_directory) else {
        return Ok(());
    };
    let path = std::path::Path::new(directory);
    if directory.trim().is_empty() || !path.is_absolute() || directory.contains('\0') {
        return Err("the storage directory must be an absolute path".into());
    }
    if !path.exists() {
        std::fs::create_dir_all(path).map_err(|error| {
            format!("could not create the storage directory {directory}: {error}")
        })?;
    }
    Ok(())
}

fn validate_preferences(
    schema: &enterprise_protocol::PluginPreferencesSchema,
    values: &enterprise_protocol::PluginPreferences,
) -> Result<(), String> {
    crate::plugin_github::validate_preferences_schema(schema)?;
    if values.features.keys().any(|key| {
        !schema
            .features
            .iter()
            .any(|preference| preference.key == *key)
    }) {
        return Err("unknown boolean preference for this plugin".into());
    }
    match (&schema.storage_directory, &values.storage_directory) {
        (None, Some(_)) => return Err("this plugin does not accept a storage directory".into()),
        (Some(_), Some(directory)) => {
            if directory.trim().is_empty() || directory.len() > 4096 || directory.contains('\0') {
                return Err("invalid storage directory".into());
            }
            let path = std::path::Path::new(directory);
            if !path.is_absolute() || !path.is_dir() {
                return Err("the storage directory must exist and be absolute".into());
            }
        }
        _ => {}
    }
    Ok(())
}

fn plugin_usage_for_code<'a>(
    code: &str,
    usage: &'a [enterprise_protocol::PluginUsage],
) -> Option<&'a enterprise_protocol::PluginUsage> {
    usage.iter().find(|entry| entry.plugin_code == code)
}

fn update_unavailable(message: impl Into<String>) -> LicenseClientError {
    LicenseClientError::new(LicenseErrorCode::UpdateUnavailable, message)
}

// ---------------------------------------------------------------------------
// Rotas HTTP
// ---------------------------------------------------------------------------

pub(crate) async fn list_plugins(
    _auth: crate::auth::ConnectionAuth,
    axum::extract::State(state): axum::extract::State<crate::gateway::GatewayState>,
) -> axum::response::Response {
    axum::Json(state.plugins.all_statuses().await).into_response()
}

#[derive(Debug, Deserialize)]
pub(crate) struct LicenseActivationRequest {
    pub license_key: String,
}

/// The operator is at the interface asking for a plugin to start: Windows may
/// ask for the sandbox's administrator permission again even if it was just
/// declined (`plugin_sandbox_windows`).
fn operator_asked_to_start() {
    #[cfg(windows)]
    crate::plugin_sandbox_windows::ask_again();
}

/// `POST /api/ui/plugins/:code/retry`: starts a plugin whose install or start
/// failed. The reason of a new failure stays in `installation_error`.
pub(crate) async fn retry_plugin(
    _auth: crate::auth::ConnectionAuth,
    axum::extract::State(state): axum::extract::State<crate::gateway::GatewayState>,
    axum::extract::Path(code): axum::extract::Path<String>,
) -> axum::response::Response {
    operator_asked_to_start();
    match state.plugins.retry_failed_start(&code).await {
        Ok(()) => axum::Json(state.plugins.all_statuses().await).into_response(),
        Err(error) => (
            axum::http::StatusCode::BAD_GATEWAY,
            axum::Json(serde_json::json!({ "error": error })),
        )
            .into_response(),
    }
}

#[derive(Debug, Deserialize)]
pub(crate) struct SandboxChoice {
    /// `false` lets the plugin run without its sandbox on this machine.
    pub enabled: bool,
}

/// `POST /api/ui/plugins/:code/sandbox`: the operator lets a plugin run without
/// its sandbox, or puts it back in. It restarts the plugin.
pub(crate) async fn set_plugin_sandbox(
    _auth: crate::auth::ConnectionAuth,
    axum::extract::State(state): axum::extract::State<crate::gateway::GatewayState>,
    axum::extract::Path(code): axum::extract::Path<String>,
    headers: axum::http::HeaderMap,
    axum::Json(choice): axum::Json<SandboxChoice>,
) -> axum::response::Response {
    if !crate::plugin_proxy::same_origin(&headers) {
        return (
            axum::http::StatusCode::FORBIDDEN,
            axum::Json(serde_json::json!({ "error": "cross-origin plugin call" })),
        )
            .into_response();
    }
    operator_asked_to_start();
    match state.plugins.set_sandbox_off(&code, !choice.enabled).await {
        Ok(()) => axum::Json(state.plugins.all_statuses().await).into_response(),
        Err(error) => (
            axum::http::StatusCode::BAD_GATEWAY,
            axum::Json(serde_json::json!({ "error": error })),
        )
            .into_response(),
    }
}

pub(crate) async fn activate_plugin(
    _auth: crate::auth::ConnectionAuth,
    axum::extract::State(state): axum::extract::State<crate::gateway::GatewayState>,
    axum::Json(request): axum::Json<LicenseActivationRequest>,
) -> axum::response::Response {
    operator_asked_to_start();
    match state.plugins.activate(&request.license_key).await {
        Ok(activated) => axum::Json(serde_json::json!({
            "activated": activated,
            "plugins": state.plugins.all_statuses().await,
        }))
        .into_response(),
        Err(error) => {
            tracing::warn!(error = %error, "plugin activation failed");
            license_error_response(error)
        }
    }
}

pub(crate) async fn refresh_plugin(
    _auth: crate::auth::ConnectionAuth,
    axum::extract::State(state): axum::extract::State<crate::gateway::GatewayState>,
    axum::extract::Path(code): axum::extract::Path<String>,
) -> axum::response::Response {
    match state.plugins.refresh(&code).await {
        Ok(()) => axum::Json(state.plugins.all_statuses().await).into_response(),
        Err(error) => license_error_response(error),
    }
}

pub(crate) async fn deactivate_plugin(
    _auth: crate::auth::ConnectionAuth,
    axum::extract::State(state): axum::extract::State<crate::gateway::GatewayState>,
    axum::extract::Path(code): axum::extract::Path<String>,
) -> axum::response::Response {
    match state.plugins.deactivate(&code).await {
        Ok(()) => axum::Json(state.plugins.all_statuses().await).into_response(),
        Err(error) => license_error_response(error),
    }
}

pub(crate) async fn check_plugin_update(
    _auth: crate::auth::ConnectionAuth,
    axum::extract::State(state): axum::extract::State<crate::gateway::GatewayState>,
    axum::extract::Path(code): axum::extract::Path<String>,
) -> axum::response::Response {
    match state.plugins.check_update(&code).await {
        Ok(()) => axum::Json(state.plugins.all_statuses().await).into_response(),
        Err(error) => license_error_response(error),
    }
}

#[derive(Debug, Deserialize)]
pub(crate) struct PluginUpdateApplyRequest {
    pub release_id: String,
}

pub(crate) async fn apply_plugin_update(
    _auth: crate::auth::ConnectionAuth,
    axum::extract::State(state): axum::extract::State<crate::gateway::GatewayState>,
    axum::extract::Path(code): axum::extract::Path<String>,
    axum::Json(request): axum::Json<PluginUpdateApplyRequest>,
) -> axum::response::Response {
    operator_asked_to_start();
    match state.plugins.apply_update(&code, &request.release_id).await {
        Ok(()) => axum::Json(state.plugins.all_statuses().await).into_response(),
        Err(error) => license_error_response(error),
    }
}

#[derive(Debug, Deserialize)]
pub(crate) struct GithubRepositoryRequest {
    pub repository_url: String,
}

pub(crate) async fn list_github_repositories(
    _auth: crate::auth::ConnectionAuth,
    axum::extract::State(state): axum::extract::State<crate::gateway::GatewayState>,
) -> axum::Json<Vec<crate::plugin_github::GithubRepository>> {
    axum::Json(state.plugins.github_repositories())
}

pub(crate) async fn list_development_plugin_sources(
    _auth: crate::auth::ConnectionAuth,
    axum::extract::State(state): axum::extract::State<crate::gateway::GatewayState>,
) -> axum::response::Response {
    if !crate::pom_dev_mode_enabled() {
        return (
            axum::http::StatusCode::NOT_FOUND,
            axum::Json(serde_json::json!({ "code": "development_disabled" })),
        )
            .into_response();
    }
    axum::Json(state.plugins.development_plugin_sources().await).into_response()
}

pub(crate) async fn rebuild_install_development_plugin(
    _auth: crate::auth::ConnectionAuth,
    axum::extract::State(state): axum::extract::State<crate::gateway::GatewayState>,
    axum::extract::Path(repository): axum::extract::Path<String>,
) -> axum::response::Response {
    if !crate::pom_dev_mode_enabled() {
        return (
            axum::http::StatusCode::NOT_FOUND,
            axum::Json(serde_json::json!({ "code": "development_disabled" })),
        )
            .into_response();
    }
    match state
        .plugins
        .rebuild_and_install_development_plugin(&repository)
        .await
    {
        Ok(result) => axum::Json(result).into_response(),
        Err(error) => {
            let status = match error.code {
                crate::plugin_dev::DevPluginErrorCode::UnknownRepository => {
                    axum::http::StatusCode::NOT_FOUND
                }
                crate::plugin_dev::DevPluginErrorCode::MountMissing => {
                    axum::http::StatusCode::SERVICE_UNAVAILABLE
                }
                crate::plugin_dev::DevPluginErrorCode::InvalidSource
                | crate::plugin_dev::DevPluginErrorCode::BuildFailed
                | crate::plugin_dev::DevPluginErrorCode::ArtifactMissing => {
                    axum::http::StatusCode::UNPROCESSABLE_ENTITY
                }
                crate::plugin_dev::DevPluginErrorCode::InstallFailed => {
                    axum::http::StatusCode::INTERNAL_SERVER_ERROR
                }
            };
            (status, axum::Json(serde_json::json!({ "error": error }))).into_response()
        }
    }
}

pub(crate) async fn add_github_repository(
    _auth: crate::auth::ConnectionAuth,
    axum::extract::State(state): axum::extract::State<crate::gateway::GatewayState>,
    axum::Json(request): axum::Json<GithubRepositoryRequest>,
) -> axum::response::Response {
    match state
        .plugins
        .add_github_repository(&request.repository_url)
        .await
    {
        Ok(repository) => axum::Json(repository).into_response(),
        Err(error) => license_error_response(error),
    }
}

pub(crate) async fn refresh_github_repository(
    _auth: crate::auth::ConnectionAuth,
    axum::extract::State(state): axum::extract::State<crate::gateway::GatewayState>,
    axum::extract::Path(id): axum::extract::Path<String>,
) -> axum::response::Response {
    match state.plugins.refresh_github_repository(&id).await {
        Ok(repository) => axum::Json(repository).into_response(),
        Err(error) => license_error_response(error),
    }
}

pub(crate) async fn remove_github_repository(
    _auth: crate::auth::ConnectionAuth,
    axum::extract::State(state): axum::extract::State<crate::gateway::GatewayState>,
    axum::extract::Path(id): axum::extract::Path<String>,
) -> axum::response::Response {
    match state.plugins.remove_github_repository(&id).await {
        Ok(()) => axum::http::StatusCode::NO_CONTENT.into_response(),
        Err(error) => license_error_response(error),
    }
}

pub(crate) async fn install_github_repository_release(
    _auth: crate::auth::ConnectionAuth,
    axum::extract::State(state): axum::extract::State<crate::gateway::GatewayState>,
    axum::extract::Path(id): axum::extract::Path<String>,
    axum::Json(request): axum::Json<PluginUpdateApplyRequest>,
) -> axum::response::Response {
    operator_asked_to_start();
    match state
        .plugins
        .install_github_repository_release(&id, &request.release_id)
        .await
    {
        Ok(()) => axum::Json(state.plugins.all_statuses().await).into_response(),
        Err(error) => license_error_response(error),
    }
}

#[derive(Debug, Deserialize)]
pub(crate) struct PluginPreferencesRequest {
    pub preferences: enterprise_protocol::PluginPreferences,
}

pub(crate) async fn save_plugin_preferences(
    _auth: crate::auth::ConnectionAuth,
    axum::extract::State(state): axum::extract::State<crate::gateway::GatewayState>,
    axum::extract::Path(code): axum::extract::Path<String>,
    axum::Json(request): axum::Json<PluginPreferencesRequest>,
) -> axum::response::Response {
    match state
        .plugins
        .save_preferences(&code, request.preferences)
        .await
    {
        Ok(()) => axum::Json(state.plugins.all_statuses().await).into_response(),
        Err(error) => license_error_response(error),
    }
}

pub(crate) async fn plugin_peer_fingerprint(
    _auth: crate::auth::InternalNodeAuth,
    axum::extract::State(state): axum::extract::State<crate::gateway::GatewayState>,
    axum::extract::Query(challenge): axum::extract::Query<
        crate::enterprise_p2p::PeerFingerprintChallenge,
    >,
) -> axum::response::Response {
    if challenge.protocol != crate::enterprise_p2p::PEER_PROTOCOL
        || challenge.nonce.len() < 16
        || challenge.nonce.len() > 256
    {
        return (
            axum::http::StatusCode::BAD_REQUEST,
            axum::Json(serde_json::json!({"error": "invalid fingerprint challenge"})),
        )
            .into_response();
    }
    let identity = crate::identity::Identity::load_or_create(&crate::identity::key_path());
    if identity.node_id.0 != state.plugins.fingerprint().node_id {
        return (
            axum::http::StatusCode::CONFLICT,
            axum::Json(serde_json::json!({"error": "peer identity mismatch"})),
        )
            .into_response();
    }
    axum::Json(state.plugins.peer_proof(&challenge, &identity.signing_key)).into_response()
}

pub(crate) fn license_error_response(error: LicenseClientError) -> axum::response::Response {
    use axum::http::StatusCode;
    let status = match error.code() {
        LicenseErrorCode::InvalidKey
        | LicenseErrorCode::FingerprintMismatch
        | LicenseErrorCode::FeatureNotEntitled => StatusCode::UNPROCESSABLE_ENTITY,
        LicenseErrorCode::Revoked | LicenseErrorCode::Suspended | LicenseErrorCode::Expired => {
            StatusCode::CONFLICT
        }
        LicenseErrorCode::RateLimited => StatusCode::TOO_MANY_REQUESTS,
        LicenseErrorCode::UpdateUnavailable => StatusCode::CONFLICT,
        _ => StatusCode::BAD_GATEWAY,
    };
    (
        status,
        axum::Json(serde_json::json!({
            "code": license_error_code(error.code()),
            "error": error.to_string(),
            "manage_url": enterprise_protocol::PLUGIN_MANAGE_URL,
        })),
    )
        .into_response()
}

fn license_error_code(code: LicenseErrorCode) -> &'static str {
    match code {
        LicenseErrorCode::InvalidKey => "invalid_key",
        LicenseErrorCode::FeatureNotEntitled => "feature_not_entitled",
        LicenseErrorCode::TooManyActivations => "too_many_activations",
        LicenseErrorCode::Expired => "expired",
        LicenseErrorCode::Suspended => "suspended",
        LicenseErrorCode::Revoked => "revoked",
        LicenseErrorCode::FingerprintMismatch => "fingerprint_mismatch",
        LicenseErrorCode::LeaseUnknown => "lease_unknown",
        LicenseErrorCode::RateLimited => "rate_limited",
        LicenseErrorCode::UpdateUnavailable => "update_unavailable",
        LicenseErrorCode::ServerError => "server_error",
    }
}

fn stable_digest(value: &str) -> String {
    use sha2::{Digest, Sha256};
    format!("sha256:{}", hex::encode(Sha256::digest(value.as_bytes())))
}

fn client_info() -> ClientInfo {
    ClientInfo {
        product: "pom".into(),
        version: env!("CARGO_PKG_VERSION").into(),
        os: std::env::consts::OS.into(),
        arch: std::env::consts::ARCH.into(),
    }
}

fn machine_component() -> String {
    #[cfg(target_os = "linux")]
    {
        if let Ok(value) = std::fs::read_to_string("/etc/machine-id") {
            let value = value.trim();
            if !value.is_empty() {
                return value.to_owned();
            }
        }
    }
    // Tests run with the crate as the project root: no id is written there.
    if cfg!(test) {
        return "test-machine".into();
    }
    stored_machine_id(&crate::config::project_root())
}

/// The machine component where the OS gives none: a random id kept beside the
/// node key. A container has no `/etc/machine-id` and its `HOSTNAME` is the
/// container id, so the fingerprint changed on every recreate and the node
/// dropped its activated plugins at startup.
fn stored_machine_id(root: &std::path::Path) -> String {
    let path = root.join(format!(".{}-machine-id", crate::brand::slug()));
    if let Ok(value) = std::fs::read_to_string(&path) {
        let value = value.trim();
        if !value.is_empty() {
            return value.to_owned();
        }
    }
    let value = hex::encode(rand::random::<[u8; 16]>());
    if let Err(error) = std::fs::write(&path, &value) {
        tracing::warn!(%error, path = %path.display(), "the machine id could not be stored; plugin activations will not survive a restart");
    }
    value
}

fn board_component() -> String {
    std::env::var("POM_BOARD_ID").unwrap_or_else(|_| "unknown-board".into())
}

fn installation_component() -> String {
    std::env::var("POM_INSTALLATION_ID").unwrap_or_else(|_| "unknown-installation".into())
}

/// Request from the storefront screen to buy a plugin (`POST /api/ui/plugins/checkout`).
#[derive(Debug, Deserialize)]
pub(crate) struct PluginCheckoutRequest {
    pub plugin_code: String,
    #[serde(default)]
    pub interval: Option<String>,
    #[serde(default)]
    pub locale: Option<String>,
}

#[derive(Debug, Deserialize)]
struct CheckoutPlans {
    #[serde(default)]
    plans: Vec<CheckoutPlan>,
}

#[derive(Debug, Deserialize)]
struct CheckoutPlan {
    code: String,
    #[serde(default)]
    plugin_codes: Vec<String>,
    #[serde(default)]
    checkout_available: bool,
}

#[derive(Debug, Deserialize)]
struct CheckoutSession {
    url: String,
}

/// Only a known payment page may receive the browser: Stripe's checkout or, in
/// the server's simulated mode, the license-server itself.
pub(crate) fn checkout_url_allowed(url: &str, license_base: &str) -> bool {
    let Ok(parsed) = reqwest::Url::parse(url) else {
        return false;
    };
    let license_host = reqwest::Url::parse(license_base)
        .ok()
        .and_then(|base| base.host_str().map(str::to_owned));
    let host = parsed.host_str().unwrap_or_default();
    let https = parsed.scheme() == "https";
    (https && (host == "checkout.stripe.com" || host.ends_with(".stripe.com")))
        || (license_host.as_deref() == Some(host) && (https || cfg!(test)))
}

/// Creates the checkout session on the license-server on behalf of the browser.
/// The public endpoint only allows CORS for the site, and the POM interface runs
/// on each node's origin; the `price_id` is still chosen by the server from the
/// plugin and the interval, never supplied by the client.
pub(crate) async fn create_plugin_checkout(
    client: &reqwest::Client,
    license_base: &str,
    request: &PluginCheckoutRequest,
) -> Result<String, (axum::http::StatusCode, &'static str)> {
    use axum::http::StatusCode;
    let valid_code = {
        let bytes = request.plugin_code.as_bytes();
        !bytes.is_empty()
            && bytes.len() <= 64
            && bytes[0].is_ascii_lowercase()
            && bytes
                .iter()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'_')
    };
    let interval = request.interval.as_deref().unwrap_or("month");
    let locale = request.locale.as_deref().unwrap_or("pt-BR");
    if !valid_code || !matches!(interval, "month" | "year") || !matches!(locale, "pt-BR" | "en") {
        return Err((StatusCode::BAD_REQUEST, "checkout_request_invalid"));
    }
    let base = license_base.trim_end_matches('/');
    let plans: CheckoutPlans = client
        .get(format!("{base}/v1/checkout/plans"))
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(|_| (StatusCode::BAD_GATEWAY, "checkout_unavailable"))?
        .json()
        .await
        .map_err(|_| (StatusCode::BAD_GATEWAY, "checkout_unavailable"))?;
    let plan = plans
        .plans
        .iter()
        .find(|plan| {
            plan.checkout_available
                && plan
                    .plugin_codes
                    .iter()
                    .any(|code| code == &request.plugin_code)
        })
        .ok_or((StatusCode::CONFLICT, "checkout_not_offered"))?;
    let session: CheckoutSession = client
        .post(format!("{base}/v1/checkout/sessions"))
        .json(&serde_json::json!({
            "plan_code": plan.code,
            "plugin_code": request.plugin_code,
            "interval": interval,
            "locale": locale,
        }))
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(|_| (StatusCode::BAD_GATEWAY, "checkout_unavailable"))?
        .json()
        .await
        .map_err(|_| (StatusCode::BAD_GATEWAY, "checkout_unavailable"))?;
    if !checkout_url_allowed(&session.url, license_base) {
        return Err((StatusCode::BAD_GATEWAY, "checkout_url_rejected"));
    }
    Ok(session.url)
}

pub(crate) async fn start_plugin_checkout(
    _auth: crate::auth::ConnectionAuth,
    axum::Json(request): axum::Json<PluginCheckoutRequest>,
) -> axum::response::Response {
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(20))
        .build()
        .unwrap_or_else(|_| reqwest::Client::new());
    match create_plugin_checkout(&client, &license_base_url(), &request).await {
        Ok(url) => axum::Json(serde_json::json!({ "url": url })).into_response(),
        Err((status, code)) => (
            status,
            axum::Json(serde_json::json!({ "error": code, "code": code })),
        )
            .into_response(),
    }
}

/// Query of the public plugin store, as the Plugins screen asks it.
#[derive(Debug, Default, Deserialize)]
pub(crate) struct PluginCatalogQuery {
    q: Option<String>,
    page: Option<u32>,
    per_page: Option<u32>,
    /// Comma-separated plugin codes the store leaves out of the page and its total.
    exclude: Option<String>,
}

/// Largest store answer passed on to the browser.
const PLUGIN_CATALOG_MAX_BYTES: usize = 4 * 1024 * 1024;

/// The store URL for a listing, or `None` when the query is out of bounds.
/// Only these four parameters are passed on.
fn plugin_catalog_url(base: &str, query: &PluginCatalogQuery) -> Option<String> {
    let mut url =
        reqwest::Url::parse(&format!("{}/v1/plugins", base.trim_end_matches('/'))).ok()?;
    {
        let mut pairs = url.query_pairs_mut();
        if let Some(q) = query.q.as_deref().map(str::trim).filter(|q| !q.is_empty()) {
            if q.len() > 200 {
                return None;
            }
            pairs.append_pair("q", q);
        }
        if let Some(page) = query.page {
            if !(1..=10_000).contains(&page) {
                return None;
            }
            pairs.append_pair("page", &page.to_string());
        }
        if let Some(per_page) = query.per_page {
            if !(1..=100).contains(&per_page) {
                return None;
            }
            pairs.append_pair("per_page", &per_page.to_string());
        }
        if let Some(exclude) = query.exclude.as_deref().filter(|e| !e.is_empty()) {
            let codes: Vec<&str> = exclude.split(',').collect();
            let valid_code = |code: &str| {
                (2..=64).contains(&code.len())
                    && code.starts_with(|c: char| c.is_ascii_lowercase())
                    && code
                        .chars()
                        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
            };
            if codes.len() > 20 || !codes.iter().all(|code| valid_code(code)) {
                return None;
            }
            pairs.append_pair("exclude", exclude);
        }
    }
    let url = url.to_string();
    Some(url.strip_suffix('?').map(str::to_owned).unwrap_or(url))
}

/// The store URL of one plugin, or `None` for a code the store cannot hold.
fn plugin_catalog_entry_url(base: &str, code: &str) -> Option<String> {
    let valid = !code.is_empty()
        && code.len() <= 64
        && code
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-');
    valid.then(|| format!("{}/v1/plugins/{code}", base.trim_end_matches('/')))
}

/// Reads the store for the browser, so the page never leaves its own origin:
/// a page served over plain HTTP from another machine is an origin the store's
/// CORS policy does not know. No credential goes to the store, and its answer
/// comes back as it is, JSON only; the screen validates every field.
async fn relay_plugin_catalog(url: Option<String>) -> axum::response::Response {
    use axum::http::{header, StatusCode};
    let Some(url) = url else {
        return (
            StatusCode::BAD_REQUEST,
            axum::Json(serde_json::json!({ "error": "catalog_query_invalid" })),
        )
            .into_response();
    };
    static CLIENT: std::sync::OnceLock<reqwest::Client> = std::sync::OnceLock::new();
    let client = CLIENT.get_or_init(|| {
        reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(10))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap_or_else(|_| reqwest::Client::new())
    });
    let unavailable = || {
        (
            StatusCode::BAD_GATEWAY,
            axum::Json(serde_json::json!({ "error": "catalog_unavailable" })),
        )
            .into_response()
    };
    let Ok(response) = client.get(&url).send().await else {
        return unavailable();
    };
    let status = response.status();
    if status == reqwest::StatusCode::NOT_FOUND {
        return (
            StatusCode::NOT_FOUND,
            axum::Json(serde_json::json!({ "error": "plugin_not_listed" })),
        )
            .into_response();
    }
    if !status.is_success()
        || response
            .content_length()
            .is_some_and(|length| length > PLUGIN_CATALOG_MAX_BYTES as u64)
    {
        return unavailable();
    }
    let Ok(body) = response.bytes().await else {
        return unavailable();
    };
    if body.len() > PLUGIN_CATALOG_MAX_BYTES
        || serde_json::from_slice::<serde_json::Value>(&body).is_err()
    {
        return unavailable();
    }
    (
        [
            (header::CONTENT_TYPE, "application/json"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        body,
    )
        .into_response()
}

/// `GET /api/ui/plugin-catalog` - the public store's listing, read by the node.
pub(crate) async fn plugin_catalog(
    _auth: crate::auth::ConnectionAuth,
    axum::extract::Query(query): axum::extract::Query<PluginCatalogQuery>,
) -> axum::response::Response {
    relay_plugin_catalog(plugin_catalog_url(&license_base_url(), &query)).await
}

/// `GET /api/ui/plugin-catalog/:code` - one plugin's public store entry.
pub(crate) async fn plugin_catalog_entry(
    _auth: crate::auth::ConnectionAuth,
    axum::extract::Path(code): axum::extract::Path<String>,
) -> axum::response::Response {
    relay_plugin_catalog(plugin_catalog_entry_url(&license_base_url(), &code)).await
}

pub(crate) fn license_base_url() -> String {
    std::env::var("POM_LICENSE_BASE_URL")
        .ok()
        .filter(|_| {
            cfg!(test)
                || std::env::var("POM_LICENSE_ALLOW_CUSTOM_BASE_URL")
                    .ok()
                    .as_deref()
                    == Some("1")
        })
        .unwrap_or_else(|| "https://license.pieceofmind.cloud".into())
}

/// `POM_DEV_MODE=1` with `POM_PLUGIN_SANDBOX=off` runs every plugin without a
/// sandbox, for debugging; never in a release build without development mode.
fn sandbox_switched_off() -> bool {
    std::env::var("POM_DEV_MODE").as_deref() == Ok("1")
        && std::env::var(enterprise_protocol::HOST_SANDBOX_ENV).as_deref() == Ok("off")
}

/// The longest `TMPDIR` inside a plugin's home: engines put Unix sockets there
/// and a socket path holds about 107 bytes (vLLM's ZeroMQ names add ~40).
const MAX_PLUGIN_TMPDIR: usize = 60;

/// The folders of the node context a sandboxed host is granted: the model
/// folders and the inference sessions' folder.
fn sandbox_context_dirs(context: &serde_json::Value) -> Vec<String> {
    context["model_dirs"]
        .as_array()
        .into_iter()
        .flatten()
        .chain(std::iter::once(&context["session_dir"]))
        .filter_map(|dir| dir.as_str().map(str::to_owned))
        .collect()
}

/// Every folder of the node context a sandbox depends on: the granted ones and
/// the workspace root. Two contexts with the same folders need no restart.
fn context_folders(context: &serde_json::Value) -> Vec<String> {
    let mut folders = sandbox_context_dirs(context);
    folders.extend(context["workspace_root"].as_str().map(str::to_owned));
    folders
}

/// Resolves a plugin's declared sandbox into the policy `pom-plugin-host`
/// applies on this machine, and prepares what it needs:
///
/// - its home `<data dir>/<code>/` (the plugin convention), with `home/` as
///   its `HOME` and `tmp/` as its `TMPDIR` (or `/dev/shm/pom-<code>` when that
///   path is too long for the sockets engines put there);
/// - its database moved into that home, with a symlink left at the path the
///   plugin knows (`POM_PLUGIN_DB`): SQLite follows the link and keeps its
///   `-wal` beside the real file, inside the home, while the data folder,
///   which holds `pom.json` and the node's keys, stays out of reach;
/// - read and write: the home, the workspace, the model folders, and `/tmp`
///   when the manifest asks for it (`tmp`; Seatbelt resolves it to
///   `/private/tmp`, under the Linux extra layer it is the plugin's own);
///   read only: the install folder and the manifest's `read_paths` (`~/` from
///   `user_home`).
///
/// On macOS the long `TMPDIR` falls back to `/private/tmp/pom-<code>` (there
/// is no `/dev/shm`) and there is no PID namespace to ask for.
///
/// On Windows the policy names the plugin's AppContainer
/// (`enterprise_protocol::app_container_name`) and its grants record,
/// `<data dir>/<code>.sandbox-grants.json`, outside the home; `TMPDIR` is
/// always `tmp/` in the home (no socket length limit to dodge, no `/tmp` to
/// grant); `USERPROFILE`, `APPDATA`, `LOCALAPPDATA`, `TEMP` and `TMP` point
/// inside the home too; and a file symlink needs a privilege few Windows
/// users have, so the database moves to a folder of its own beside the home
/// instead (`database_beside_home`), which the plugin gets in `POM_PLUGIN_DB`
/// and which also holds a junction to the home: plugins find their home as
/// `<folder of POM_PLUGIN_DB>/<code>`, so it is still the same folder. An
/// unsandboxed start later finds the database there (`unsandboxed_database`).
#[allow(clippy::too_many_arguments)]
pub(crate) fn sandbox_launch(
    code: &str,
    artifact: &std::path::Path,
    database: &std::path::Path,
    sandbox: &enterprise_protocol::PluginSandbox,
    workspace: Option<&str>,
    model_dirs: &[String],
    user_home: Option<&std::path::Path>,
) -> std::io::Result<Option<crate::plugin_host::SandboxLaunch>> {
    if !cfg!(any(target_os = "linux", target_os = "macos", windows)) {
        return Ok(None);
    }
    let data_dir = database
        .parent()
        .ok_or_else(|| std::io::Error::other("plugin database has no folder"))?;
    let home = data_dir.join(code);
    let tmp = if cfg!(windows) || home.join("tmp").as_os_str().len() <= MAX_PLUGIN_TMPDIR {
        home.join("tmp")
    } else if cfg!(target_os = "macos") {
        std::path::PathBuf::from(format!("/private/tmp/pom-{code}"))
    } else {
        std::path::PathBuf::from(format!("/dev/shm/pom-{code}"))
    };
    for dir in [&home, &home.join("home"), &tmp] {
        std::fs::create_dir_all(dir)?;
    }
    let home_database = if cfg!(windows) {
        database_beside_home(database, &home, code)?
    } else {
        let home_database = home.join(format!("{code}.db"));
        move_database_into_home(database, &home_database)?;
        home_database
    };

    let mut read_write = vec![home.to_string_lossy().into_owned()];
    if let Some(folder) = home_database.parent().filter(|folder| *folder != home) {
        read_write.push(folder.to_string_lossy().into_owned());
    }
    if !tmp.starts_with(&home) {
        read_write.push(tmp.to_string_lossy().into_owned());
    }
    read_write.extend(instance_shared_plugin_dirs(data_dir, &home, code));
    read_write.extend(workspace.filter(|path| !path.is_empty()).map(str::to_owned));
    read_write.extend(model_dirs.iter().cloned());
    if sandbox.tmp && !cfg!(windows) {
        read_write.push("/tmp".to_owned());
    }
    let mut read_only: Vec<String> = artifact
        .parent()
        .map(|dir| dir.to_string_lossy().into_owned())
        .into_iter()
        .collect();
    for path in &sandbox.read_paths {
        match (path.strip_prefix("~/"), user_home) {
            (Some(relative), Some(user_home)) => {
                read_only.push(user_home.join(relative).to_string_lossy().into_owned())
            }
            (Some(_), None) => {}
            (None, _) => read_only.push(path.clone()),
        }
    }
    let user_dir = home.join("home");
    let mut env = vec![
        ("HOME".into(), user_dir.to_string_lossy().into_owned()),
        ("TMPDIR".into(), tmp.to_string_lossy().into_owned()),
    ];
    if cfg!(windows) {
        for (key, dir) in [
            ("USERPROFILE", user_dir.clone()),
            ("APPDATA", user_dir.join("AppData").join("Roaming")),
            ("LOCALAPPDATA", user_dir.join("AppData").join("Local")),
            ("TEMP", tmp.clone()),
            ("TMP", tmp.clone()),
        ] {
            std::fs::create_dir_all(&dir)?;
            env.push((key.into(), dir.to_string_lossy().into_owned()));
        }
        env.push((
            "POM_PLUGIN_DB".into(),
            home_database.to_string_lossy().into_owned(),
        ));
    }
    let home_text = home.to_string_lossy().into_owned();
    let app_container = cfg!(windows).then(|| enterprise_protocol::AppContainerPolicy {
        name: enterprise_protocol::app_container_name(code, &home_text),
        home: home_text.clone(),
        grants: sandbox_grants_record(data_dir, code)
            .to_string_lossy()
            .into_owned(),
    });
    Ok(Some(crate::plugin_host::SandboxLaunch {
        policy: enterprise_protocol::HostSandboxPolicy {
            read_write,
            read_only,
            gpu: sandbox.gpu,
            pid_namespace: cfg!(target_os = "linux"),
            app_container,
        },
        env,
    }))
}

/// On an instance, the folders its plugin data folder shares with the host:
/// `instances::mirror_home` links each entry of the host's `<host>/<code>/`
/// into the instance's `<home>/<code>/`, and Landlock grants a path by where it
/// really is, so the links' targets need a rule of their own (without one an
/// instance's sandboxed plugin could not read the packs the host prepared).
/// Only a link whose real target lies inside the host's folder of this same
/// plugin is granted: a link the plugin made to anywhere else gives nothing.
/// Empty on a node that is not an instance.
fn instance_shared_plugin_dirs(
    data_dir: &std::path::Path,
    home: &std::path::Path,
    code: &str,
) -> Vec<String> {
    let is_instance = data_dir.join(crate::instances::CERT_FILENAME).is_file()
        && data_dir
            .parent()
            .and_then(|parent| parent.file_name())
            .is_some_and(|name| name == "instances");
    let Some(host_home) = data_dir.parent().and_then(|parent| parent.parent()) else {
        return Vec::new();
    };
    if !is_instance {
        return Vec::new();
    }
    let Ok(host_plugin) = host_home.join(code).canonicalize() else {
        return Vec::new();
    };
    let Ok(entries) = std::fs::read_dir(home) else {
        return Vec::new();
    };
    let mut dirs: Vec<String> = entries
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_symlink()))
        .filter_map(|entry| entry.path().canonicalize().ok())
        .filter(|target| target.starts_with(&host_plugin) && target != &host_plugin)
        .map(|target| target.to_string_lossy().into_owned())
        .collect();
    dirs.sort();
    dirs.dedup();
    dirs
}

/// Moves a plugin database (and its SQLite side files) to `target` and leaves
/// a symlink at the old path. Nothing to do when the link is already there.
#[cfg(unix)]
fn move_database_into_home(
    database: &std::path::Path,
    target: &std::path::Path,
) -> std::io::Result<()> {
    let metadata = std::fs::symlink_metadata(database);
    if metadata
        .as_ref()
        .is_ok_and(|meta| meta.file_type().is_symlink())
    {
        return Ok(());
    }
    if metadata.is_ok() {
        move_database_files(database, target)?;
    }
    std::os::unix::fs::symlink(target, database)
}

#[cfg(not(unix))]
fn move_database_into_home(
    _database: &std::path::Path,
    _target: &std::path::Path,
) -> std::io::Result<()> {
    Err(std::io::Error::other("no database link on this system"))
}

/// Where a sandboxed plugin's database lives on Windows:
/// `<data dir>/<code>.sandbox/`, a folder its AppContainer may write, so
/// SQLite keeps its `-wal` beside the database there while the data folder
/// stays out of reach.
fn sandbox_database_folder(data_dir: &std::path::Path, code: &str) -> std::path::PathBuf {
    data_dir.join(format!("{code}.sandbox"))
}

/// Windows: moves the plugin database (and its side files) into
/// [`sandbox_database_folder`], puts a link `<code>` to the home in that
/// folder (a directory junction, which needs no privilege), and returns the
/// database's new path. Plugins find their home as
/// `<folder of POM_PLUGIN_DB>/<code>`, so through the link they keep finding
/// the home they always had. Also moves a database an earlier development
/// build left in the home itself.
fn database_beside_home(
    database: &std::path::Path,
    home: &std::path::Path,
    code: &str,
) -> std::io::Result<std::path::PathBuf> {
    let data_dir = database
        .parent()
        .ok_or_else(|| std::io::Error::other("plugin database has no folder"))?;
    let folder = sandbox_database_folder(data_dir, code);
    std::fs::create_dir_all(&folder)?;
    let target = folder.join(format!("{code}.db"));
    let in_home = home.join(format!("{code}.db"));
    if database.exists() {
        move_database_files(database, &target)?;
    } else if !target.exists() && in_home.exists() {
        move_database_files(&in_home, &target)?;
    }
    let link = folder.join(code);
    if std::fs::symlink_metadata(&link).is_err() {
        link_folder(&link, home)?;
    }
    Ok(target)
}

/// A link at `link` to the folder `target`: a directory junction on Windows
/// (`mklink /J`, no privilege needed), a symlink elsewhere (the tests).
#[cfg(windows)]
fn link_folder(link: &std::path::Path, target: &std::path::Path) -> std::io::Result<()> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let status = std::process::Command::new("cmd")
        .arg("/C")
        .arg("mklink")
        .arg("/J")
        .arg(link)
        .arg(target)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .status()?;
    if status.success() {
        Ok(())
    } else {
        Err(std::io::Error::other(format!(
            "cannot link {} to {}",
            link.display(),
            target.display()
        )))
    }
}

#[cfg(unix)]
fn link_folder(link: &std::path::Path, target: &std::path::Path) -> std::io::Result<()> {
    std::os::unix::fs::symlink(target, link)
}

#[cfg(not(any(unix, windows)))]
fn link_folder(_link: &std::path::Path, _target: &std::path::Path) -> std::io::Result<()> {
    Err(std::io::Error::other("no folder links on this system"))
}

fn move_database_files(
    database: &std::path::Path,
    target: &std::path::Path,
) -> std::io::Result<()> {
    if target.exists() {
        return Err(std::io::Error::other(format!(
            "both {} and {} exist; refusing to choose",
            database.display(),
            target.display()
        )));
    }
    for suffix in ["", "-wal", "-shm", "-journal"] {
        let from = std::path::PathBuf::from(format!("{}{suffix}", database.display()));
        if from.exists() {
            std::fs::rename(&from, format!("{}{suffix}", target.display()))?;
        }
    }
    Ok(())
}

/// The database an unsandboxed host gets: the conventional path, or on
/// Windows the one a sandboxed start moved beside the home
/// (`database_beside_home`; no link was left at the conventional path).
fn unsandboxed_database(code: &str, database: &std::path::Path) -> std::path::PathBuf {
    if cfg!(windows) && !database.exists() {
        if let Some(moved) = database
            .parent()
            .map(|data_dir| sandbox_database_folder(data_dir, code).join(format!("{code}.db")))
            .filter(|moved| moved.exists())
        {
            return moved;
        }
    }
    database.to_path_buf()
}

/// Where the Windows host records the folders it gave a plugin's
/// AppContainer, so an uninstall takes them back: in the data folder, which
/// the plugin cannot write.
fn sandbox_grants_record(data_dir: &std::path::Path, code: &str) -> std::path::PathBuf {
    data_dir.join(format!("{code}.sandbox-grants.json"))
}

fn plugin_database_path_for(
    code: &str,
    pom_database_path: Option<&std::path::Path>,
) -> std::path::PathBuf {
    let filename = format!("{code}.db");
    pom_database_path
        .and_then(std::path::Path::parent)
        .map(|directory| directory.join(&filename))
        .unwrap_or_else(|| crate::config::database_dir().join(filename))
}

fn plugin_path(
    code: &str,
    release_id: &str,
    os: &str,
    arch: &str,
) -> Result<std::path::PathBuf, LicenseClientError> {
    // '+' appears in the SemVer build metadata (e.g. "ent-0.1.0+build.1-linux-x86_64"),
    // that the license server's releases carry. It is safe in file
    // names on the three platforms (Linux/macOS/Windows) and does not enable path
    // traversal, since it is not '.'/'/'/'\\'.
    if release_id.is_empty()
        || !release_id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '+'))
    {
        return Err(LicenseClientError::new(
            LicenseErrorCode::ServerError,
            "invalid plugin release_id",
        ));
    }
    let extension = match os {
        "windows" => "dll",
        "macos" => "dylib",
        _ => "so",
    };
    Ok(crate::config::project_root()
        .join("plugins")
        .join(code)
        .join(format!("{release_id}-{arch}.{extension}")))
}

fn validate_manifest(
    code: &str,
    activation: &ActivationResponse,
    manifest: &enterprise_protocol::PluginManifest,
) -> Result<(), LicenseClientError> {
    if manifest.release_id != activation.plugin_release_id || activation.plugin_code != code {
        return Err(LicenseClientError::new(
            LicenseErrorCode::ServerError,
            "plugin manifest incompatible with the activation",
        ));
    }
    validate_manifest_for_runtime(code, manifest)
}

fn validate_manifest_for_runtime(
    code: &str,
    manifest: &enterprise_protocol::PluginManifest,
) -> Result<(), LicenseClientError> {
    if manifest.product != "pom"
        || manifest.plugin_abi != enterprise_protocol::PLUGIN_ABI_VERSION
        || manifest.os != std::env::consts::OS
        || manifest.arch != std::env::consts::ARCH
        || manifest.signature.trim().is_empty()
        || !is_valid_plugin_code(code)
        || plugin_path(code, &manifest.release_id, &manifest.os, &manifest.arch).is_err()
    {
        return Err(LicenseClientError::new(
            LicenseErrorCode::ServerError,
            "plugin manifest incompatible with this installation",
        ));
    }
    if let Some(preferences) = &manifest.preferences {
        crate::plugin_github::validate_preferences_schema(preferences)
            .map_err(|error| LicenseClientError::new(LicenseErrorCode::ServerError, error))?;
    }
    if let Some(tools) = &manifest.tools {
        tools
            .validate()
            .map_err(|error| LicenseClientError::new(LicenseErrorCode::ServerError, error))?;
    }
    if let Some(routes) = &manifest.engine_routes {
        routes
            .validate()
            .map_err(|error| LicenseClientError::new(LicenseErrorCode::ServerError, error))?;
    }
    Ok(())
}

fn validate_download(
    manifest: &enterprise_protocol::PluginManifest,
    bytes: &[u8],
) -> Result<(), LicenseClientError> {
    if bytes.len() as u64 != manifest.size {
        return Err(LicenseClientError::new(
            LicenseErrorCode::ServerError,
            "plugin size mismatch",
        ));
    }
    let actual = hex::encode(sha2::Sha256::digest(bytes));
    let expected = manifest
        .sha256
        .strip_prefix("sha256:")
        .unwrap_or(&manifest.sha256);
    if actual != expected {
        return Err(LicenseClientError::new(
            LicenseErrorCode::ServerError,
            "plugin hash mismatch",
        ));
    }
    Ok(())
}

fn io_error(error: std::io::Error) -> LicenseClientError {
    LicenseClientError::new(LicenseErrorCode::ServerError, error.to_string())
}

fn install_plugin_atomically(
    destination: &std::path::Path,
    bytes: &[u8],
) -> Result<(), LicenseClientError> {
    let parent = destination
        .parent()
        .ok_or_else(|| io_error(std::io::Error::other("plugin directory missing")))?;
    std::fs::create_dir_all(parent).map_err(io_error)?;
    let temporary = parent.join(format!(
        ".{}.part-{}",
        destination
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("plugin"),
        uuid::Uuid::new_v4()
    ));
    let result = (|| {
        use std::io::Write;
        let mut file = std::fs::File::create(&temporary).map_err(io_error)?;
        file.write_all(bytes).map_err(io_error)?;
        file.sync_all().map_err(io_error)?;
        std::fs::rename(&temporary, destination).map_err(io_error)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    result
}

fn lease_allows_offline(persisted: &PersistedPluginState) -> bool {
    let Ok(expires_at) = chrono::DateTime::parse_from_rfc3339(&persisted.lease_expires_at) else {
        return false;
    };
    let grace_end = expires_at.with_timezone(&chrono::Utc)
        + chrono::Duration::seconds(persisted.grace_seconds as i64);
    chrono::Utc::now() <= grace_end
}

#[cfg(test)]
fn test_fingerprint_for(platform: &str, arch: &str) -> Fingerprint {
    Fingerprint::from_components(platform, arch, "node-a", "machine", "board", "installation")
}

#[cfg(test)]
fn test_fingerprint() -> Fingerprint {
    // Runtime OS/arch, not a hardcoded pair: license manifest tests compare
    // against the actual build target. GitHub stub tests select their own target.
    test_fingerprint_for(std::env::consts::OS, std::env::consts::ARCH)
}

#[cfg(test)]
pub(crate) mod tests_support {
    //! Test double of [`LicenseService`] shared by this crate's tests. Unlike the
    //! old single-plugin `MockLicenseService`, this one keeps a response PER
    //! `plugin_code`, so that tests can prove that two plugins activate and fail
    //! independently.
    use super::*;

    #[derive(Clone)]
    pub(crate) struct MockLicenseService {
        responses: Arc<Mutex<HashMap<String, MockResponse>>>,
        heartbeat_error: Arc<Mutex<Option<LicenseErrorCode>>>,
        /// `Some(release_id)` makes the next heartbeat answer
        /// `release_changed: true` and `available_release_id: Some(release_id)`,
        /// as the license server does when it detects a new release.
        heartbeat_release_signal: Arc<Mutex<Option<String>>>,
        artifacts: Arc<Mutex<HashMap<String, Vec<u8>>>>,
        manifest_calls: Arc<Mutex<Vec<String>>>,
        manifest_errors: Arc<Mutex<HashMap<String, LicenseErrorCode>>>,
        download_calls: Arc<Mutex<u32>>,
        deactivate_calls: Arc<Mutex<u32>>,
        deactivate_error: Arc<Mutex<Option<LicenseErrorCode>>>,
        license_expires_at: Arc<Mutex<Option<String>>>,
    }

    #[derive(Clone)]
    enum MockResponse {
        Valid(ActivationResponse),
        Error(LicenseErrorCode),
    }

    impl MockLicenseService {
        pub(crate) fn new() -> Self {
            Self {
                responses: Arc::new(Mutex::new(HashMap::new())),
                heartbeat_error: Arc::new(Mutex::new(None)),
                heartbeat_release_signal: Arc::new(Mutex::new(None)),
                artifacts: Arc::new(Mutex::new(HashMap::new())),
                manifest_calls: Arc::new(Mutex::new(Vec::new())),
                manifest_errors: Arc::new(Mutex::new(HashMap::new())),
                download_calls: Arc::new(Mutex::new(0)),
                deactivate_calls: Arc::new(Mutex::new(0)),
                deactivate_error: Arc::new(Mutex::new(None)),
                license_expires_at: Arc::new(Mutex::new(None)),
            }
        }

        pub(crate) fn single(code: &str, response: ActivationResponse) -> Self {
            let service = Self::new();
            service.grant_sync(code, response, b"plugin-binary".to_vec());
            service
        }

        fn grant_sync(&self, code: &str, response: ActivationResponse, artifact: Vec<u8>) {
            self.responses
                .try_lock()
                .expect("synchronous use in test setup")
                .insert(code.to_owned(), MockResponse::Valid(response));
            self.artifacts
                .try_lock()
                .expect("synchronous use in test setup")
                .insert(code.to_owned(), artifact);
        }

        pub(crate) async fn grant(
            &self,
            code: &str,
            response: ActivationResponse,
            artifact: Vec<u8>,
        ) {
            self.responses
                .lock()
                .await
                .insert(code.to_owned(), MockResponse::Valid(response));
            self.artifacts
                .lock()
                .await
                .insert(code.to_owned(), artifact);
        }

        pub(crate) async fn deny(&self, code: &str, error: LicenseErrorCode) {
            self.responses
                .lock()
                .await
                .insert(code.to_owned(), MockResponse::Error(error));
        }

        pub(crate) async fn set_heartbeat_error(&self, code: LicenseErrorCode) {
            *self.heartbeat_error.lock().await = Some(code);
        }

        pub(crate) async fn signal_heartbeat_release_change(&self, available_release_id: &str) {
            *self.heartbeat_release_signal.lock().await = Some(available_release_id.to_owned());
        }

        pub(crate) async fn clear_heartbeat_error(&self) {
            *self.heartbeat_error.lock().await = None;
        }

        pub(crate) async fn manifest_calls(&self) -> Vec<String> {
            self.manifest_calls.lock().await.clone()
        }

        pub(crate) async fn fail_manifest_for(&self, code: &str, error: LicenseErrorCode) {
            self.manifest_errors
                .lock()
                .await
                .insert(code.to_owned(), error);
        }

        pub(crate) async fn download_calls(&self) -> u32 {
            *self.download_calls.lock().await
        }

        pub(crate) async fn fail_deactivate(&self, code: LicenseErrorCode) {
            *self.deactivate_error.lock().await = Some(code);
        }

        pub(crate) async fn deactivate_calls(&self) -> u32 {
            *self.deactivate_calls.lock().await
        }

        pub(crate) async fn set_license_expires_at(&self, value: Option<&str>) {
            *self.license_expires_at.lock().await = value.map(str::to_owned);
        }
    }

    #[async_trait]
    impl LicenseService for MockLicenseService {
        async fn validate(
            &self,
            request: RequestEnvelope<enterprise_protocol::ValidatePayload>,
        ) -> Result<ResponseEnvelope<enterprise_protocol::ValidateResponse>, LicenseClientError>
        {
            let responses = self.responses.lock().await;
            let licensed_plugins = responses
                .values()
                .filter_map(|response| match response {
                    MockResponse::Valid(response) => Some(response.plugin_code.clone()),
                    MockResponse::Error(_) => None,
                })
                .collect::<Vec<_>>();
            if licensed_plugins.is_empty() {
                if let Some(MockResponse::Error(code)) = responses.values().next() {
                    return Err(LicenseClientError::new(*code, "mock license error"));
                }
            }
            let activation_candidates = responses
                .values()
                .filter_map(|response| match response {
                    MockResponse::Valid(response) => Some(response.activation_candidates.clone()),
                    MockResponse::Error(_) => None,
                })
                .flatten()
                .collect::<Vec<_>>();
            let plugin_usage = responses
                .values()
                .filter_map(|response| match response {
                    MockResponse::Valid(response) => Some(response.plugin_usage.clone()),
                    MockResponse::Error(_) => None,
                })
                .flatten()
                .collect::<Vec<_>>();
            Ok(ResponseEnvelope {
                protocol: enterprise_protocol::LICENSE_PROTOCOL.into(),
                request_id: request.request_id,
                server_time: "2099-01-01T00:00:00Z".into(),
                expires_at: Some("2099-01-08T00:00:00Z".into()),
                payload: enterprise_protocol::ValidateResponse {
                    license_id: "lic-mock".into(),
                    status: "active".into(),
                    licensed_plugins,
                    activation_required: true,
                    license_expires_at: Some("2099-12-31T00:00:00Z".into()),
                    activation_count: Some(1),
                    max_activations: Some(5),
                    plugin_usage,
                    activation_candidates,
                    activation_id: None,
                    eligible_release: None,
                },
            })
        }

        async fn activate(
            &self,
            request: RequestEnvelope<ActivationPayload>,
        ) -> Result<ResponseEnvelope<ActivationResponse>, LicenseClientError> {
            let code = request.payload.plugin_code.clone();
            match self.responses.lock().await.get(&code).cloned() {
                Some(MockResponse::Valid(payload)) => Ok(ResponseEnvelope {
                    protocol: enterprise_protocol::LICENSE_PROTOCOL.into(),
                    request_id: request.request_id,
                    server_time: "2099-01-01T00:00:00Z".into(),
                    expires_at: Some(payload.lease_expires_at.clone()),
                    payload,
                }),
                Some(MockResponse::Error(code)) => {
                    Err(LicenseClientError::new(code, "mock license error"))
                }
                None => Err(LicenseClientError::new(
                    LicenseErrorCode::FeatureNotEntitled,
                    "mock: plugin_code without a registered response",
                )),
            }
        }

        async fn heartbeat(
            &self,
            request: RequestEnvelope<HeartbeatPayload>,
            _lease_token: &str,
        ) -> Result<ResponseEnvelope<HeartbeatResponse>, LicenseClientError> {
            if let Some(code) = *self.heartbeat_error.lock().await {
                return Err(LicenseClientError::new(code, "mock heartbeat error"));
            }
            let signal = self.heartbeat_release_signal.lock().await.clone();
            let responses = self.responses.lock().await;
            let Some(MockResponse::Valid(response)) = responses
                .values()
                .find(|response| matches!(response, MockResponse::Valid(r) if r.lease_id == request.payload.lease_id))
            else {
                return Err(LicenseClientError::new(
                    LicenseErrorCode::InvalidKey,
                    "mock license error",
                ));
            };
            Ok(ResponseEnvelope {
                protocol: enterprise_protocol::LICENSE_PROTOCOL.into(),
                request_id: request.request_id,
                server_time: "2099-01-01T00:00:00Z".into(),
                expires_at: Some("2099-01-08T00:00:00Z".into()),
                payload: HeartbeatResponse {
                    license_id: response.license_id.clone(),
                    activation_id: response.activation_id.clone(),
                    lease_id: response.lease_id.clone(),
                    lease_token: "plt-renewed".into(),
                    licensed_plugins: vec![response.plugin_code.clone()],
                    license_expires_at: Some("2099-12-31T00:00:00Z".into()),
                    activation_count: Some(1),
                    max_activations: Some(5),
                    plugin_usage: response.plugin_usage.clone(),
                    activation_candidates: response.activation_candidates.clone(),
                    lease_expires_at: "2099-01-08T00:00:00Z".into(),
                    heartbeat_due_at: "2099-01-02T00:00:00Z".into(),
                    grace_seconds: 86400,
                    plugin_release_id: signal
                        .clone()
                        .unwrap_or_else(|| response.plugin_release_id.clone()),
                    release_changed: signal.is_some(),
                    available_release_id: signal,
                    grant: response.grant.clone(),
                },
            })
        }

        async fn manifest(
            &self,
            plugin_code: &str,
            _lease_token: &str,
            _lease_id: &str,
            _os: &str,
            _arch: &str,
        ) -> Result<ManifestResponse, LicenseClientError> {
            self.manifest_calls
                .lock()
                .await
                .push(plugin_code.to_owned());
            if let Some(error) = self.manifest_errors.lock().await.get(plugin_code) {
                return Err(LicenseClientError::new(*error, "mock manifest error"));
            }
            let responses = self.responses.lock().await;
            match responses.get(plugin_code) {
                Some(MockResponse::Valid(response)) => Ok(ManifestResponse {
                    manifest: response.plugin_manifest.clone(),
                    download: DownloadGrant {
                        token: "mock-download".into(),
                        url: format!("/mock/download/{plugin_code}"),
                        expires_at: "2099-01-01T00:00:00Z".into(),
                    },
                }),
                Some(MockResponse::Error(code)) => {
                    Err(LicenseClientError::new(*code, "mock license error"))
                }
                None => Err(LicenseClientError::new(
                    LicenseErrorCode::ServerError,
                    "mock: plugin_code without a registered manifest",
                )),
            }
        }

        async fn download(&self, grant: &DownloadGrant) -> Result<Vec<u8>, LicenseClientError> {
            *self.download_calls.lock().await += 1;
            let code = grant.url.rsplit('/').next().unwrap_or_default().to_owned();
            self.artifacts
                .lock()
                .await
                .get(&code)
                .cloned()
                .ok_or_else(|| {
                    LicenseClientError::new(
                        LicenseErrorCode::ServerError,
                        "mock artifact not configured",
                    )
                })
        }

        async fn deactivate(
            &self,
            _activation_id: &str,
            _activation_token: &str,
            _fingerprint: &Fingerprint,
        ) -> Result<(), LicenseClientError> {
            *self.deactivate_calls.lock().await += 1;
            match *self.deactivate_error.lock().await {
                Some(code) => Err(LicenseClientError::new(code, "deactivation refused")),
                None => Ok(()),
            }
        }

        async fn status(
            &self,
            persisted: &PersistedPluginState,
            _fingerprint: &Fingerprint,
        ) -> Result<ResponseEnvelope<enterprise_protocol::LicenseStatusResponse>, LicenseClientError>
        {
            Ok(ResponseEnvelope {
                protocol: enterprise_protocol::LICENSE_PROTOCOL.into(),
                request_id: "mock-status".into(),
                server_time: "2099-01-01T00:00:00Z".into(),
                expires_at: None,
                payload: enterprise_protocol::LicenseStatusResponse {
                    state: "active".into(),
                    license_id: persisted.license_id.clone(),
                    activation_id: persisted.activation_id.clone(),
                    lease_id: persisted.lease_id.clone(),
                    licensed_plugins: persisted.licensed_plugins.clone(),
                    license_expires_at: self.license_expires_at.lock().await.clone(),
                    activation_count: persisted.activation_count,
                    max_activations: persisted.max_activations,
                    plugin_usage: persisted.plugin_usage.clone(),
                    activation_candidates: persisted.activation_candidates.clone(),
                    lease_expires_at: persisted.lease_expires_at.clone(),
                    grace_ends_at: "2099-01-08T00:00:00Z".into(),
                    plugin_release_id: persisted.installed_release_id.clone(),
                    eligible_release_id: None,
                },
            })
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {

    #[test]
    fn the_stored_machine_id_is_the_same_across_restarts() {
        let root = tempfile::tempdir().unwrap();
        let first = super::stored_machine_id(root.path());
        assert_eq!(first.len(), 32);
        assert_eq!(super::stored_machine_id(root.path()), first);
    }

    #[test]
    fn a_bundled_plugin_takes_the_newest_release_this_node_can_install() {
        let release = |id: &str, published: &str, available: bool, prerelease: bool| {
            crate::plugin_github::GithubRepositoryRelease {
                release_id: id.into(),
                tag_name: id.into(),
                name: None,
                changelog: None,
                published_at: Some(published.into()),
                prerelease,
                asset_name: None,
                asset_size: None,
                available_for_node: available,
            }
        };
        let repository = crate::plugin_github::GithubRepository {
            id: "r".into(),
            repository_url: "https://github.com/o/p".into(),
            manifest_path: "release/manifest.json".into(),
            manifest: serde_json::from_value(serde_json::json!({
                "schema": 1, "plugin_code": "huggingface", "display_name": "Hugging Face", "plugin_abi": 1, "feature_set": [], "artifacts": {}
            }))
            .unwrap(),
            ui_manifest: None,
            releases: vec![
                release("old", "2026-01-01T00:00:00Z", true, false),
                release("other-os", "2026-03-01T00:00:00Z", false, false),
                release("beta", "2026-04-01T00:00:00Z", true, true),
                release("new", "2026-02-01T00:00:00Z", true, false),
            ],
            description: Default::default(),
            screenshot_urls: vec![],
            checked_at: String::new(),
            check_error: None,
        };
        assert_eq!(
            super::newest_compatible_release(&repository).map(|r| r.release_id.as_str()),
            Some("new")
        );
        assert!(super::same_repository(
            "https://github.com/PieceOfMindCloud/pom-plugin-hugging-face.git/",
            "https://github.com/pieceofmindcloud/pom-plugin-hugging-face"
        ));
        assert!(!super::same_repository(
            "https://github.com/someone/pom-plugin-hugging-face",
            "https://github.com/pieceofmindcloud/pom-plugin-hugging-face"
        ));
    }

    #[test]
    fn the_catalog_relay_passes_on_only_a_bounded_query() {
        let base = "https://license.example/";
        let url = |q: Option<&str>, page, per_page| {
            plugin_catalog_url(
                base,
                &PluginCatalogQuery {
                    q: q.map(str::to_owned),
                    page,
                    per_page,
                    exclude: None,
                },
            )
        };
        assert_eq!(
            url(None, None, None).as_deref(),
            Some("https://license.example/v1/plugins")
        );
        assert_eq!(
            url(Some(" rag & logs "), Some(2), Some(10)).as_deref(),
            Some("https://license.example/v1/plugins?q=rag+%26+logs&page=2&per_page=10")
        );
        assert!(url(Some(&"x".repeat(201)), None, None).is_none());
        assert!(url(None, Some(0), None).is_none());
        assert!(url(None, None, Some(101)).is_none());
        let excluding = |exclude: &str| {
            plugin_catalog_url(
                base,
                &PluginCatalogQuery {
                    exclude: Some(exclude.to_owned()),
                    ..Default::default()
                },
            )
        };
        assert_eq!(
            excluding("base,pom_x2").as_deref(),
            Some("https://license.example/v1/plugins?exclude=base%2Cpom_x2")
        );
        assert!(excluding("Base").is_none());
        assert!(excluding("base,../admin").is_none());
        assert!(excluding(&vec!["ab"; 21].join(",")).is_none());
        assert_eq!(
            plugin_catalog_entry_url(base, "pom-plugin_base2").as_deref(),
            Some("https://license.example/v1/plugins/pom-plugin_base2")
        );
        assert!(plugin_catalog_entry_url(base, "../admin").is_none());
        assert!(plugin_catalog_entry_url(base, "Logs").is_none());
        assert!(plugin_catalog_entry_url(base, "").is_none());
    }

    use super::tests_support::MockLicenseService;

    #[test]
    fn an_instance_adopts_the_hosts_installs_with_its_own_fingerprint_but_no_license() {
        let directory = tempfile::tempdir().expect("tempdir");
        let host = crate::db::PomDb::open(directory.path().join("host.db")).expect("host db");
        let instance =
            crate::db::PomDb::open(directory.path().join("instance.db")).expect("instance db");
        let installed = DevelopmentPluginInstallState {
            fingerprint: machine_fingerprint("host-node"),
            plugin_sha256: "00".into(),
            size: 1,
            plugin_path: "/data/plugins/strata/lib.so".into(),
            installed_at: "now".into(),
            sandbox: None,
            tools: None,
            engine_routes: None,
        };
        let key = format!("{DEVELOPMENT_INSTALL_SETTING_PREFIX}strata");
        host.save_local_setting(&key, &serde_json::to_value(&installed).unwrap())
            .unwrap();
        host.save_local_setting(
            &format!("{PERSISTED_SETTING_PREFIX}logs"),
            &serde_json::json!({"x": 1}),
        )
        .unwrap();

        assert_eq!(
            adopt_installs(&host, &instance, "instance-node").unwrap(),
            1
        );
        let adopted: DevelopmentPluginInstallState =
            serde_json::from_str(&instance.local_setting_json(&key).unwrap().unwrap()).unwrap();
        assert_eq!(adopted.fingerprint, machine_fingerprint("instance-node"));
        assert_eq!(adopted.plugin_path, installed.plugin_path);
        assert!(instance
            .local_setting_json(&format!("{PERSISTED_SETTING_PREFIX}logs"))
            .unwrap()
            .is_none());
    }

    #[test]
    fn an_instance_adopts_the_lifecycle_and_saved_inference_services_of_the_host() {
        let directory = tempfile::tempdir().expect("tempdir");
        let host = crate::db::PomDb::open(directory.path().join("host.db")).expect("host db");
        let instance =
            crate::db::PomDb::open(directory.path().join("instance.db")).expect("instance db");
        let key = format!("{INFERENCE_SERVICES_SETTING_PREFIX}vllm");
        let services = serde_json::json!([{"id": "vllm", "kind": "inference", "name": "vLLM"}]);
        host.save_local_setting(&key, &services).unwrap();
        let lifecycle = format!("{LIFECYCLE_SETTING_PREFIX}vllm");
        host.save_local_setting(&lifecycle, &serde_json::json!("resident"))
            .unwrap();
        let unsandboxed = format!("{UNSANDBOXED_SETTING_PREFIX}vllm");
        host.save_local_setting(&unsandboxed, &true).unwrap();

        adopt_installs(&host, &instance, "instance-node").unwrap();

        assert_eq!(
            instance.local_setting_json(&lifecycle).unwrap().as_deref(),
            Some("\"resident\"")
        );
        assert_eq!(
            instance
                .local_setting_json(&unsandboxed)
                .unwrap()
                .as_deref(),
            Some("true")
        );

        let adopted: serde_json::Value =
            serde_json::from_str(&instance.local_setting_json(&key).unwrap().unwrap()).unwrap();
        assert_eq!(adopted, services);
    }
    use super::*;
    use enterprise_protocol::{ActivationResponse, Grant, LicenseErrorCode, PluginManifest};
    use serde_json::Value;

    fn activation(code: &str, release_id: &str) -> ActivationResponse {
        ActivationResponse {
            license_id: "lic-1".into(),
            plugin_code: code.into(),
            activation_id: format!("act-{code}"),
            activation_token: "pat-test".into(),
            lease_id: format!("lease-{code}"),
            lease_token: "plt-test".into(),
            licensed_plugins: vec![code.into()],
            license_expires_at: Some("2099-12-31T00:00:00Z".into()),
            activation_count: Some(1),
            max_activations: Some(5),
            plugin_usage: vec![enterprise_protocol::PluginUsage {
                plugin_code: code.into(),
                activation_count: 1,
                max_activations: 5,
            }],
            activation_candidates: vec![enterprise_protocol::ActivationCandidate {
                plugin_code: "next_plugin".into(),
                display_name: "Next Plugin".into(),
                release_id: "next-1".into(),
                version: "1.0.0".into(),
            }],
            lease_expires_at: "2099-01-01T00:00:00Z".into(),
            heartbeat_due_at: "2099-01-01T00:00:00Z".into(),
            grace_seconds: 172800,
            plugin_release_id: release_id.into(),
            plugin_manifest: PluginManifest {
                schema: 1,
                release_id: release_id.into(),
                product: "pom".into(),
                version: "0.1.0".into(),
                channel: "stable".into(),
                feature_set: vec![format!("{code}.request_logs"), format!("{code}.statistics")],
                os: std::env::consts::OS.into(),
                arch: std::env::consts::ARCH.into(),
                min_host_version: "0.1.0".into(),
                plugin_abi: 1,
                sha256: format!(
                    "sha256:{}",
                    hex::encode(sha2::Sha256::digest(b"plugin-binary"))
                ),
                size: b"plugin-binary".len() as u64,
                download_expires_at: None,
                changelog: None,
                preferences: None,
                sandbox: None,
                tools: None,
                engine_routes: None,
                key_id: "test".into(),
                signature: "test-signature".into(),
            },
            grant: Grant {
                alg: "Ed25519".into(),
                key_id: "test".into(),
                body: "grant-body".into(),
                signature: "grant-signature".into(),
            },
        }
    }

    #[test]
    fn manifest_url_uses_the_requested_plugin_code() {
        let service = HttpLicenseService::new("https://license.example");

        let url = service.manifest_url("pom_core", "lease-1", "macos", "aarch64");

        assert_eq!(
            url,
            "https://license.example/v1/plugins/pom_core/manifest?lease_id=lease-1&os=macos&arch=aarch64&channel=stable&host_version=0.1.0&plugin_abi=1"
        );
    }

    #[test]
    fn logs_plugin_database_uses_persistent_pom_database_directory() {
        let database = std::path::Path::new("/data/pom.db");
        assert_eq!(
            plugin_database_path_for("logs", Some(database)),
            std::path::Path::new("/data/logs.db")
        );
        assert_eq!(
            plugin_database_path_for("analytics", Some(database)),
            std::path::Path::new("/data/analytics.db")
        );
    }

    #[test]
    fn plugin_path_accepts_semver_build_metadata_in_release_id() {
        let path = plugin_path("logs", "ent-0.1.0+build.1-linux-x86_64", "linux", "x86_64")
            .expect("a release_id with a build metadata '+' must be accepted");

        assert!(path
            .to_string_lossy()
            .ends_with("plugins/logs/ent-0.1.0+build.1-linux-x86_64-x86_64.so"));
    }

    #[test]
    fn plugin_code_validation_accepts_generic_slugs_and_rejects_path_segments() {
        assert!(is_valid_plugin_code("future.plugin-v2"));
        assert!(is_valid_plugin_code("analytics_plus"));
        assert!(!is_valid_plugin_code(""));
        assert!(!is_valid_plugin_code("../escape"));
        assert!(!is_valid_plugin_code("plugin/name"));
        assert!(!is_valid_plugin_code("plugin%2Fname"));
    }

    #[test]
    fn manifest_signature_is_verified_with_the_published_ed25519_key() {
        use ed25519_dalek::{Signer, SigningKey};

        let signing_key = SigningKey::from_bytes(&[7; 32]);
        let bytes = b"canonical manifest";
        let signature = URL_SAFE_NO_PAD.encode(signing_key.sign(bytes).to_bytes());
        let keys = vec![PublicKeyInfo {
            key_id: "release-key".into(),
            alg: "Ed25519".into(),
            public_key: URL_SAFE_NO_PAD.encode(signing_key.verifying_key().to_bytes()),
        }];

        verify_public_signature(&keys, "release-key", &signature, bytes, "manifest")
            .expect("published signature");
        assert!(verify_public_signature(
            &keys,
            "release-key",
            &signature,
            b"tampered manifest",
            "manifest"
        )
        .is_err());
    }

    /// A plugin's features come from the release manifest's `feature_set`, and
    /// each release only declares its own. The `"<plugin_code>."` prefix is
    /// filtered anyway: it is what prevents another plugin's manifest from
    /// granting a feature to this one.
    #[test]
    fn features_for_code_takes_only_the_features_of_that_plugin() {
        let feature_set = vec![
            "logs.request_logs".to_string(),
            "logs.statistics".to_string(),
            "sample.other_feature".to_string(),
        ];

        assert_eq!(
            features_for_code("logs", &feature_set),
            vec!["request_logs".to_string(), "statistics".to_string()]
        );
        assert_eq!(
            features_for_code("sample", &feature_set),
            vec!["other_feature".to_string()]
        );
        assert!(features_for_code("outro", &feature_set).is_empty());
    }

    /// Sets up a "ready" plugin without a real manifest/download/host - the same
    /// two-step split the original suite used, because starting the real host is
    /// integration tested separately.
    async fn activate_ready(runtime: &Arc<PluginRuntime>, license_key: &str, version: &str) {
        runtime.activate(license_key).await.expect("activate");
        runtime
            .mark_plugin_ready(version)
            .await
            .expect("mark ready");
    }

    #[tokio::test]
    async fn a_stopped_plugin_keeps_its_catalogs_and_icon_for_the_menu() {
        let directory = tempfile::tempdir().expect("tempdir");
        let database =
            Arc::new(crate::db::PomDb::open(directory.path().join("pom.db")).expect("database"));
        let runtime = || {
            PluginRuntime::new(
                "jev",
                Arc::new(MockLicenseService::new()),
                test_fingerprint(),
                Some(database.clone()),
                HostContext::default(),
            )
        };
        let catalog = serde_json::json!({ "content_type": "application/json", "base64": "e30=" });
        let first = runtime();
        assert_eq!(first.shell_asset("i18n/en.json"), None);
        first.keep_shell_asset("i18n/en.json", &catalog);
        // A later start, with the process still down, reads what was kept.
        let again = runtime();
        assert_eq!(again.shell_asset("i18n/en.json"), Some(catalog));
        assert_eq!(again.shell_asset("ui/icon.png"), None);
    }

    #[test]
    fn install_refuses_an_invalid_tools_section_with_its_reason() {
        let mut response = activation("logs", "ent-1");
        response.plugin_manifest.tools = Some(enterprise_protocol::PluginTools {
            summary: "s".into(),
            list: vec![enterprise_protocol::PluginTool {
                name: "Bad-Name".into(),
                description: "d".into(),
                input_schema: serde_json::json!({"type": "object"}),
                destructive: false,
            }],
        });
        let error =
            validate_manifest_for_runtime("logs", &response.plugin_manifest).expect_err("refused");
        assert!(
            format!("{error:?}").contains("invalid tool name: Bad-Name"),
            "{error:?}"
        );
        response.plugin_manifest.tools = None;
        validate_manifest_for_runtime("logs", &response.plugin_manifest)
            .expect("no section is fine");
    }

    #[tokio::test]
    async fn the_tools_section_is_kept_with_the_installed_state() {
        let directory = tempfile::tempdir().expect("tempdir");
        let database =
            Arc::new(crate::db::PomDb::open(directory.path().join("pom.db")).expect("database"));
        let service = Arc::new(MockLicenseService::new());
        let tools = enterprise_protocol::PluginTools {
            summary: "Search notes".into(),
            list: vec![enterprise_protocol::PluginTool {
                name: "search_notes".into(),
                description: "Find notes".into(),
                input_schema: serde_json::json!({"type": "object"}),
                destructive: false,
            }],
        };
        let mut response = activation("logs", "ent-1");
        response.plugin_manifest.tools = Some(tools.clone());
        service
            .grant("logs", response, b"plugin-binary".to_vec())
            .await;
        let manager =
            PluginManager::test_manager_with_database(&["logs"], service.clone(), database.clone());
        let runtime = manager.runtime_for("logs").expect("runtime");
        activate_ready(&runtime, "PM-logs", "0.1.0").await;
        assert_eq!(
            runtime.persisted_state().await.unwrap().tools,
            Some(tools.clone())
        );
        // A later start reads the section back from the database.
        let json = database
            .local_setting_json(&runtime.setting_key())
            .expect("read")
            .expect("state saved");
        let reloaded: PersistedPluginState = serde_json::from_str(&json).expect("state reads");
        assert_eq!(reloaded.tools, Some(tools));
    }

    #[tokio::test]
    async fn plugin_preferences_use_manifest_defaults_and_persist_locally_by_code() {
        let directory = tempfile::tempdir().expect("tempdir");
        let database =
            Arc::new(crate::db::PomDb::open(directory.path().join("pom.db")).expect("database"));
        let service = Arc::new(MockLicenseService::new());
        let mut response = activation("logs", "ent-1");
        response.plugin_manifest.preferences = Some(enterprise_protocol::PluginPreferencesSchema {
            features: vec![enterprise_protocol::PluginBooleanPreference {
                key: "include_headers".into(),
                label: "Include request headers".into(),
                default: false,
                description: Some("Example local toggle".into()),
            }],
            storage_directory: Some(enterprise_protocol::PluginStorageDirectoryPreference {
                label: "Plugin data directory".into(),
                default: None,
            }),
        });
        service
            .grant("logs", response, b"plugin-binary".to_vec())
            .await;
        let manager =
            PluginManager::test_manager_with_database(&["logs"], service.clone(), database.clone());
        let runtime = manager.runtime_for("logs").expect("runtime");
        activate_ready(&runtime, "PM-logs", "0.1.0").await;
        let schema = runtime
            .persisted_state()
            .await
            .unwrap()
            .preferences_schema
            .unwrap();
        assert_eq!(
            runtime.preferences_for(&schema),
            enterprise_protocol::PluginPreferences {
                features: [("include_headers".into(), false)].into(),
                storage_directory: None,
            }
        );
        let default_storage = directory.path().join("schema-default");
        std::fs::create_dir(&default_storage).expect("default storage directory");
        let mut schema_with_default = schema.clone();
        schema_with_default.storage_directory =
            Some(enterprise_protocol::PluginStorageDirectoryPreference {
                label: "Default data directory".into(),
                default: Some(default_storage.to_string_lossy().into_owned()),
            });
        assert_eq!(
            default_preferences(&schema_with_default).storage_directory,
            Some(default_storage.to_string_lossy().into_owned())
        );
        assert_eq!(
            merge_preferences(
                &schema_with_default,
                enterprise_protocol::PluginPreferences {
                    features: [("include_headers".into(), false)].into(),
                    storage_directory: None,
                },
            )
            .storage_directory,
            None,
            "an explicit null clears a storage-directory default"
        );

        let storage = directory.path().join("plugin-data");
        std::fs::create_dir(&storage).expect("storage directory");
        let preferences = enterprise_protocol::PluginPreferences {
            features: [("include_headers".into(), true)].into(),
            storage_directory: Some(storage.to_string_lossy().into_owned()),
        };
        let invalid_key = enterprise_protocol::PluginPreferences {
            features: [("unknown_toggle".into(), true)].into(),
            storage_directory: None,
        };
        assert!(manager.save_preferences("logs", invalid_key).await.is_err());
        let invalid_directory = enterprise_protocol::PluginPreferences {
            features: [("include_headers".into(), true)].into(),
            storage_directory: Some("relative/path".into()),
        };
        assert!(manager
            .save_preferences("logs", invalid_directory)
            .await
            .is_err());
        let missing = directory.path().join("created-on-save");
        manager
            .save_preferences(
                "logs",
                enterprise_protocol::PluginPreferences {
                    features: [("include_headers".into(), true)].into(),
                    storage_directory: Some(missing.to_string_lossy().into_owned()),
                },
            )
            .await
            .expect("an absent absolute directory is created on save");
        assert!(missing.is_dir());
        manager
            .save_preferences("logs", preferences.clone())
            .await
            .expect("save local preferences");
        assert_eq!(
            runtime.preferences_for(&schema),
            preferences,
            "local values must override schema defaults"
        );
        let persisted = database
            .local_setting_json("plugin_license:logs")
            .unwrap()
            .expect("license record");
        assert!(!persisted.contains(&storage.to_string_lossy().to_string()));

        let restored = PluginManager::test_manager_with_database(&["logs"], service, database);
        let restored_runtime = restored.runtime_for("logs").expect("restored runtime");
        restored_runtime.restore().await;
        assert_eq!(
            restored_runtime.preferences_for(&schema),
            preferences,
            "local preferences survive a runtime restart"
        );
    }

    #[tokio::test]
    async fn persisted_semver_is_owned_after_the_database_lock_is_released() {
        let service = Arc::new(MockLicenseService::new());
        service
            .grant(
                "logs",
                activation("logs", "ent-1"),
                b"plugin-binary".to_vec(),
            )
            .await;
        let manager = PluginManager::test_manager(&["logs"], service);
        let runtime = manager.runtime_for("logs").expect("runtime");
        activate_ready(&runtime, "PM-logs", "0.1.0").await;

        let (persisted, version) = runtime
            .persisted_with_semver()
            .await
            .expect("owned installed version");
        assert_eq!(version, semver::Version::new(0, 1, 0));
        assert_eq!(version.to_string(), persisted.plugin_version);
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn a_sandboxed_plugin_gets_its_database_moved_home_and_a_policy_of_its_folders() {
        let directory = tempfile::tempdir().unwrap();
        let data = directory.path().join("d");
        std::fs::create_dir(&data).unwrap();
        let database = data.join("vllm.db");
        std::fs::write(&database, b"main").unwrap();
        std::fs::write(data.join("vllm.db-wal"), b"wal").unwrap();
        std::fs::write(data.join("pom.json"), b"{}").unwrap();
        let artifact = directory.path().join("plugins/vllm/x.so");
        let sandbox = enterprise_protocol::PluginSandbox {
            gpu: true,
            read_paths: vec!["~/models".into(), "/opt/cuda".into()],
            ..Default::default()
        };
        let user_home = std::path::Path::new("/home/someone");
        let launch = |sandbox: &enterprise_protocol::PluginSandbox| {
            sandbox_launch(
                "vllm",
                &artifact,
                &database,
                sandbox,
                Some("/w"),
                &["/m".to_owned()],
                Some(user_home),
            )
        };

        let started = launch(&sandbox)
            .unwrap()
            .expect("Linux and macOS have a sandbox");
        let home = data.join("vllm");
        // A temporary folder deep enough (macOS's) moves TMPDIR out of the home.
        let tmp = if home.join("tmp").as_os_str().len() <= MAX_PLUGIN_TMPDIR {
            home.join("tmp")
        } else if cfg!(target_os = "macos") {
            std::path::PathBuf::from("/private/tmp/pom-vllm")
        } else {
            std::path::PathBuf::from("/dev/shm/pom-vllm")
        };
        let mut expected_read_write = vec![home.to_string_lossy().into_owned()];
        if !tmp.starts_with(&home) {
            expected_read_write.push(tmp.to_string_lossy().into_owned());
        }
        expected_read_write.extend(["/w".to_owned(), "/m".to_owned()]);
        assert_eq!(std::fs::read(home.join("vllm.db")).unwrap(), b"main");
        assert_eq!(std::fs::read(home.join("vllm.db-wal")).unwrap(), b"wal");
        assert!(std::fs::symlink_metadata(&database)
            .unwrap()
            .file_type()
            .is_symlink());
        assert_eq!(
            std::fs::read(&database).unwrap(),
            b"main",
            "the plugin's path still opens it"
        );
        assert!(!data.join("vllm.db-wal").exists());
        let policy = &started.policy;
        assert_eq!(policy.read_write, expected_read_write);
        assert!(
            !policy
                .read_write
                .iter()
                .any(|path| path == data.to_str().unwrap()),
            "never the data folder"
        );
        assert_eq!(
            policy.read_only,
            [
                directory.path().join("plugins/vllm").to_str().unwrap(),
                "/home/someone/models",
                "/opt/cuda"
            ]
        );
        assert!(policy.gpu);
        assert_eq!(
            policy.pid_namespace,
            cfg!(target_os = "linux"),
            "a PID namespace is Linux's"
        );
        assert!(started.env.contains(&(
            "HOME".into(),
            home.join("home").to_string_lossy().into_owned()
        )));
        assert!(started
            .env
            .contains(&("TMPDIR".into(), tmp.to_string_lossy().into_owned())));
        assert!(tmp.is_dir() && home.join("home").is_dir());

        // Again, as on every start: nothing to move.
        launch(&sandbox).unwrap();
        assert_eq!(std::fs::read(&database).unwrap(), b"main");

        // Asking for the temporary folder adds `/tmp`, after the rest.
        let with_tmp = enterprise_protocol::PluginSandbox {
            tmp: true,
            ..sandbox.clone()
        };
        let mut expected_with_tmp = expected_read_write.clone();
        expected_with_tmp.push("/tmp".to_owned());
        assert_eq!(
            launch(&with_tmp).unwrap().unwrap().policy.read_write,
            expected_with_tmp
        );

        // A plain file back at the old path beside the moved one: no guessing.
        std::fs::remove_file(&database).unwrap();
        std::fs::write(&database, b"other").unwrap();
        assert!(launch(&sandbox).is_err());
    }

    #[test]
    fn install_states_saved_before_the_sandbox_field_still_read_as_legacy() {
        let fingerprint = Fingerprint::from_components("linux", "x86_64", "n", "m", "b", "i");
        let sandbox = Some(enterprise_protocol::PluginSandbox::default());
        let development = DevelopmentPluginInstallState {
            fingerprint: fingerprint.clone(),
            plugin_sha256: "abc".into(),
            size: 1,
            plugin_path: "/p.so".into(),
            installed_at: "now".into(),
            sandbox: sandbox.clone(),
            tools: None,
            engine_routes: None,
        };
        let public = PublicPluginInstallState {
            fingerprint,
            repository_id: None,
            repository_url: None,
            installed_release_id: "r".into(),
            plugin_version: "1.0.0".into(),
            features: Vec::new(),
            plugin_sha256: "abc".into(),
            size: 1,
            plugin_path: "/p.so".into(),
            preferences_schema: None,
            sandbox,
            tools: None,
            engine_routes: None,
            installed_at: "now".into(),
        };
        // What an older node saved: the same state without the field.
        let mut old_development = serde_json::to_value(&development).unwrap();
        assert!(old_development
            .as_object_mut()
            .unwrap()
            .remove("sandbox")
            .is_some());
        let mut old_public = serde_json::to_value(&public).unwrap();
        assert!(old_public
            .as_object_mut()
            .unwrap()
            .remove("sandbox")
            .is_some());

        let development: DevelopmentPluginInstallState =
            serde_json::from_value(old_development).expect("an older development install reads");
        let public: PublicPluginInstallState =
            serde_json::from_value(old_public).expect("an older public install reads");
        assert_eq!(development.sandbox, None, "read as a legacy plugin");
        assert_eq!(public.sandbox, None, "read as a legacy plugin");
        // A legacy state is saved without the field, as an older node expects.
        assert!(serde_json::to_value(&development)
            .unwrap()
            .get("sandbox")
            .is_none());
    }

    #[tokio::test]
    async fn public_install_state_is_persisted_separately_from_license_entitlement() {
        let directory = tempfile::tempdir().expect("tempdir");
        let database =
            Arc::new(crate::db::PomDb::open(directory.path().join("pom.db")).expect("database"));
        let service = Arc::new(MockLicenseService::new());
        let installed = PublicPluginInstallState {
            fingerprint: test_fingerprint(),
            repository_id: None,
            repository_url: None,
            installed_release_id: "github-v1.0.0-deadbeef".into(),
            plugin_version: "1.0.0".into(),
            features: vec!["free_feature".into()],
            plugin_sha256: "sha256:deadbeef".into(),
            size: 4,
            plugin_path: directory
                .path()
                .join("free-plugin.so")
                .to_string_lossy()
                .into_owned(),
            preferences_schema: None,
            sandbox: None,
            tools: None,
            engine_routes: None,
            installed_at: "2026-09-24T00:00:00Z".into(),
        };
        database
            .save_local_setting("plugin_public_install:free_plugin", &installed)
            .expect("persist public install");

        let manager =
            PluginManager::test_manager_with_database(&["free_plugin"], service, database.clone());
        let status = manager.status("free_plugin").await.expect("status");
        assert!(status.public_install);
        assert!(
            !status.active,
            "restoration does not claim the host is running yet"
        );
        assert!(
            status.licensed_plugins.is_empty(),
            "a free install grants no license codes"
        );
        assert_eq!(status.plugin_version.as_deref(), Some("1.0.0"));
        assert!(database
            .local_setting_json("plugin_license:free_plugin")
            .expect("license lookup")
            .is_none());
    }

    #[tokio::test]
    async fn github_repository_install_uses_the_selected_release_without_license_server_checks() {
        let _serial = REAL_HOST.lock().await;
        let _env_lock = crate::config::TEST_ENVIRONMENT_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let directory = tempfile::tempdir().expect("tempdir");
        let database =
            Arc::new(crate::db::PomDb::open(directory.path().join("pom.db")).expect("database"));
        let (_client, api_base, server) =
            crate::plugin_github::tests::github_repository_stub().await;
        let host_log = directory.path().join("fake-host.log");
        let _restore_environment = RestoreEnvironment::capture(&[
            "POM_HOME",
            "POM_PLUGIN_HOST",
            "POM_FAKE_HOST_LOG",
            "POM_FAKE_HOST_UPSTREAM",
        ]);
        std::env::set_var("POM_HOME", directory.path());
        std::env::set_var("POM_PLUGIN_HOST", fake_host_binary());
        std::env::set_var("POM_FAKE_HOST_LOG", &host_log);
        std::env::set_var(
            "POM_FAKE_HOST_UPSTREAM",
            serde_json::json!({"status": "ready", "port": 43127, "token": "t".repeat(32)})
                .to_string(),
        );

        let service = Arc::new(MockLicenseService::new());
        let manager = PluginManager::test_manager_with_github_database(
            &[],
            service.clone(),
            database.clone(),
            &api_base,
        );
        let repository = manager
            .add_github_repository("https://github.com/acme/new-plugin")
            .await
            .expect("add repository from its root manifest");
        assert_eq!(repository.manifest.plugin_code, "acme_plugin");
        assert_eq!(manager.github_repositories().len(), 1);
        assert!(database
            .local_setting_json(GITHUB_REPOSITORIES_SETTING)
            .expect("local GitHub source setting")
            .is_some());

        manager
            .install_github_repository_release(&repository.id, "11")
            .await
            .expect("install selected historical release");
        let runtime = manager.runtime_for("acme_plugin").expect("plugin runtime");
        let status = manager.status("acme_plugin").await.expect("plugin status");
        assert!(status.active);
        assert!(status.public_install);
        assert!(status.licensed_plugins.is_empty());
        assert_eq!(status.plugin_version.as_deref(), Some("v0.9.0"));
        assert_eq!(
            status.github_repository.as_deref(),
            Some("https://github.com/acme/new-plugin")
        );
        assert!(runtime.persisted_state().await.is_none());
        let installed = runtime
            .public_install
            .lock()
            .await
            .clone()
            .expect("local public install record");
        assert_eq!(
            installed.repository_id.as_deref(),
            Some(repository.id.as_str())
        );
        assert_eq!(
            std::fs::read(&installed.plugin_path).expect("installed library"),
            b"older plugin binary"
        );
        assert!(database
            .local_setting_json("plugin_license:acme_plugin")
            .expect("license record")
            .is_none());
        assert!(database
            .local_setting_json("plugin_public_install:acme_plugin")
            .expect("public install record")
            .is_some());
        assert!(service.manifest_calls().await.is_empty());
        assert_eq!(service.deactivate_calls().await, 0);

        manager
            .deactivate("acme_plugin")
            .await
            .expect("uninstall public plugin locally");
        assert!(!manager.status("acme_plugin").await.unwrap().active);
        assert!(database
            .local_setting_json("plugin_public_install:acme_plugin")
            .expect("removed public install state")
            .is_none());
        assert!(service.manifest_calls().await.is_empty());
        assert_eq!(service.deactivate_calls().await, 0);
        server.abort();
    }

    #[tokio::test]
    async fn github_ui_manifest_repository_installs_its_platform_release_without_license_calls() {
        let _serial = REAL_HOST.lock().await;
        let _env_lock = crate::config::TEST_ENVIRONMENT_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let directory = tempfile::tempdir().expect("tempdir");
        let database =
            Arc::new(crate::db::PomDb::open(directory.path().join("pom.db")).expect("database"));
        let (_client, api_base, server) =
            crate::plugin_github::tests::github_ui_manifest_repository_stub().await;
        let host_log = directory.path().join("fake-host.log");
        let _restore_environment = RestoreEnvironment::capture(&[
            "POM_HOME",
            "POM_PLUGIN_HOST",
            "POM_FAKE_HOST_LOG",
            "POM_FAKE_HOST_UPSTREAM",
        ]);
        std::env::set_var("POM_HOME", directory.path());
        std::env::set_var("POM_PLUGIN_HOST", fake_host_binary());
        std::env::set_var("POM_FAKE_HOST_LOG", &host_log);
        std::env::set_var(
            "POM_FAKE_HOST_UPSTREAM",
            serde_json::json!({"status": "ready", "port": 43127, "token": "t".repeat(32)})
                .to_string(),
        );

        let service = Arc::new(MockLicenseService::new());
        let manager = PluginManager::test_manager_with_github_database_for_target(
            &[],
            service.clone(),
            database.clone(),
            &api_base,
            "macos",
            "aarch64",
        );
        let repository = manager
            .add_github_repository("https://github.com/pereirajair/pom-plugin-base")
            .await
            .expect("find ui/manifest.json and read the platform release manifest");
        assert_eq!(repository.manifest_path, "ui/manifest.json");
        assert_eq!(repository.manifest.plugin_code, "base");
        manager
            .install_github_repository_release(&repository.id, "505")
            .await
            .expect("install the selected platform release");

        let runtime = manager.runtime_for("base").expect("plugin runtime");
        let status = manager.status("base").await.expect("plugin status");
        assert!(status.active);
        assert!(status.public_install);
        assert!(status.licensed_plugins.is_empty());
        assert_eq!(status.plugin_version.as_deref(), Some("0.0.5"));
        let installed = runtime
            .public_install
            .lock()
            .await
            .clone()
            .expect("local public install record");
        assert_eq!(installed.features, ["core"]);
        assert_eq!(
            installed.preferences_schema.as_ref().unwrap().features[0].key,
            "example_feature_enabled"
        );
        assert_eq!(
            std::fs::read(&installed.plugin_path).expect("installed library"),
            b"base plugin binary"
        );
        assert!(database
            .local_setting_json("plugin_license:base")
            .expect("license record")
            .is_none());
        assert!(service.manifest_calls().await.is_empty());
        assert_eq!(service.deactivate_calls().await, 0);
        server.abort();
    }

    #[tokio::test]
    async fn deactivate_clears_an_activation_the_server_does_not_know() {
        let service = Arc::new(MockLicenseService::new());
        service
            .grant(
                "logs",
                activation("logs", "ent-1"),
                b"plugin-binary".to_vec(),
            )
            .await;
        let manager = PluginManager::test_manager(&["logs"], service.clone());
        let logs = manager.runtime_for("logs").expect("runtime");
        activate_ready(&logs, "PM-logs", "0.1.0").await;

        service.fail_deactivate(LicenseErrorCode::ServerError).await;
        assert!(manager.deactivate("logs").await.is_err());
        assert!(
            manager.status("logs").await.expect("status").active,
            "a regular server failure keeps the license"
        );

        let unknown = parse_license_error(
            StatusCode::NOT_FOUND,
            br#"{"code":"ACTIVATION_UNKNOWN","message_for_user":"This activation does not exist."}"#,
            "deactivate",
        );
        service.fail_deactivate(unknown.code()).await;
        manager
            .deactivate("logs")
            .await
            .expect("an activation unknown to the server is removed locally");
        assert!(!manager.status("logs").await.expect("status").active);
    }

    #[tokio::test]
    async fn two_plugins_activate_and_deactivate_independently() {
        let service = Arc::new(MockLicenseService::new());
        service
            .grant(
                "logs",
                activation("logs", "ent-1"),
                b"plugin-binary".to_vec(),
            )
            .await;
        service
            .grant(
                "sample",
                activation("sample", "sample-1"),
                b"plugin-binary".to_vec(),
            )
            .await;
        let manager = PluginManager::test_manager(&["logs", "sample"], service.clone());
        let logs = manager.runtime_for("logs").expect("runtime");
        let sample = manager.runtime_for("sample").expect("runtime");
        activate_ready(&logs, "PM-logs", "0.1.0").await;
        activate_ready(&sample, "PM-sample", "0.1.0").await;

        assert!(manager.status("logs").await.expect("status").active);
        assert!(manager.status("sample").await.expect("status").active);

        manager.deactivate("logs").await.expect("deactivate logs");

        assert!(!manager.status("logs").await.expect("status").active);
        assert!(
            manager.status("sample").await.expect("status").active,
            "revoking one plugin cannot deactivate the other"
        );
    }

    #[tokio::test]
    async fn activation_without_a_granted_plugin_returns_feature_not_entitled() {
        let service = Arc::new(MockLicenseService::new());
        let manager = PluginManager::test_manager(&[], service);

        let error = manager
            .activate("PM-without-plugin-entitlement")
            .await
            .expect_err("must reject a key granting no plugins");

        assert_eq!(error.code(), LicenseErrorCode::FeatureNotEntitled);
    }

    #[tokio::test]
    async fn plugin_manager_starts_without_a_compiled_in_plugin_catalog() {
        let manager = PluginManager::test_manager(&[], Arc::new(MockLicenseService::new()));

        assert!(manager.all_statuses().await.is_empty());
    }

    #[tokio::test]
    async fn production_manager_restores_any_persisted_plugin_code() {
        let directory = tempfile::tempdir().expect("tempdir");
        let database = Arc::new(
            crate::db::PomDb::open(directory.path().join("pom.db"))
                .expect("open the test database"),
        );
        database
            .save_local_setting("plugin_license:future.plugin-v2", &serde_json::json!({}))
            .expect("save persisted plugin code");

        let manager = PluginManager::runtime_with_database("node-dynamic", database);

        assert!(manager.runtime_for("future.plugin-v2").is_some());
        assert!(manager.runtime_for(LOGS_PLUGIN_CODE).is_none());
    }

    #[tokio::test]
    async fn activation_recognizes_a_license_granted_only_to_base() {
        let service = Arc::new(MockLicenseService::new());
        service
            .grant(
                "base",
                activation("base", "base-1"),
                b"plugin-binary".to_vec(),
            )
            .await;
        service
            .fail_manifest_for("base", LicenseErrorCode::ServerError)
            .await;
        let manager = PluginManager::test_manager(&[], service.clone());

        let error = manager
            .activate("PM-base-only")
            .await
            .expect_err("the test fails at manifest lookup after selecting base");

        assert_eq!(error.code(), LicenseErrorCode::ServerError);
        assert_eq!(service.manifest_calls().await, ["base"]);
    }

    #[tokio::test]
    async fn activation_batches_logs_and_base_without_a_compiled_catalog() {
        let service = Arc::new(MockLicenseService::new());
        for (code, activation_id) in [("logs", "ent-1"), ("base", "base-1")] {
            service
                .grant(
                    code,
                    activation(code, activation_id),
                    b"plugin-binary".to_vec(),
                )
                .await;
            service
                .fail_manifest_for(code, LicenseErrorCode::ServerError)
                .await;
        }
        let manager = PluginManager::test_manager(&[], service.clone());

        let error = manager
            .activate("PM-logs-and-base")
            .await
            .expect_err("both mock manifests fail after their codes are selected");

        assert_eq!(error.code(), LicenseErrorCode::ServerError);
        let mut calls = service.manifest_calls().await;
        calls.sort();
        assert_eq!(calls, ["base", "logs"]);
        assert!(manager.runtime_for("base").is_some());
        assert!(manager.runtime_for("logs").is_some());
    }

    #[tokio::test]
    async fn activation_uses_the_same_per_plugin_path_for_an_arbitrary_plugin_code() {
        let service = Arc::new(MockLicenseService::new());
        service
            .grant(
                "future_plugin_x",
                activation("future_plugin_x", "future-1"),
                b"plugin-binary".to_vec(),
            )
            .await;
        service
            .fail_manifest_for("future_plugin_x", LicenseErrorCode::ServerError)
            .await;
        let manager = PluginManager::test_manager(&[], service.clone());

        let error = manager
            .activate("PM-future-plugin-only")
            .await
            .expect_err("the test fails at manifest lookup after selecting the arbitrary code");

        assert_eq!(error.code(), LicenseErrorCode::ServerError);
        assert_eq!(service.manifest_calls().await, ["future_plugin_x"]);
    }

    #[tokio::test]
    async fn plugin_status_exposes_authenticated_license_usage_and_candidates() {
        let service = Arc::new(MockLicenseService::single(
            "analytics_plus",
            activation("analytics_plus", "ap-1"),
        ));
        let manager = PluginManager::test_manager(&["analytics_plus"], service);
        let runtime = manager.runtime_for("analytics_plus").expect("runtime");

        runtime.activate("PM-test-key").await.expect("activate");

        let status = manager.status("analytics_plus").await.expect("status");
        assert_eq!(
            status.license_expires_at.as_deref(),
            Some("2099-12-31T00:00:00Z")
        );
        assert_eq!(status.activation_count, Some(1));
        assert_eq!(status.max_activations, Some(5));
        assert_eq!(status.licensed_plugins, ["analytics_plus"]);
        assert_eq!(status.activation_candidates[0].plugin_code, "next_plugin");
        let status_json = serde_json::to_value(status).expect("plugin status JSON");
        assert_eq!(
            status_json["activation_candidates"],
            serde_json::json!([{
                "plugin_code": "next_plugin",
                "display_name": "Next Plugin",
                "release_id": "next-1",
                "version": "1.0.0"
            }])
        );
        assert!(!status_json.to_string().contains("token"));
    }

    #[tokio::test]
    async fn invalid_license_keeps_the_plugin_inactive_and_returns_a_stable_error() {
        let service = Arc::new(MockLicenseService::new());
        service.deny("logs", LicenseErrorCode::InvalidKey).await;
        let manager = PluginManager::test_manager(&["logs"], service);

        let error = manager
            .activate("PM-invalid")
            .await
            .expect_err("must reject");

        assert_eq!(error.code(), LicenseErrorCode::InvalidKey);
        assert!(!manager.status("logs").await.expect("status").active);
    }

    #[tokio::test]
    async fn heartbeat_persists_authoritative_lease_data() {
        let service = Arc::new(MockLicenseService::single(
            "logs",
            activation("logs", "ent-1"),
        ));
        let manager = PluginManager::test_manager(&["logs"], service);
        let runtime = manager.runtime_for("logs").expect("runtime");
        activate_ready(&runtime, "PM-test-key", "0.1.0").await;

        runtime
            .heartbeat("heartbeat-nonce")
            .await
            .expect("heartbeat");

        let persisted = runtime.persisted_state().await.expect("persisted state");
        assert_eq!(persisted.lease_token, "plt-renewed");
        assert_eq!(persisted.lease_expires_at, "2099-01-08T00:00:00Z");
        assert_eq!(persisted.grace_seconds, 86400);
        assert_eq!(
            persisted.license_expires_at.as_deref(),
            Some("2099-12-31T00:00:00Z")
        );
        assert_eq!(persisted.activation_count, Some(1));
        assert_eq!(persisted.max_activations, Some(5));
        assert_eq!(persisted.licensed_plugins, ["logs"]);
        assert_eq!(
            persisted.activation_candidates[0].plugin_code,
            "next_plugin"
        );

        let status = manager.status("logs").await.expect("status");
        assert_eq!(status.state, LicenseState::Active);
        assert_eq!(
            status.lease_expires_at.as_deref(),
            Some("2099-01-08T00:00:00Z")
        );
        assert_eq!(
            status.license_expires_at.as_deref(),
            Some("2099-12-31T00:00:00Z")
        );
        assert_eq!(status.activation_count, Some(1));
        assert_eq!(status.max_activations, Some(5));
    }

    /// The manual click on "Update" (`PluginManager::refresh`) publishes
    /// `license_expires_at` from `/v1/licenses/status` - the validity of the
    /// LICENSE, which the heartbeat alone does not bring (it only renews the
    /// technical `lease_expires_at`). The two dates are deliberately different
    /// here to prove that the screen never shows the lease in place of the
    /// license.
    #[tokio::test]
    async fn refresh_publishes_the_license_expiry_from_the_status_endpoint() {
        let service = Arc::new(MockLicenseService::single(
            "logs",
            activation("logs", "ent-1"),
        ));
        service
            .set_license_expires_at(Some("2027-09-15T00:00:00.000Z"))
            .await;
        let manager = PluginManager::test_manager(&["logs"], service);
        let runtime = manager.runtime_for("logs").expect("runtime");
        activate_ready(&runtime, "PM-test-key", "0.1.0").await;
        assert_eq!(
            runtime.status().await.license_expires_at.as_deref(),
            Some("2099-12-31T00:00:00Z")
        );

        manager.refresh("logs").await.expect("refresh");

        let status = manager.status("logs").await.expect("status");
        assert_eq!(
            status.license_expires_at.as_deref(),
            Some("2027-09-15T00:00:00.000Z")
        );
        assert_ne!(status.license_expires_at, status.lease_expires_at);
    }

    #[tokio::test]
    async fn transient_heartbeat_failure_enters_degraded_without_deactivating() {
        let service = Arc::new(MockLicenseService::single(
            "logs",
            activation("logs", "ent-1"),
        ));
        let manager = PluginManager::test_manager(&["logs"], service);
        let runtime = manager.runtime_for("logs").expect("runtime");
        activate_ready(&runtime, "PM-test-key", "0.1.0").await;

        runtime.mark_heartbeat_failure(true).await;

        let status = runtime.status().await;
        assert_eq!(status.state, LicenseState::Degraded);
        assert!(
            status.active,
            "a transient failure does not deactivate the plugin"
        );
    }

    #[tokio::test]
    async fn revoked_heartbeat_disables_only_that_plugin() {
        let service = Arc::new(MockLicenseService::new());
        service
            .grant(
                "logs",
                activation("logs", "ent-1"),
                b"plugin-binary".to_vec(),
            )
            .await;
        service
            .grant(
                "sample",
                activation("sample", "sample-1"),
                b"plugin-binary".to_vec(),
            )
            .await;
        let manager = PluginManager::test_manager(&["logs", "sample"], service.clone());
        let logs = manager.runtime_for("logs").expect("runtime");
        let sample = manager.runtime_for("sample").expect("runtime");
        activate_ready(&logs, "PM-logs", "0.1.0").await;
        activate_ready(&sample, "PM-sample", "0.1.0").await;
        service.set_heartbeat_error(LicenseErrorCode::Revoked).await;

        let runtime = manager.runtime_for("logs").expect("runtime");
        let error = runtime.heartbeat("nonce-1").await.expect_err("revoked");

        assert_eq!(error.code(), LicenseErrorCode::Revoked);
        assert!(!manager.status("logs").await.expect("status").active);
        assert!(
            manager.status("sample").await.expect("status").active,
            "the heartbeat of one plugin must not affect the other"
        );
    }

    #[tokio::test]
    async fn persisted_state_never_contains_the_license_key() {
        let service = Arc::new(MockLicenseService::single(
            "logs",
            activation("logs", "ent-1"),
        ));
        let manager = PluginManager::test_manager(&["logs"], service);
        let runtime = manager.runtime_for("logs").expect("runtime");
        activate_ready(&runtime, "PM-secret-license", "0.1.0").await;

        let persisted = serde_json::to_vec(&runtime.persisted_state().await.expect("persisted"))
            .expect("state JSON");

        assert!(!String::from_utf8_lossy(&persisted).contains("PM-secret-license"));
        assert!(String::from_utf8_lossy(&persisted).contains("lease-logs"));
    }

    /// `apply_update` really downloading and restarting the host is integration
    /// tested separately (it needs the real `pom-plugin-host` binary); here only
    /// `detect_update` runs end to end, and `apply_update`'s rejection of an
    /// unconfirmed release is the other branch that touches neither download nor
    /// host.
    #[tokio::test]
    async fn detects_a_plugins_own_update_without_touching_pom_core() {
        let mut updated = activation("logs", "ent-1");
        let service = Arc::new(MockLicenseService::single("logs", updated.clone()));
        let manager = PluginManager::test_manager(&["logs"], service.clone());
        let runtime = manager.runtime_for("logs").expect("runtime");
        activate_ready(&runtime, "PM-test-key", "0.1.0").await;
        assert!(runtime.status().await.available_update.is_none());
        let installed_at = "2026-09-20T10:15:00.000Z".to_owned();
        runtime
            .persisted
            .lock()
            .await
            .as_mut()
            .expect("persisted")
            .installed_at = Some(installed_at.clone());
        runtime.status.write().await.installed_at = Some(installed_at.clone());

        updated.plugin_release_id = "ent-2".into();
        updated.plugin_manifest.release_id = "ent-2".into();
        updated.plugin_manifest.version = "0.2.0".into();
        service
            .grant("logs", updated, b"plugin-binary".to_vec())
            .await;

        runtime.detect_update().await.expect("detect update");
        let available = runtime
            .status()
            .await
            .available_update
            .expect("update should be advertised");
        assert_eq!(available.release_id, "ent-2");
        assert_eq!(available.version, "0.2.0");
        let status = runtime.status().await;
        let checked_at = status
            .update_checked_at
            .expect("successful manifest check timestamp");
        assert!(chrono::DateTime::parse_from_rfc3339(&checked_at).is_ok());
        assert_eq!(status.installed_at.as_deref(), Some(installed_at.as_str()));
        assert_eq!(
            runtime
                .persisted_state()
                .await
                .expect("persisted")
                .installed_at
                .as_deref(),
            Some(installed_at.as_str())
        );
    }

    /// Reproduces the bug reported by the captain: a successful heartbeat must not
    /// erase a real update, even when the server's release_id only changes in the
    /// SemVer build metadata (`+build.N`) - a format the string equality
    /// comparison already handled correctly, but which the heartbeat corrupted by
    /// writing its own `plugin_release_id` as if it were the installed release,
    /// before the following `detect_update` (same click on "Update",
    /// `PluginManager::refresh`) compared against that already tampered baseline.
    /// Without revoking the previous release at any moment.
    #[tokio::test]
    async fn refresh_button_does_not_lose_an_update_signalled_by_heartbeat() {
        let mut updated = activation("logs", "ent-0.1.0+build.1-linux-x86_64");
        let service = Arc::new(MockLicenseService::single("logs", updated.clone()));
        let manager = PluginManager::test_manager(&["logs"], service.clone());
        let runtime = manager.runtime_for("logs").expect("runtime");
        activate_ready(&runtime, "PM-test-key", "0.1.0").await;
        runtime
            .mock_host_ready
            .store(true, std::sync::atomic::Ordering::Relaxed);
        assert!(runtime.status().await.available_update.is_none());

        // The server publishes the next release, with only the build metadata
        // advanced - never revoked, never deactivated.
        updated.plugin_manifest.release_id = "ent-0.1.0+build.2-linux-x86_64".into();
        updated.plugin_manifest.version = "0.1.0+build.2".into();
        service
            .grant("logs", updated, b"plugin-binary".to_vec())
            .await;
        // The server's heartbeat already signals the change, and (as in the
        // reported incident) its own `plugin_release_id` field also advances to
        // the new release - without anything having been downloaded yet.
        service
            .signal_heartbeat_release_change("ent-0.1.0+build.2-linux-x86_64")
            .await;

        manager.refresh("logs").await.expect("refresh");

        let available = runtime
            .status()
            .await
            .available_update
            .expect("the heartbeat cannot erase the real update");
        assert_eq!(available.release_id, "ent-0.1.0+build.2-linux-x86_64");
        assert_eq!(available.version, "0.1.0+build.2");
        // `installed_release_id` only advances with a confirmed download - the
        // heartbeat alone can never claim to have done one.
        assert_eq!(
            runtime
                .persisted_state()
                .await
                .expect("persisted")
                .installed_release_id,
            "ent-0.1.0+build.1-linux-x86_64",
        );
    }

    /// The periodic heartbeat supervisor (`spawn_heartbeat_supervisor`) never
    /// called `detect_update` on its own; a release signaled in the background,
    /// without any click from the operator, must also show up.
    #[tokio::test]
    async fn a_background_heartbeat_alone_also_surfaces_the_update() {
        let mut updated = activation("logs", "ent-1");
        let service = Arc::new(MockLicenseService::single("logs", updated.clone()));
        let manager = PluginManager::test_manager(&["logs"], service.clone());
        let runtime = manager.runtime_for("logs").expect("runtime");
        activate_ready(&runtime, "PM-test-key", "0.1.0").await;
        runtime
            .mock_host_ready
            .store(true, std::sync::atomic::Ordering::Relaxed);

        updated.plugin_manifest.release_id = "ent-2".into();
        updated.plugin_manifest.version = "0.2.0".into();
        service
            .grant("logs", updated, b"plugin-binary".to_vec())
            .await;
        service.signal_heartbeat_release_change("ent-2").await;

        runtime.heartbeat("nonce-1").await.expect("heartbeat");

        let available = runtime
            .status()
            .await
            .available_update
            .expect("the release flagged in the background must show up");
        assert_eq!(available.release_id, "ent-2");
        assert_eq!(
            runtime
                .persisted_state()
                .await
                .expect("persisted")
                .installed_release_id,
            "ent-1",
        );
    }

    #[tokio::test]
    async fn applying_a_different_release_than_advertised_is_rejected_without_downloading() {
        let mut updated = activation("logs", "ent-1");
        let service = Arc::new(MockLicenseService::single("logs", updated.clone()));
        let manager = PluginManager::test_manager(&["logs"], service.clone());
        let runtime = manager.runtime_for("logs").expect("runtime");
        activate_ready(&runtime, "PM-test-key", "0.1.0").await;

        updated.plugin_release_id = "ent-2".into();
        updated.plugin_manifest.release_id = "ent-2".into();
        service
            .grant("logs", updated, b"plugin-binary".to_vec())
            .await;
        runtime.detect_update().await.expect("detect update");

        let error = runtime
            .apply_update("ent-not-confirmed")
            .await
            .expect_err("must require the advertised release");

        assert_eq!(error.code(), LicenseErrorCode::UpdateUnavailable);
        assert_eq!(service.download_calls().await, 0);
    }
    /// Reproduces the bug reported by the captain: a revocation stops the host of
    /// ONE plugin; the next successful heartbeat (self-heal, without the whole
    /// `pom` process restarting) must bring it back up, otherwise Request
    /// Logs/Statistics stay mute indefinitely until the next full restart.
    /// Tests that start a real host change `POM_PLUGIN_HOST` and the fake host's
    /// log, process-wide variables: they run one at a time.
    pub(crate) static REAL_HOST: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

    pub(crate) struct RestoreEnvironment(Vec<(String, Option<std::ffi::OsString>)>);

    impl RestoreEnvironment {
        fn capture(keys: &[&str]) -> Self {
            Self(
                keys.iter()
                    .map(|key| ((*key).to_owned(), std::env::var_os(key)))
                    .collect(),
            )
        }
    }

    impl Drop for RestoreEnvironment {
        fn drop(&mut self) {
            for (key, value) in self.0.drain(..) {
                if let Some(value) = value {
                    std::env::set_var(key, value);
                } else {
                    std::env::remove_var(key);
                }
            }
        }
    }

    /// Where cargo put the `pom-fake-enterprise-plugin-host` [[bin]]: `target/<profile>/`.
    /// The test binary sits below it, in `deps/` (older cargo) or in
    /// `build/node/<hash>/out/` (cargo's newer build-dir layout), so the
    /// directories above the test binary are searched until one holds the helper.
    fn fake_host_path() -> std::path::PathBuf {
        let name = if cfg!(windows) {
            "pom-fake-enterprise-plugin-host.exe"
        } else {
            "pom-fake-enterprise-plugin-host"
        };
        let exe = std::env::current_exe().expect("locate the test binary");
        exe.ancestors()
            .skip(1)
            .map(|dir| dir.join(name))
            .find(|candidate| candidate.is_file())
            .unwrap_or_else(|| {
                exe.parent()
                    .and_then(|deps| deps.parent())
                    .expect("locate the target/<profile> directory")
                    .join(name)
            })
    }

    fn fake_host_binary() -> std::path::PathBuf {
        let fake_host = fake_host_path();
        assert!(
            fake_host.is_file(),
            "helper binary {} was not built; run `cargo test -p node` (not `--lib`) to produce all the [[bin]] targets",
            fake_host.display()
        );
        fake_host
    }

    #[tokio::test]
    async fn a_plugin_message_reaches_only_the_running_target_and_names_the_sender() {
        let _serial = REAL_HOST.lock().await;
        let directory = tempfile::tempdir().expect("tempdir");
        let _environment = RestoreEnvironment::capture(&[
            "POM_HOME",
            "POM_PLUGIN_HOST",
            "POM_FAKE_HOST_LOG",
            "POM_FAKE_HOST_UPSTREAM",
            "POM_FAKE_HOST_READY_ERROR",
        ]);
        let host_log = directory.path().join("host.log");
        let data_dir = directory.path().join("data");
        std::fs::create_dir(&data_dir).expect("create persistent directory");
        std::env::set_var("POM_HOME", directory.path());
        std::env::set_var("POM_PLUGIN_HOST", fake_host_binary());
        std::env::set_var("POM_FAKE_HOST_LOG", &host_log);
        std::env::remove_var("POM_FAKE_HOST_UPSTREAM");
        std::env::remove_var("POM_FAKE_HOST_READY_ERROR");
        let database =
            Arc::new(crate::db::PomDb::open(data_dir.join("pom.db")).expect("open POM database"));
        let service = Arc::new(MockLicenseService::new());
        let manager = PluginManager::test_manager_with_database(
            &["receiver", "sender"],
            service.clone(),
            database.clone(),
        );
        let receiver = manager.runtime_for("receiver").expect("runtime");
        receiver
            .install_development_artifact(b"receiver build", None, None, None)
            .await
            .expect("install the receiving plugin");
        let (before, _) = manager.events_after(None);

        let id = manager
            .send_plugin_message(
                "sender",
                "receiver",
                "index.ready",
                serde_json::json!({"files": 42}),
            )
            .await
            .expect("delivered to the running plugin");

        let (_, events) = manager.events_after(Some(before));
        let [(_, event)] = events.as_slice() else {
            panic!("one event: {events:?}")
        };
        assert_eq!(event["type"], "plugin.message");
        assert_eq!(
            event["target"], "receiver",
            "only the target's screens get it"
        );
        assert_eq!(
            event["payload"],
            serde_json::json!({"id": id, "from": "sender", "type": "index.ready", "payload": {"files": 42}})
        );
        let log = std::fs::read_to_string(&host_log).expect("host log");
        let delivered = log
            .lines()
            .filter(|line| line.starts_with("query ") && line.contains("\"host.event\""))
            .find(|line| line.contains("plugin.message"))
            .expect("the target's native backend got host.event");
        assert!(delivered.contains("\"from\":\"sender\""), "{delivered}");
        assert_eq!(
            manager
                .send_plugin_message("receiver", "sender", "index.ready", serde_json::json!({}))
                .await,
            Err(PluginMessageError::NotInstalled),
            "a plugin that is not installed gets nothing"
        );
        receiver.deactivate().await.expect("uninstall");
    }

    fn plugin_tools_declared() -> enterprise_protocol::PluginTools {
        enterprise_protocol::PluginTools {
            summary: "Messages".into(),
            list: vec![
                enterprise_protocol::PluginTool {
                    name: "send_message".into(),
                    description: "Sends one".into(),
                    input_schema: serde_json::json!({"type": "object"}),
                    destructive: false,
                },
                enterprise_protocol::PluginTool {
                    name: "failing".into(),
                    description: "Always fails".into(),
                    input_schema: serde_json::json!({"type": "object"}),
                    destructive: false,
                },
                enterprise_protocol::PluginTool {
                    name: "big_reply".into(),
                    description: "Too much".into(),
                    input_schema: serde_json::json!({"type": "object"}),
                    destructive: false,
                },
            ],
        }
    }

    /// A manager whose plugin `chat` runs the fake host with declared tools.
    pub(crate) async fn plugin_tools_manager(
        directory: &tempfile::TempDir,
    ) -> (Arc<PluginManager>, Arc<PluginRuntime>, RestoreEnvironment) {
        let environment = RestoreEnvironment::capture(&[
            "POM_HOME",
            "POM_PLUGIN_HOST",
            "POM_FAKE_HOST_LOG",
            "POM_FAKE_HOST_UPSTREAM",
            "POM_FAKE_HOST_READY_ERROR",
        ]);
        let data_dir = directory.path().join("data");
        std::fs::create_dir(&data_dir).expect("create persistent directory");
        std::env::set_var("POM_HOME", directory.path());
        std::env::set_var("POM_PLUGIN_HOST", fake_host_binary());
        std::env::set_var("POM_FAKE_HOST_LOG", directory.path().join("host.log"));
        std::env::remove_var("POM_FAKE_HOST_UPSTREAM");
        std::env::remove_var("POM_FAKE_HOST_READY_ERROR");
        let database =
            Arc::new(crate::db::PomDb::open(data_dir.join("pom.db")).expect("open POM database"));
        let manager = PluginManager::test_manager_with_database(
            &["chat", "idle"],
            Arc::new(MockLicenseService::new()),
            database,
        );
        let chat = manager.runtime_for("chat").expect("runtime");
        (manager, chat, environment)
    }

    /// A new manager over the database of [`plugin_tools_manager`]: what a
    /// node restart sees. The environment that manager set stays in force.
    pub(crate) fn plugin_tools_restart(
        directory: &tempfile::TempDir,
    ) -> (Arc<PluginManager>, Arc<PluginRuntime>) {
        let database = Arc::new(
            crate::db::PomDb::open(directory.path().join("data").join("pom.db"))
                .expect("reopen POM database"),
        );
        let manager = PluginManager::test_manager_with_database(
            &["chat", "idle"],
            Arc::new(MockLicenseService::new()),
            database,
        );
        let chat = manager.runtime_for("chat").expect("runtime");
        (manager, chat)
    }

    /// Installs `runtime` with the declared tools, for tests outside this module.
    pub(crate) async fn plugin_tools_install(runtime: &PluginRuntime) {
        runtime
            .install_development_artifact(b"tools build", None, Some(plugin_tools_declared()), None)
            .await
            .expect("install");
    }

    /// Uninstalls `runtime`, for tests outside this module.
    pub(crate) async fn plugin_tools_uninstall(runtime: &PluginRuntime) {
        runtime.deactivate().await.expect("uninstall");
    }

    fn plugin_tools_caller(plugin: Option<&str>) -> crate::plugin_tools::Caller {
        crate::plugin_tools::Caller {
            profile: "admin".into(),
            plugin: plugin.map(str::to_owned),
        }
    }

    #[tokio::test]
    async fn plugin_tools_only_active_plugins_offer_tools() {
        let _serial = REAL_HOST.lock().await;
        let directory = tempfile::tempdir().expect("tempdir");
        let (manager, chat, _environment) = plugin_tools_manager(&directory).await;
        assert!(crate::plugin_tools::groups(&manager).await.is_empty());
        chat.install_development_artifact(b"chat build", None, Some(plugin_tools_declared()), None)
            .await
            .expect("install");
        let groups = crate::plugin_tools::groups(&manager).await;
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].code, "chat");
        assert_eq!(groups[0].summary, "Messages");
        assert_eq!(groups[0].tools[0].name, "send_message");
        chat.deactivate().await.expect("uninstall");
        assert!(crate::plugin_tools::groups(&manager).await.is_empty());
    }

    #[tokio::test]
    async fn plugin_tools_a_call_reaches_rpc_tools_call_with_name_and_arguments() {
        let _serial = REAL_HOST.lock().await;
        let directory = tempfile::tempdir().expect("tempdir");
        let (manager, chat, _environment) = plugin_tools_manager(&directory).await;
        chat.install_development_artifact(b"chat build", None, Some(plugin_tools_declared()), None)
            .await
            .expect("install");
        let blocks = crate::plugin_tools::call_plugins(
            &manager,
            "chat.send_message",
            serde_json::json!({"to": "ana"}),
            plugin_tools_caller(Some("agenda")),
        )
        .await
        .expect("call");
        // A plain JSON reply is one text block: the fake host echoes the query.
        assert!(!blocks.is_error);
        let [block] = blocks.content.as_slice() else {
            panic!("one block: {blocks:?}")
        };
        let echoed: serde_json::Value =
            serde_json::from_str(block["text"].as_str().expect("text")).expect("json");
        assert_eq!(echoed["operation"], "rpc.tools.call");
        assert_eq!(
            echoed["params"],
            serde_json::json!({"name": "send_message", "arguments": {"to": "ana"}})
        );
        assert_eq!(echoed["profile"], "admin");
        assert_eq!(echoed["caller_plugin"], "agenda");
        let plain = crate::plugin_tools::call_plugins(
            &manager,
            "chat.send_message",
            serde_json::json!({}),
            plugin_tools_caller(None),
        )
        .await
        .expect("call");
        assert!(plain.content[0]["text"]
            .as_str()
            .unwrap()
            .contains("\"caller_plugin\":null"));
        chat.deactivate().await.expect("uninstall");
    }

    #[tokio::test]
    async fn plugin_tools_a_reply_over_1_mib_is_an_error_and_an_unknown_tool_is_not_found() {
        let _serial = REAL_HOST.lock().await;
        let directory = tempfile::tempdir().expect("tempdir");
        let (manager, chat, _environment) = plugin_tools_manager(&directory).await;
        chat.install_development_artifact(b"chat build", None, Some(plugin_tools_declared()), None)
            .await
            .expect("install");
        let big = crate::plugin_tools::call_plugins(
            &manager,
            "chat.big_reply",
            serde_json::json!({}),
            plugin_tools_caller(None),
        )
        .await;
        assert!(
            matches!(big, Err(crate::plugin_tools::ToolError::Failed(_))),
            "{big:?}"
        );
        for name in [
            "chat.nope",
            "nochat.send_message",
            "idle.send_message",
            "send_message",
        ] {
            let result = crate::plugin_tools::call_plugins(
                &manager,
                name,
                serde_json::json!({}),
                plugin_tools_caller(None),
            )
            .await;
            assert_eq!(
                result,
                Err(crate::plugin_tools::ToolError::NotFound),
                "{name}"
            );
        }
        chat.deactivate().await.expect("uninstall");
    }

    #[tokio::test]
    async fn plugin_tools_an_is_error_reply_keeps_its_blocks_and_a_stopped_host_is_not_running() {
        let _serial = REAL_HOST.lock().await;
        let directory = tempfile::tempdir().expect("tempdir");
        let (manager, chat, _environment) = plugin_tools_manager(&directory).await;
        chat.install_development_artifact(b"chat build", None, Some(plugin_tools_declared()), None)
            .await
            .expect("install");
        let output = crate::plugin_tools::call_plugins(
            &manager,
            "chat.failing",
            serde_json::json!({}),
            plugin_tools_caller(None),
        )
        .await
        .expect("a tool error is an output, not a node error");
        assert!(output.is_error);
        assert_eq!(
            output.content,
            vec![serde_json::json!({"type": "text", "text": "no such chat"})]
        );
        // A resident plugin whose process stopped (crashed, or closed by the
        // operator) is started for the call, as an on-demand one would be.
        chat.stop_host_for_test().await;
        let restarted = crate::plugin_tools::call_plugins(
            &manager,
            "chat.send_message",
            serde_json::json!({}),
            plugin_tools_caller(None),
        )
        .await
        .expect("the stopped resident plugin starts for the call");
        assert!(!restarted.is_error);
        assert!(chat.status().await.running);
        chat.deactivate().await.expect("uninstall");
    }

    #[tokio::test]
    async fn plugin_tools_deactivating_fires_tools_changed() {
        let _serial = REAL_HOST.lock().await;
        let directory = tempfile::tempdir().expect("tempdir");
        let (manager, chat, _environment) = plugin_tools_manager(&directory).await;
        let mut changed = manager.tools_changed();
        chat.install_development_artifact(b"chat build", None, Some(plugin_tools_declared()), None)
            .await
            .expect("install");
        changed.try_recv().expect("installing fires it");
        chat.deactivate().await.expect("uninstall");
        changed.try_recv().expect("deactivating fires it");
    }

    #[tokio::test]
    async fn a_github_install_starts_its_host_inside_the_release_sandbox() {
        let _serial = REAL_HOST.lock().await;
        let directory = tempfile::tempdir().expect("tempdir");
        let _environment = RestoreEnvironment::capture(&[
            "POM_HOME",
            "POM_PLUGIN_HOST",
            "POM_FAKE_HOST_LOG",
            "POM_FAKE_HOST_UPSTREAM",
            "POM_FAKE_HOST_READY_ERROR",
        ]);
        let host_log = directory.path().join("host.log");
        let data_dir = directory.path().join("data");
        std::fs::create_dir(&data_dir).expect("create persistent directory");
        std::env::set_var("POM_HOME", directory.path());
        std::env::set_var("POM_PLUGIN_HOST", fake_host_binary());
        std::env::set_var("POM_FAKE_HOST_LOG", &host_log);
        std::env::remove_var("POM_FAKE_HOST_UPSTREAM");
        std::env::remove_var("POM_FAKE_HOST_READY_ERROR");
        let database =
            Arc::new(crate::db::PomDb::open(data_dir.join("pom.db")).expect("open POM database"));
        let service = Arc::new(MockLicenseService::new());
        let manager =
            PluginManager::test_manager_with_database(&["public_plugin"], service, database);
        let runtime = manager.runtime_for("public_plugin").expect("runtime");

        let bytes = b"public release artifact".to_vec();
        // It asks for the node's tools: the node's `/mcp` key follows the
        // installed release, never a list of plugin codes.
        let sandbox = enterprise_protocol::PluginSandbox {
            mcp: true,
            ..Default::default()
        };
        assert_eq!(
            manager.mcp_requests().await,
            vec![("public_plugin".to_owned(), false)]
        );
        let manifest: crate::plugin_github::GithubPluginManifest =
            serde_json::from_value(serde_json::json!({
                "schema": 1, "plugin_code": "public_plugin", "release_id": "v1.0.0",
                "version": "1.0.0", "os": "linux", "arch": "x86_64", "plugin_abi": 1,
                "asset": "plugin.so",
                "sha256": format!("sha256:{}", hex::encode(sha2::Sha256::digest(&bytes))),
                "size": bytes.len(), "sandbox": sandbox,
            }))
            .expect("release manifest");
        let repository = crate::plugin_github::GithubRepository {
            id: "r".into(),
            repository_url: "https://github.com/o/p".into(),
            manifest_path: "release/manifest.json".into(),
            manifest: serde_json::from_value(serde_json::json!({
                "schema": 1, "plugin_code": "public_plugin", "display_name": "Public",
                "plugin_abi": 1, "feature_set": [], "artifacts": {}
            }))
            .unwrap(),
            ui_manifest: None,
            releases: vec![],
            description: Default::default(),
            screenshot_urls: vec![],
            checked_at: String::new(),
            check_error: None,
        };
        runtime
            .install_public_github_release(
                &repository,
                crate::plugin_github::DownloadedRelease { manifest, bytes },
            )
            .await
            .expect("install the GitHub release");

        let status = runtime.status().await;
        assert!(status.active && status.public_install);
        assert_eq!(status.sandbox, Some(sandbox));
        assert_eq!(
            manager.mcp_requests().await,
            vec![("public_plugin".to_owned(), true)]
        );
        let log = std::fs::read_to_string(&host_log).expect("host log");
        assert_eq!(
            log.lines()
                .filter(|line| line.starts_with("POM_PLUGIN_SANDBOX="))
                .last(),
            Some("POM_PLUGIN_SANDBOX=set"),
            "the freshly installed release runs inside its sandbox: {log}"
        );
    }

    #[tokio::test]
    async fn a_local_development_install_runs_without_granting_or_deactivating_a_license() {
        let _serial = REAL_HOST.lock().await;
        let directory = tempfile::tempdir().expect("tempdir");
        let _environment = RestoreEnvironment::capture(&[
            "POM_HOME",
            "POM_PLUGIN_HOST",
            "POM_FAKE_HOST_LOG",
            "POM_FAKE_HOST_UPSTREAM",
            "POM_FAKE_HOST_READY_ERROR",
        ]);
        let host_log = directory.path().join("host.log");
        let data_dir = directory.path().join("data");
        std::fs::create_dir(&data_dir).expect("create persistent directory");
        std::env::set_var("POM_HOME", directory.path());
        std::env::set_var("POM_PLUGIN_HOST", fake_host_binary());
        std::env::set_var("POM_FAKE_HOST_LOG", &host_log);
        std::env::remove_var("POM_FAKE_HOST_UPSTREAM");
        std::env::remove_var("POM_FAKE_HOST_READY_ERROR");

        let database =
            Arc::new(crate::db::PomDb::open(data_dir.join("pom.db")).expect("open POM database"));
        let service = Arc::new(MockLicenseService::new());
        let manager = PluginManager::test_manager_with_database(
            &["local_plugin"],
            service.clone(),
            database.clone(),
        );
        let runtime = manager.runtime_for("local_plugin").expect("runtime");

        let sandbox = enterprise_protocol::PluginSandbox {
            gpu: true,
            ..Default::default()
        };
        runtime
            .install_development_artifact(
                b"local development artifact",
                Some(sandbox.clone()),
                None,
                None,
            )
            .await
            .expect("install local development build");

        let status = runtime.status().await;
        assert!(status.active, "the local plugin host should be ready");
        assert!(status.development_install);
        assert_eq!(
            status.sandbox,
            Some(sandbox),
            "the screen reads the declared sandbox"
        );
        let log = std::fs::read_to_string(&host_log).expect("host log");
        assert_eq!(
            log.lines()
                .filter(|line| line.starts_with("POM_PLUGIN_SANDBOX="))
                .last(),
            Some("POM_PLUGIN_SANDBOX=set"),
            "the first install starts its host inside the declared sandbox: {log}"
        );
        let saved = database
            .local_setting_json("plugin_dev_install:local_plugin")
            .expect("development install lookup")
            .expect("development install saved");
        assert!(saved.contains("\"sandbox\""), "{saved}");
        assert_eq!(status.state, LicenseState::NeedsActivation);
        assert!(status.features.is_empty());
        assert!(status.licensed_plugins.is_empty());
        assert!(database
            .local_setting_json("plugin_dev_install:local_plugin")
            .expect("development install lookup")
            .is_some());
        assert!(database
            .local_setting_json("plugin_license:local_plugin")
            .expect("license lookup")
            .is_none());

        runtime.deactivate().await.expect("uninstall local build");
        assert_eq!(service.deactivate_calls().await, 0);
        assert!(database
            .local_setting_json("plugin_dev_install:local_plugin")
            .expect("development install lookup")
            .is_none());
        assert!(!runtime.status().await.active);
    }

    #[tokio::test]
    async fn logs_activation_passes_logs_db_in_the_pom_database_directory() {
        let _serial = REAL_HOST.lock().await;
        let directory = tempfile::tempdir().expect("tempdir");
        let _environment = RestoreEnvironment::capture(&[
            "POM_HOME",
            "POM_PLUGIN_HOST",
            "POM_FAKE_HOST_LOG",
            "POM_FAKE_HOST_UPSTREAM",
            "POM_FAKE_HOST_READY_ERROR",
        ]);
        let host_log = directory.path().join("host.log");
        let data_dir = directory.path().join("data");
        std::fs::create_dir(&data_dir).expect("create the persistent directory");
        std::env::set_var("POM_HOME", directory.path());
        std::env::set_var("POM_PLUGIN_HOST", fake_host_binary());
        std::env::set_var("POM_FAKE_HOST_LOG", &host_log);
        std::env::remove_var("POM_FAKE_HOST_UPSTREAM");
        std::env::remove_var("POM_FAKE_HOST_READY_ERROR");

        let database = Arc::new(
            crate::db::PomDb::open(data_dir.join("pom.db")).expect("open the POM database"),
        );
        let service = Arc::new(MockLicenseService::single(
            "logs",
            activation("logs", "ent-1"),
        ));
        let manager = PluginManager::test_manager_with_database(&["logs"], service, database);

        assert_eq!(
            manager
                .activate("PM-test-key")
                .await
                .expect("activate plugin"),
            vec!["logs"]
        );
        let expected_path = data_dir.join("logs.db");
        let host_log = std::fs::read_to_string(&host_log).expect("ler log do host");
        assert!(host_log.contains(&format!("POM_PLUGIN_DB={}", expected_path.display())));
        assert!(!host_log.contains("enterprise.db"));
        manager
            .runtime_for("logs")
            .expect("runtime")
            .stop_host_for_test()
            .await;
    }

    #[tokio::test]
    async fn failed_plugin_host_handshake_keeps_license_valid_but_not_ready() {
        let _serial = REAL_HOST.lock().await;
        let directory = tempfile::tempdir().expect("tempdir");
        let _environment = RestoreEnvironment::capture(&[
            "POM_HOME",
            "POM_PLUGIN_HOST",
            "POM_FAKE_HOST_LOG",
            "POM_FAKE_HOST_UPSTREAM",
            "POM_FAKE_HOST_READY_ERROR",
        ]);
        let host_log = directory.path().join("host.log");
        std::env::set_var("POM_HOME", directory.path());
        std::env::set_var("POM_PLUGIN_HOST", fake_host_binary());
        std::env::set_var("POM_FAKE_HOST_LOG", &host_log);
        std::env::remove_var("POM_FAKE_HOST_UPSTREAM");
        std::env::set_var(
            "POM_FAKE_HOST_READY_ERROR",
            "plugin refused the configuration",
        );

        let database = Arc::new(
            crate::db::PomDb::open(directory.path().join("pom.db")).expect("open the POM database"),
        );
        let service = Arc::new(MockLicenseService::single(
            "logs",
            activation("logs", "ent-1"),
        ));
        let manager =
            PluginManager::test_manager_with_database(&["logs"], service, database.clone());

        let error = manager
            .activate("PM-test-key")
            .await
            .expect_err("a refused handshake must fail the installation");
        let status = manager.status("logs").await.expect("status");
        assert_eq!(
            error.code(),
            LicenseErrorCode::ServerError,
            "an installation failure must come back as an error: {error}"
        );
        assert_eq!(status.state, LicenseState::Active, "license stays valid");
        assert!(
            !status.active,
            "a refused handshake does not leave the plugin ready"
        );
        assert!(status.installed_at.is_none());
        assert!(!status.has_feature("request_logs"));
        assert!(
            status
                .installation_error
                .as_deref()
                .is_some_and(|message| message
                    .contains("plugin host refused ready: plugin refused the configuration")),
            "installation_error={:?}; host_log={}",
            status.installation_error,
            std::fs::read_to_string(&host_log).unwrap_or_default()
        );
        let persisted = database
            .local_setting_json("plugin_license:logs")
            .expect("read persisted state")
            .expect("persisted license state");
        assert!(persisted.contains("plugin refused the configuration"));

        // "Try again" keeps the reason while the host still refuses, then
        // finishes the same activation, with no license key.
        let error = manager
            .retry_failed_start("logs")
            .await
            .expect_err("still refused");
        assert!(
            error.contains("plugin refused the configuration"),
            "{error}"
        );
        std::env::remove_var("POM_FAKE_HOST_READY_ERROR");
        manager.retry_failed_start("logs").await.expect("retry");
        let status = manager.status("logs").await.expect("status");
        assert!(status.active, "{status:?}");
        assert_eq!(status.installation_error, None);

        // The operator's choice to leave the sandbox restarts the process, is
        // kept in the database, and goes away with the plugin.
        assert!(!status.sandbox_off);
        manager
            .set_sandbox_off("logs", true)
            .await
            .expect("sandbox off");
        let status = manager.status("logs").await.expect("status");
        assert!(status.sandbox_off && status.running, "{status:?}");
        assert_eq!(
            database
                .local_setting_json("plugin_unsandboxed:logs")
                .unwrap()
                .as_deref(),
            Some("true")
        );
        manager.deactivate("logs").await.expect("deactivate");
        assert_eq!(
            database
                .local_setting_json("plugin_unsandboxed:logs")
                .unwrap(),
            None
        );
        assert!(!manager.status("logs").await.expect("status").sandbox_off);
    }

    /// The node context (`host.configure`) reaches the host on startup, on
    /// restart and when it changes; and the UI proxy forwards through the real
    /// router to the server the plugin announces in `ui.upstream`.
    #[tokio::test]
    async fn host_context_and_ui_proxy_reach_a_real_plugin_host() {
        let _serial = REAL_HOST.lock().await;
        // "Plugin" web server: returns what it received.
        let upstream = axum::Router::new().fallback(|request: axum::extract::Request| async move {
            let token = request
                .headers()
                .get(crate::plugin_proxy::PROXY_TOKEN_HEADER)
                .and_then(|value| value.to_str().ok())
                .unwrap_or_default()
                .to_owned();
            axum::Json(serde_json::json!({
                "uri": request.uri().to_string(),
                "token": token,
                "cookie": request.headers().contains_key("cookie"),
            }))
        });
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let upstream_port = listener.local_addr().unwrap().port();
        tokio::spawn(async move { axum::serve(listener, upstream).await });

        let dir = tempfile::tempdir().expect("tempdir");
        let plugin_path = dir.path().join("logs-plugin.bin");
        std::fs::write(&plugin_path, b"fake-plugin").expect("write fake plugin");
        let host_log = dir.path().join("host.log");
        let token = "t".repeat(32);
        // SAFETY: serialized by `REAL_HOST`.
        std::env::set_var("POM_PLUGIN_HOST", fake_host_binary());
        std::env::set_var("POM_FAKE_HOST_LOG", &host_log);
        std::env::set_var(
            "POM_FAKE_HOST_UPSTREAM",
            serde_json::json!({"status": "ready", "port": upstream_port, "token": token})
                .to_string(),
        );

        let db = Arc::new(
            crate::db::PomDb::open(dir.path().join("pom.db")).expect("open the test database"),
        );
        let service = Arc::new(MockLicenseService::single(
            "logs",
            activation("logs", "ent-1"),
        ));
        let manager = PluginManager::test_manager_with_database(&["logs"], service.clone(), db);
        let context = |key: &str| {
            serde_json::json!({
                "gateway": {
                    "openai_base_url": "http://127.0.0.1:8080/v1",
                    "api_key": key
                },
                "workspace_root": "/data/workspace"
            })
        };
        manager.set_host_context(context("sk-first")).await;

        let runtime = manager.runtime_for("logs").expect("runtime");
        activate_ready(&runtime, "PM-test-key", "0.1.0").await;
        {
            let mut persisted = runtime.persisted.lock().await;
            persisted.as_mut().unwrap().plugin_path =
                Some(plugin_path.to_string_lossy().into_owned());
        }
        let persisted = runtime.persisted_state().await.expect("persisted");
        runtime.ensure_host_running(&persisted).await;
        let configures = |key: &str| {
            std::fs::read_to_string(&host_log)
                .unwrap_or_default()
                .lines()
                .filter(|line| line.contains("\"host.configure\"") && line.contains(key))
                .count()
        };
        assert_eq!(
            configures("sk-first"),
            1,
            "a freshly started host receives the context"
        );
        assert!(std::fs::read_to_string(&host_log)
            .unwrap_or_default()
            .contains("/data/workspace"));

        manager.set_host_context(context("sk-first")).await;
        assert_eq!(configures("sk-first"), 1, "an equal context is not resent");
        manager.set_host_context(context("sk-second")).await;
        assert_eq!(
            configures("sk-second"),
            1,
            "a running host receives the new context"
        );

        let mut state = crate::gateway::testkit::state_with("eu", vec![]).await;
        state.plugins = manager.clone();
        let app = axum::Router::new()
            .merge(crate::webui::routes())
            .with_state(state);
        let request = |uri: &str, origin: Option<&str>| {
            let mut builder = axum::http::Request::get(uri)
                .header("host", "salem:8080")
                .header("cookie", "pom_admin_session=secret");
            if let Some(origin) = origin {
                builder = builder.header("origin", origin);
            }
            builder.body(axum::body::Body::empty()).unwrap()
        };
        use tower::ServiceExt;

        let response = app
            .clone()
            .oneshot(request("/api/ui/plugins/logs/proxy/hello?x=1", None))
            .await
            .unwrap();
        assert_eq!(response.status(), axum::http::StatusCode::OK);
        let body = crate::gateway::testkit::body_of(response).await;
        assert_eq!(body["uri"], "/hello?x=1");
        assert_eq!(body["token"], token.as_str());
        assert_eq!(
            body["cookie"], false,
            "the POM session does not reach the plugin"
        );

        let root = app
            .clone()
            .oneshot(request(
                "/api/ui/plugins/logs/proxy/?folder=/workspace",
                None,
            ))
            .await
            .unwrap();
        assert_eq!(root.status(), axum::http::StatusCode::OK);
        let root_body = crate::gateway::testkit::body_of(root).await;
        assert_eq!(root_body["uri"], "/?folder=/workspace");

        let forged = app
            .clone()
            .oneshot(request(
                "/api/ui/plugins/logs/proxy/hello",
                Some("http://evil.example"),
            ))
            .await
            .unwrap();
        assert_eq!(forged.status(), axum::http::StatusCode::FORBIDDEN);

        let unknown = app
            .clone()
            .oneshot(request("/api/ui/plugins/nope/proxy/hello", None))
            .await
            .unwrap();
        assert_eq!(unknown.status(), axum::http::StatusCode::NOT_FOUND);

        // Plugin RPC: the body reaches `rpc.<op>` with the node profile.
        let rpc = |uri: &str, body: &str, origin: Option<&str>| {
            let mut builder = axum::http::Request::post(uri)
                .header("host", "salem:8080")
                .header("content-type", "application/json");
            if let Some(origin) = origin {
                builder = builder.header("origin", origin);
            }
            builder
                .body(axum::body::Body::from(body.to_owned()))
                .unwrap()
        };
        let reply = app
            .clone()
            .oneshot(rpc(
                "/api/ui/plugins/logs/rpc/directory.set_node",
                r#"{"node_id":"n1","person":"Ana"}"#,
                Some("http://salem:8080"),
            ))
            .await
            .unwrap();
        assert_eq!(reply.status(), axum::http::StatusCode::OK);
        let reply = crate::gateway::testkit::body_of(reply).await;
        assert_eq!(reply["operation"], "rpc.directory.set_node");
        assert_eq!(reply["params"]["person"], "Ana");
        assert!(reply["profile"].is_string());
        assert!(reply["node_id"].is_string());
        for (uri, body, origin, status) in [
            (
                "/api/ui/plugins/logs/rpc/insights",
                "{}",
                Some("http://evil.example"),
                axum::http::StatusCode::FORBIDDEN,
            ),
            (
                "/api/ui/plugins/logs/rpc/Bad.Op",
                "{}",
                None,
                axum::http::StatusCode::BAD_REQUEST,
            ),
            (
                "/api/ui/plugins/logs/rpc/insights",
                "not json",
                None,
                axum::http::StatusCode::BAD_REQUEST,
            ),
            (
                "/api/ui/plugins/nope/rpc/insights",
                "{}",
                None,
                axum::http::StatusCode::BAD_GATEWAY,
            ),
        ] {
            let response = app.clone().oneshot(rpc(uri, body, origin)).await.unwrap();
            assert_eq!(response.status(), status, "{uri} {body}");
        }

        runtime.stop_host_for_test().await;
        runtime.ensure_host_running(&persisted).await;
        assert_eq!(
            configures("sk-second"),
            2,
            "a restarted host receives the current context"
        );
        std::env::remove_var("POM_FAKE_HOST_UPSTREAM");
        runtime.stop_host_for_test().await;
    }

    #[test]
    fn host_context_payload_includes_the_shared_workspace_root() {
        let context = host_context_payload(
            8080,
            "sk-test",
            "/data/workspace",
            &[],
            &HashMap::new(),
            None,
        );
        assert_eq!(
            context.get("workspace_root").and_then(Value::as_str),
            Some("/data/workspace")
        );
        assert_eq!(
            context.get("host_api_base_url").and_then(Value::as_str),
            Some("http://127.0.0.1:8080/api/plugin-host")
        );
    }

    #[test]
    fn plugin_host_gets_only_its_own_mcp_key() {
        let keys = HashMap::from([
            ("harness".to_owned(), "harness-secret".to_owned()),
            ("openmausbot".to_owned(), "openmausbot-secret".to_owned()),
        ]);
        let shared = host_context_payload(8080, "chat-key", "/w", &[], &keys, None);
        let harness = plugin_host_context(shared.clone(), "harness");
        assert_eq!(harness["gateway"]["api_key"], "chat-key");
        assert_eq!(harness["mcp"]["url"], "http://127.0.0.1:8080/mcp");
        assert_eq!(harness["mcp"]["api_key"], "harness-secret");
        assert!(harness.to_string().contains("harness-secret"));
        assert!(!harness.to_string().contains("openmausbot-secret"));

        let other = plugin_host_context(shared, "other-plugin");
        assert!(other.get("mcp").is_none());
        assert!(other.to_string().contains("chat-key"));
        assert!(!other.to_string().contains("harness-secret"));
        assert!(!other.to_string().contains("openmausbot-secret"));
    }

    #[test]
    fn host_context_names_the_host_api_socket_when_the_node_has_one() {
        let context = host_context_payload(
            8080,
            "sk",
            "/w",
            &[],
            &HashMap::new(),
            Some("/data/.pom-host-api.sock"),
        );
        assert_eq!(context["host_api_socket"], "/data/.pom-host-api.sock");
        let context = host_context_payload(8080, "sk", "/w", &[], &HashMap::new(), None);
        assert!(
            context.get("host_api_socket").is_none(),
            "absent, as before"
        );
    }

    #[test]
    fn host_context_carries_the_model_dirs() {
        let dirs = vec!["/models/a".to_owned(), "/models/b".to_owned()];
        let context = host_context_payload(
            8080,
            "sk-test",
            "/data/workspace",
            &dirs,
            &HashMap::new(),
            None,
        );
        assert_eq!(
            context["model_dirs"],
            serde_json::json!(["/models/a", "/models/b"])
        );
    }

    #[test]
    fn plugins_never_get_an_ollama_store_as_a_model_folder() {
        let root = tempfile::tempdir().unwrap();
        let ollama = root.path().join("ollama");
        std::fs::create_dir_all(ollama.join("manifests/registry")).unwrap();
        std::fs::create_dir_all(ollama.join("blobs")).unwrap();
        std::fs::write(ollama.join("blobs/sha256-0"), b"x").unwrap();
        let full = root.path().join("full");
        std::fs::create_dir_all(&full).unwrap();
        assert_eq!(
            plugin_model_dirs(&[ollama, full.clone()]),
            [full.to_string_lossy().into_owned()]
        );
    }

    #[tokio::test]
    async fn heartbeat_success_restarts_the_stopped_plugin_host() {
        let _serial = REAL_HOST.lock().await;
        // `CARGO_BIN_EXE_*` is only injected in integration tests
        // (`tests/*.rs`); this is a unit test inside the `pom` binary, so we
        // locate the helper binary beside cargo's output directory, the way
        // `plugin_host::host_executable` locates the real `pom-plugin-host` (see
        // `fake_host_path`).
        let fake_host = fake_host_path();
        assert!(
            fake_host.is_file(),
            "helper binary {} was not built; run `cargo test -p node` (not `--lib`) to produce all the [[bin]] targets",
            fake_host.display()
        );
        let dir = tempfile::tempdir().expect("tempdir");
        let plugin_path = dir.path().join("logs-plugin.bin");
        std::fs::write(&plugin_path, b"fake-plugin").expect("write fake plugin");
        let host_log = dir.path().join("ingest.log");

        // SAFETY: no other test in this suite reads or writes
        // POM_PLUGIN_HOST/POM_FAKE_HOST_LOG; only this one exercises a real
        // PluginHost::start().
        std::env::set_var("POM_PLUGIN_HOST", fake_host);
        std::env::set_var("POM_FAKE_HOST_LOG", &host_log);

        let db = Arc::new(
            crate::db::PomDb::open(dir.path().join("pom.db")).expect("open the test database"),
        );
        let service = Arc::new(MockLicenseService::single(
            "logs",
            activation("logs", "ent-1"),
        ));
        // `test_manager_with_database` does not trigger the boot `restore()` (see
        // `from_codes`): here the state is built by hand just below, and a
        // concurrent restore would overwrite it from the database at an instant
        // outside the test's control.
        let manager = PluginManager::test_manager_with_database(&["logs"], service.clone(), db);
        let runtime = manager.runtime_for("logs").expect("runtime");
        activate_ready(&runtime, "PM-test-key", "0.1.0").await;
        {
            let mut persisted = runtime.persisted.lock().await;
            persisted.as_mut().unwrap().plugin_path =
                Some(plugin_path.to_string_lossy().into_owned());
        }

        let persisted = runtime.persisted_state().await.expect("persisted");
        runtime.ensure_host_running(&persisted).await;
        assert!(
            runtime.host.lock().await.is_some(),
            "the host should start on the first activation"
        );

        service.set_heartbeat_error(LicenseErrorCode::Revoked).await;
        runtime
            .heartbeat("nonce-revoke")
            .await
            .expect_err("the heartbeat must reflect the revocation");
        assert!(
            runtime.host.lock().await.is_none(),
            "the host should stop when the license is revoked"
        );
        assert!(!runtime.status().await.active);

        service.clear_heartbeat_error().await;
        runtime
            .heartbeat("nonce-self-heal")
            .await
            .expect("the self-heal heartbeat must succeed");

        assert!(
            runtime.host.lock().await.is_some(),
            "a successful heartbeat should restart the host without restarting the pom process"
        );
        assert!(runtime.status().await.active);

        assert!(
            runtime
                .ingest_audit_event(crate::reqlog::AuditEvent::Begin(
                    crate::reqlog::AuditRequest {
                        id: "req-1".into(),
                        received_at: "2099-01-01T00:00:00Z".into(),
                        route: "/api/generate".into(),
                        model: "test-model".into(),
                        caller: crate::reqlog::Caller::anonymous(),
                        entry_node_id: "node-a".into(),
                        prompt: "olá".into(),
                        request_details: serde_json::json!({}),
                    }
                ))
                .await,
            "ingest should work with the restored host"
        );
        let events = std::fs::read_to_string(&host_log).expect("ler log do fake host");
        assert!(
            events.contains("req-1"),
            "audit event should have reached the restarted host"
        );
    }

    /// An on-demand plugin (manifest with `lifecycle: on_demand`) does not have its
    /// process restarted by boot or heartbeat: only `open_on_demand` starts the
    /// host, `close_on_demand` stops it, and the installation and license stay.
    #[tokio::test]
    async fn an_on_demand_plugin_runs_only_while_opened() {
        let _serial = REAL_HOST.lock().await;
        let fake_host = fake_host_path();
        assert!(
            fake_host.is_file(),
            "helper binary {} was not built; run `cargo test -p node` (not `--lib`)",
            fake_host.display()
        );
        let dir = tempfile::tempdir().expect("tempdir");
        let plugin_path = dir.path().join("harness-plugin.bin");
        std::fs::write(&plugin_path, b"fake-plugin").expect("escrever plugin fake");
        let host_log = dir.path().join("ingest.log");

        // SAFETY: same criterion as the restart test above; `REAL_HOST` serializes.
        std::env::set_var("POM_PLUGIN_HOST", fake_host);
        std::env::set_var("POM_FAKE_HOST_LOG", &host_log);

        let db = Arc::new(
            crate::db::PomDb::open(dir.path().join("pom.db")).expect("abrir banco de teste"),
        );
        let service = Arc::new(MockLicenseService::single(
            "harness",
            activation("harness", "ent-1"),
        ));
        let manager = PluginManager::test_manager_with_database(&["harness"], service.clone(), db);
        let runtime = manager.runtime_for("harness").expect("runtime");
        activate_ready(&runtime, "PM-test-key", "0.1.0").await;
        {
            let mut persisted = runtime.persisted.lock().await;
            persisted.as_mut().unwrap().plugin_path =
                Some(plugin_path.to_string_lossy().into_owned());
        }
        // The manifest declares the lifecycle, and the process has not started yet.
        assert!(runtime.host.lock().await.is_none());
        runtime
            .remember_ui_manifest(
                serde_json::json!({
                    "schema": "pom-plugin-ui/v1",
                    "plugin_code": "harness",
                    "lifecycle": "on_demand",
                    "screens": {},
                    "assets": []
                }),
                true,
            )
            .await;
        // Boot and heartbeat do not start an on-demand process.
        let persisted = runtime.persisted_state().await.expect("persisted");
        runtime.ensure_host_running(&persisted).await;
        assert!(
            runtime.host.lock().await.is_none(),
            "boot does not start the process"
        );
        runtime
            .heartbeat("nonce-on-demand")
            .await
            .expect("heartbeat de sucesso");
        assert!(
            runtime.host.lock().await.is_none(),
            "heartbeat does not start the process"
        );

        let status = runtime.status().await;
        assert!(status.active, "active: {status:?}");
        assert!(status.on_demand, "on_demand: {status:?}");
        assert!(!status.running);
        // The menu keeps listing the plugin, through the saved manifest.
        assert!(runtime.ui_manifest().await.is_some());

        runtime
            .open_on_demand()
            .await
            .expect("opening starts the process");
        assert!(runtime.status().await.running);
        runtime
            .close_on_demand()
            .await
            .expect("fechar encerra o processo");
        let status = runtime.status().await;
        assert!(
            !status.running && status.active,
            "closing does not remove the license or the installation"
        );
    }

    /// The operator decides how a plugin loads on the machine, over its
    /// manifest: always on starts it now and keeps boot starting it, on demand
    /// again gives the manifest's choice back; the choice survives a restart.
    #[tokio::test]
    async fn the_business_pack_is_always_on() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db = Arc::new(crate::db::PomDb::open(dir.path().join("pom.db")).expect("test db"));
        let service = Arc::new(MockLicenseService::single(
            "logs",
            activation("logs", "ent-1"),
        ));
        let manager = PluginManager::test_manager_with_database(&["logs"], service, db);
        let runtime = manager.runtime_for("logs").expect("runtime");
        runtime
            .on_demand
            .store(true, std::sync::atomic::Ordering::Release);
        assert!(!runtime.on_demand());
        assert!(runtime.set_lifecycle(Some(true)).await.is_err());
    }

    #[tokio::test]
    async fn the_operator_chooses_how_a_plugin_loads() {
        let _serial = REAL_HOST.lock().await;
        let fake_host = fake_host_path();
        assert!(
            fake_host.is_file(),
            "helper binary {} was not built",
            fake_host.display()
        );
        let dir = tempfile::tempdir().expect("tempdir");
        let plugin_path = dir.path().join("harness-plugin.bin");
        std::fs::write(&plugin_path, b"fake-plugin").expect("fake plugin");
        // SAFETY: same criterion as the restart test above; `REAL_HOST` serializes.
        std::env::set_var("POM_PLUGIN_HOST", fake_host);
        std::env::set_var("POM_FAKE_HOST_LOG", dir.path().join("ingest.log"));
        let db = Arc::new(crate::db::PomDb::open(dir.path().join("pom.db")).expect("test db"));
        let service = Arc::new(MockLicenseService::single(
            "harness",
            activation("harness", "ent-1"),
        ));
        let manager =
            PluginManager::test_manager_with_database(&["harness"], service.clone(), db.clone());
        let runtime = manager.runtime_for("harness").expect("runtime");
        activate_ready(&runtime, "PM-test-key", "0.1.0").await;
        runtime.persisted.lock().await.as_mut().unwrap().plugin_path =
            Some(plugin_path.to_string_lossy().into_owned());
        runtime
            .remember_ui_manifest(
                serde_json::json!({"schema": "pom-plugin-ui/v1", "plugin_code": "harness",
                    "lifecycle": "on_demand", "screens": {}, "assets": []}),
                true,
            )
            .await;
        let status = runtime.status().await;
        assert_eq!(status.lifecycle_default.as_deref(), Some("on_demand"));
        assert_eq!(status.lifecycle_override, None);
        assert!(!status.running);

        // Always on: the process starts at once, and the manifest no longer decides.
        manager
            .set_lifecycle("harness", Some(false))
            .await
            .expect("always on");
        let status = runtime.status().await;
        assert!(!status.on_demand && status.running, "{status:?}");
        assert_eq!(status.lifecycle_override.as_deref(), Some("resident"));
        runtime
            .open_on_demand()
            .await
            .expect("opening a running always-on plugin changes nothing");
        assert!(runtime.status().await.running);

        // The operator may stop an always-on plugin: it stays down, active, and
        // neither the heartbeat nor a restore brings it back until it is opened.
        manager.close_on_demand("harness").await.expect("stop always on");
        let persisted = runtime.persisted.lock().await.clone().expect("persisted");
        runtime.ensure_host_running(&persisted).await;
        runtime.restore_ready(&persisted).await;
        let status = runtime.status().await;
        assert!(!status.running && status.active && !status.on_demand, "{status:?}");
        manager.open_on_demand("harness").await.expect("open again");
        assert!(runtime.status().await.running);
        // A plugin no operator may stop.
        let logs = PluginManager::test_manager_with_database(&["logs"], Arc::new(MockLicenseService::single("logs", activation("logs", "ent-2"))), db.clone());
        assert!(logs.runtime_for("logs").expect("logs").close_on_demand().await.is_err());

        // The choice is kept in pom.db for the next start.
        let restarted = PluginManager::test_manager_with_database(&["harness"], service, db);
        let again = restarted.runtime_for("harness").expect("runtime");
        assert_eq!(again.lifecycle_override(), Some("resident"));
        assert!(!again.on_demand());

        // Back to the manifest: on demand again, the running process stays up.
        manager
            .set_lifecycle("harness", None)
            .await
            .expect("back to the manifest");
        let status = runtime.status().await;
        assert!(
            status.on_demand && status.lifecycle_override.is_none(),
            "{status:?}"
        );
        runtime.close_on_demand().await.expect("close");
    }

    #[test]
    fn the_saved_manifest_decides_on_demand_before_any_process_starts() {
        let on_demand = serde_json::json!({ "lifecycle": "on_demand" });
        let resident = serde_json::json!({ "lifecycle": "resident" });
        assert!(manifest_is_on_demand(Some(&on_demand)));
        assert!(!manifest_is_on_demand(Some(&resident)));
        assert!(!manifest_is_on_demand(Some(&serde_json::json!({}))));
        assert!(!manifest_is_on_demand(None));
    }
}

#[cfg(test)]
mod plugin_event_tests {
    use super::*;

    #[test]
    fn the_hub_keeps_a_bounded_sequence_and_never_replays_the_past_to_a_new_reader() {
        let hub = PluginEventHub::default();
        assert_eq!(hub.after(None), (0, Vec::new()));
        for index in 0..(PLUGIN_EVENT_BACKLOG + 5) {
            hub.push(serde_json::json!({ "index": index }));
        }
        let (latest, fresh) = hub.after(None);
        assert_eq!(latest, (PLUGIN_EVENT_BACKLOG + 5) as u64);
        assert!(fresh.is_empty());
        let (_, events) = hub.after(Some(latest - 2));
        assert_eq!(
            events.iter().map(|(seq, _)| *seq).collect::<Vec<_>>(),
            [latest - 1, latest]
        );
        let (_, all) = hub.after(Some(0));
        assert_eq!(all.len(), PLUGIN_EVENT_BACKLOG);
        assert_eq!(all[0].0, 6);
    }

    #[test]
    fn installed_transitions_report_installed_updated_and_removed() {
        let snapshot = |plugins: &[(&str, Option<&str>)]| {
            plugins
                .iter()
                .map(|(code, version)| (code.to_string(), version.map(str::to_owned)))
                .collect::<std::collections::BTreeMap<_, _>>()
        };
        let events = installed_transitions(
            &snapshot(&[("goose", Some("0.1.0")), ("old", Some("1.0.0"))]),
            &snapshot(&[("goose", Some("0.2.0")), ("harness", Some("0.3.0"))]),
        );
        assert_eq!(
            events,
            vec![
                (
                    "plugin.updated",
                    serde_json::json!({ "code": "goose", "version": "0.2.0" })
                ),
                (
                    "plugin.installed",
                    serde_json::json!({ "code": "harness", "version": "0.3.0" })
                ),
                ("plugin.removed", serde_json::json!({ "code": "old" })),
            ]
        );
        let same = snapshot(&[("goose", Some("0.1.0"))]);
        assert!(installed_transitions(&same, &same).is_empty());
    }

    #[tokio::test]
    async fn installed_summaries_hold_no_secrets() {
        let service = Arc::new(tests_support::MockLicenseService::new());
        let manager = PluginManager::test_manager(&["goose"], service);
        assert!(
            manager.installed_summaries().await.is_empty(),
            "an inactive plugin is not installed"
        );
        let summary = PluginSummary {
            code: "goose".into(),
            version: Some("0.1.0".into()),
            lifecycle: crate::plugin_ui::Lifecycle::OnDemand,
            running: false,
        };
        let shown = serde_json::to_value(&summary).unwrap();
        assert_eq!(
            shown,
            serde_json::json!({"code": "goose", "version": "0.1.0", "lifecycle": "on_demand", "running": false})
        );
        let text = shown.to_string();
        for secret in ["license", "path", "token", "preferences"] {
            assert!(!text.contains(secret), "{secret} leaked in {text}");
        }
    }

    #[test]
    fn serving_transitions_report_new_and_gone_models() {
        let snapshot = |models: &[&str]| {
            models
                .iter()
                .map(|model| (model.to_string(), serde_json::json!({ "model": model })))
                .collect::<std::collections::BTreeMap<_, _>>()
        };
        let events = serving_transitions(&snapshot(&["a", "b"]), &snapshot(&["b", "c"]));
        assert_eq!(
            events,
            vec![
                ("model.serving", serde_json::json!({ "model": "c" })),
                ("model.stopped", serde_json::json!({ "model": "a" })),
            ]
        );
        assert!(serving_transitions(&snapshot(&["b"]), &snapshot(&["b"])).is_empty());
    }

    #[test]
    fn envelopes_follow_the_plugin_events_protocol() {
        let envelope = plugin_event_envelope(
            "deployment.started",
            "*",
            serde_json::json!({ "deploy_id": "d1" }),
        );
        assert_eq!(envelope["protocol"], PLUGIN_EVENTS_PROTOCOL);
        assert_eq!(envelope["type"], "deployment.started");
        assert_eq!(envelope["target"], "*");
        assert_eq!(envelope["source"], "pom");
        assert_eq!(envelope["payload"]["deploy_id"], "d1");
    }
}

#[cfg(test)]
mod plugin_checkout_tests {
    use super::*;
    use axum::routing::{get, post};

    #[test]
    fn only_stripe_or_the_license_server_can_receive_the_browser() {
        let base = "https://license.pieceofmind.cloud";
        assert!(checkout_url_allowed(
            "https://checkout.stripe.com/c/pay/cs_test_1",
            base
        ));
        assert!(checkout_url_allowed(
            "https://license.pieceofmind.cloud/mock/cs_1",
            base
        ));
        assert!(!checkout_url_allowed(
            "http://checkout.stripe.com/c/pay/cs_1",
            base
        ));
        assert!(!checkout_url_allowed(
            "https://evil.example/stripe.com",
            base
        ));
        assert!(!checkout_url_allowed(
            "https://stripe.com.evil.example/",
            base
        ));
        assert!(!checkout_url_allowed("javascript:alert(1)", base));
    }

    async fn stub(
        session_url: &'static str,
    ) -> (
        String,
        tokio::task::JoinHandle<()>,
        std::sync::Arc<std::sync::Mutex<Option<serde_json::Value>>>,
    ) {
        let seen = std::sync::Arc::new(std::sync::Mutex::new(None));
        let recorder = seen.clone();
        let app = axum::Router::new()
            .route(
                "/v1/checkout/plans",
                get(|| async {
                    axum::Json(serde_json::json!({
                        "plans": [{"code": "logs", "plugin_codes": ["logs"], "checkout_available": true}]
                    }))
                }),
            )
            .route(
                "/v1/checkout/sessions",
                post(move |axum::Json(body): axum::Json<serde_json::Value>| {
                    let recorder = recorder.clone();
                    async move {
                        *recorder.lock().unwrap() = Some(body);
                        axum::Json(serde_json::json!({ "id": "cs_test_1", "url": session_url }))
                    }
                }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        (base, server, seen)
    }

    #[tokio::test]
    async fn checkout_uses_the_plan_that_sells_the_plugin_and_returns_the_stripe_page() {
        let (base, server, seen) = stub("https://checkout.stripe.com/c/pay/cs_test_1").await;
        let request = PluginCheckoutRequest {
            plugin_code: "logs".into(),
            interval: Some("month".into()),
            locale: Some("en".into()),
        };
        let url = create_plugin_checkout(&reqwest::Client::new(), &base, &request)
            .await
            .unwrap();
        assert_eq!(url, "https://checkout.stripe.com/c/pay/cs_test_1");
        assert_eq!(
            seen.lock().unwrap().clone().unwrap(),
            serde_json::json!({"plan_code": "logs", "plugin_code": "logs", "interval": "month", "locale": "en"})
        );

        let unsold = PluginCheckoutRequest {
            plugin_code: "harness".into(),
            interval: None,
            locale: None,
        };
        assert_eq!(
            create_plugin_checkout(&reqwest::Client::new(), &base, &unsold)
                .await
                .unwrap_err()
                .1,
            "checkout_not_offered"
        );
        let invalid = PluginCheckoutRequest {
            plugin_code: "logs".into(),
            interval: Some("week".into()),
            locale: None,
        };
        assert_eq!(
            create_plugin_checkout(&reqwest::Client::new(), &base, &invalid)
                .await
                .unwrap_err()
                .1,
            "checkout_request_invalid"
        );
        server.abort();
    }

    #[tokio::test]
    async fn a_session_pointing_elsewhere_is_refused() {
        let (base, server, _) = stub("https://evil.example/pay").await;
        let request = PluginCheckoutRequest {
            plugin_code: "logs".into(),
            interval: None,
            locale: None,
        };
        assert_eq!(
            create_plugin_checkout(&reqwest::Client::new(), &base, &request)
                .await
                .unwrap_err()
                .1,
            "checkout_url_rejected"
        );
        server.abort();
    }
}

#[cfg(all(test, unix))]
mod instance_sandbox_tests {
    use super::instance_shared_plugin_dirs;

    #[test]
    fn an_instance_grants_only_the_links_into_the_hosts_folder_of_the_same_plugin() {
        let root =
            std::env::temp_dir().join(format!("pom-instance-sandbox-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let host = root.join("host");
        let packs = host.join("strata/packs");
        let other = host.join("other/secret");
        std::fs::create_dir_all(&packs).unwrap();
        std::fs::create_dir_all(&other).unwrap();
        let instance = host.join("instances/1");
        let home = instance.join("strata");
        std::fs::create_dir_all(&home).unwrap();
        std::os::unix::fs::symlink(&packs, home.join("packs")).unwrap();
        std::os::unix::fs::symlink(&other, home.join("escape")).unwrap();
        std::os::unix::fs::symlink(host.join("strata"), home.join("whole")).unwrap();

        // Not an instance yet: no certificate, nothing granted.
        assert!(instance_shared_plugin_dirs(&instance, &home, "strata").is_empty());

        std::fs::write(instance.join(crate::instances::CERT_FILENAME), b"{}").unwrap();
        let granted = instance_shared_plugin_dirs(&instance, &home, "strata");
        assert_eq!(
            granted,
            vec![packs.canonicalize().unwrap().to_string_lossy().into_owned()]
        );
        // The host itself (no instances/<n> above it) is not an instance.
        assert!(instance_shared_plugin_dirs(&host, &host.join("strata"), "strata").is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }
}

#[cfg(all(test, any(unix, windows)))]
mod windows_database_tests {
    use super::{database_beside_home, sandbox_database_folder};

    /// What a plugin does with `POM_PLUGIN_DB` to find its home.
    fn plugin_home(database: &std::path::Path, code: &str) -> std::path::PathBuf {
        database.parent().unwrap().join(code)
    }

    #[test]
    fn the_database_moves_beside_the_home_and_the_plugin_still_finds_its_home() {
        let directory = tempfile::tempdir().unwrap();
        let data = directory.path();
        let home = data.join("vllm");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::write(home.join("runtime.txt"), b"downloaded").unwrap();
        let database = data.join("vllm.db");
        std::fs::write(&database, b"main").unwrap();
        std::fs::write(data.join("vllm.db-wal"), b"wal").unwrap();

        let moved = database_beside_home(&database, &home, "vllm").unwrap();
        let folder = sandbox_database_folder(data, "vllm");
        assert_eq!(moved, folder.join("vllm.db"));
        assert!(!database.exists());
        assert_eq!(std::fs::read(&moved).unwrap(), b"main");
        assert_eq!(std::fs::read(folder.join("vllm.db-wal")).unwrap(), b"wal");
        assert!(!folder.starts_with(&home), "the folder is not inside the home");
        assert_eq!(
            std::fs::read(plugin_home(&moved, "vllm").join("runtime.txt")).unwrap(),
            b"downloaded",
            "the plugin's home is the one it always had"
        );

        // A later start finds everything in place.
        assert_eq!(database_beside_home(&database, &home, "vllm").unwrap(), moved);
    }

    #[test]
    fn a_database_an_earlier_build_left_in_the_home_moves_beside_it() {
        let directory = tempfile::tempdir().unwrap();
        let data = directory.path();
        let home = data.join("tts");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::write(home.join("tts.db"), b"kept").unwrap();

        let moved = database_beside_home(&data.join("tts.db"), &home, "tts").unwrap();
        assert_eq!(std::fs::read(&moved).unwrap(), b"kept");
        assert!(!home.join("tts.db").exists());
    }
}

#[cfg(test)]
mod sandbox_context_tests {
    use super::*;

    #[test]
    fn a_context_with_other_folders_needs_a_new_sandbox() {
        let boot = serde_json::json!({});
        let ready = serde_json::json!({
            "model_dirs": ["/models", "/nvme2/models"],
            "session_dir": "/data/kv/strata-sessions",
            "workspace_root": "/work"
        });
        assert_eq!(
            sandbox_context_dirs(&ready),
            vec!["/models", "/nvme2/models", "/data/kv/strata-sessions"]
        );
        assert_ne!(context_folders(&boot), context_folders(&ready));
        let same = serde_json::json!({
            "model_dirs": ["/models", "/nvme2/models"],
            "session_dir": "/data/kv/strata-sessions",
            "workspace_root": "/work",
            "api_key": "changes without a restart"
        });
        assert_eq!(context_folders(&ready), context_folders(&same));
    }
}
