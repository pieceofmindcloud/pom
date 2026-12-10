//! The `engine_routes` section of a plugin's release manifest: the routes an
//! inference engine plugin serves beyond generation, at
//! `POST /v1/engines/<code>/<path>`. Design:
//! `docs/superpowers/specs/2026-12-09-engine-operations-design.md`.
//!
//! The section is what the operator sees before installing; at run time the
//! plugin's inference service repeats the paths in its `routes`, and the node
//! serves only a path both declare, with the limits written here. A manifest
//! without the section declares no route. The node refuses a section that
//! fails [`EngineRoutes::validate`] before it installs the release.
use serde::{Deserialize, Serialize};

/// At most this many routes per plugin.
pub const MAX_ENGINE_ROUTES: usize = 32;
/// Longest route path.
pub const MAX_ENGINE_ROUTE_PATH: usize = 128;
/// The largest request body a route may take, in KiB.
pub const MAX_ENGINE_ROUTE_BODY_KB: u32 = 4096;
/// The longest a route may run, in seconds.
pub const MAX_ENGINE_ROUTE_TIMEOUT_S: u32 = 600;

/// Request media types a route may take.
pub const ACCEPTED_MEDIA: &[&str] = &[
    "application/json",
    "audio/wav",
    "audio/ogg",
    "audio/webm",
    "image/png",
    "image/jpeg",
    "image/webp",
    "video/mp4",
    "video/webm",
];
/// Response media types a route may return: never one a browser runs.
pub const PRODUCED_MEDIA: &[&str] = &[
    "application/json",
    "text/event-stream",
    "audio/wav",
    "audio/ogg",
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EngineRoutes {
    pub list: Vec<EngineRouteSpec>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EngineRouteSpec {
    /// Relative path: segments of `[a-z0-9._-]`, no empty or dot-only segment.
    pub path: String,
    /// One line shown before install.
    #[serde(default)]
    pub description: String,
    #[serde(default = "default_body_kb")]
    pub max_body_kb: u32,
    #[serde(default = "default_accept")]
    pub accept: Vec<String>,
    #[serde(default = "default_produce")]
    pub produce: Vec<String>,
    #[serde(default = "default_timeout_s")]
    pub timeout_s: u32,
    #[serde(default)]
    pub usage: RouteUsage,
    /// Whether the request body is kept in the audit. Only a route that takes
    /// no JSON may turn it off.
    #[serde(default = "default_true")]
    pub log_input: bool,
}

/// How a route is metered, chosen by the engine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RouteUsage {
    /// `gpu_ms`, `tokens` or `work`.
    pub unit: String,
    /// For `work`: the unit's name, shown to people (`decisions`, `images`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

impl Default for RouteUsage {
    fn default() -> Self {
        Self {
            unit: "gpu_ms".into(),
            name: None,
        }
    }
}

fn default_body_kb() -> u32 {
    256
}
fn default_accept() -> Vec<String> {
    vec!["application/json".into()]
}
fn default_produce() -> Vec<String> {
    vec!["application/json".into()]
}
fn default_timeout_s() -> u32 {
    60
}
fn default_true() -> bool {
    true
}

/// Whether `path` is a relative route path: segments of lowercase letters,
/// digits, `.`, `_`, `-`, none empty or made of dots only.
pub fn valid_engine_route_path(path: &str) -> bool {
    !path.is_empty()
        && path.len() <= MAX_ENGINE_ROUTE_PATH
        && path.split('/').all(|segment| {
            !segment.is_empty()
                && !segment.bytes().all(|byte| byte == b'.')
                && segment.bytes().all(|byte| {
                    byte.is_ascii_lowercase()
                        || byte.is_ascii_digit()
                        || matches!(byte, b'.' | b'_' | b'-')
                })
        })
}

impl EngineRoutes {
    /// The route declared at `path`.
    pub fn get(&self, path: &str) -> Option<&EngineRouteSpec> {
        self.list.iter().find(|route| route.path == path)
    }

    /// The limits a node enforces before it accepts a manifest.
    pub fn validate(&self) -> Result<(), String> {
        if self.list.len() > MAX_ENGINE_ROUTES {
            return Err(format!(
                "engine_routes.list has more than {MAX_ENGINE_ROUTES} routes"
            ));
        }
        let mut seen = std::collections::BTreeSet::new();
        for route in &self.list {
            let path = &route.path;
            if !valid_engine_route_path(path) {
                return Err(format!("invalid engine route path: {path}"));
            }
            if !seen.insert(path.as_str()) {
                return Err(format!("duplicate engine route: {path}"));
            }
            if route.description.chars().count() > 200 {
                return Err(format!(
                    "engine route {path}: description over 200 characters"
                ));
            }
            if route.max_body_kb == 0 || route.max_body_kb > MAX_ENGINE_ROUTE_BODY_KB {
                return Err(format!(
                    "engine route {path}: max_body_kb must be 1..{MAX_ENGINE_ROUTE_BODY_KB}"
                ));
            }
            if route.timeout_s == 0 || route.timeout_s > MAX_ENGINE_ROUTE_TIMEOUT_S {
                return Err(format!(
                    "engine route {path}: timeout_s must be 1..{MAX_ENGINE_ROUTE_TIMEOUT_S}"
                ));
            }
            if route.accept.is_empty()
                || route
                    .accept
                    .iter()
                    .any(|media| !ACCEPTED_MEDIA.contains(&media.as_str()))
            {
                return Err(format!(
                    "engine route {path}: accept must list types from {ACCEPTED_MEDIA:?}"
                ));
            }
            if route.produce.is_empty()
                || route
                    .produce
                    .iter()
                    .any(|media| !PRODUCED_MEDIA.contains(&media.as_str()))
            {
                return Err(format!(
                    "engine route {path}: produce must list types from {PRODUCED_MEDIA:?}"
                ));
            }
            match route.usage.unit.as_str() {
                "gpu_ms" | "tokens" => {}
                "work" => {
                    let named =
                        route.usage.name.as_deref().is_some_and(|name| {
                            !name.trim().is_empty() && name.chars().count() <= 32
                        });
                    if !named {
                        return Err(format!(
                            "engine route {path}: a work unit needs a name of at most 32 characters"
                        ));
                    }
                }
                other => {
                    return Err(format!(
                    "engine route {path}: usage.unit must be gpu_ms, tokens or work, not {other}"
                ))
                }
            }
            if !route.log_input && route.accept.iter().any(|media| media == "application/json") {
                return Err(format!(
                    "engine route {path}: a route that takes JSON always keeps its input in the audit"
                ));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn parse(value: serde_json::Value) -> EngineRoutes {
        serde_json::from_value(value).expect("parses")
    }

    #[test]
    fn a_short_route_takes_the_defaults() {
        let routes = parse(json!({"list": [{"path": "decide"}]}));
        let route = &routes.list[0];
        assert_eq!(route.max_body_kb, 256);
        assert_eq!(route.accept, vec!["application/json"]);
        assert_eq!(route.produce, vec!["application/json"]);
        assert_eq!(route.timeout_s, 60);
        assert_eq!(route.usage.unit, "gpu_ms");
        assert!(route.log_input);
        routes.validate().expect("valid");
    }

    #[test]
    fn a_route_never_returns_active_content() {
        let routes = parse(json!({"list": [{"path": "page", "produce": ["text/html"]}]}));
        assert!(routes.validate().unwrap_err().contains("produce"));
    }

    #[test]
    fn paths_stay_relative_and_plain() {
        for bad in ["", "../x", "a//b", "A", "a/./b", "/a"] {
            let routes = parse(json!({"list": [{"path": bad}]}));
            assert!(routes.validate().is_err(), "{bad}");
        }
        parse(json!({"list": [{"path": "image/decide"}]}))
            .validate()
            .expect("nested");
    }

    #[test]
    fn limits_are_bounded() {
        assert!(parse(json!({"list": [{"path": "a", "max_body_kb": 4097}]}))
            .validate()
            .is_err());
        assert!(parse(json!({"list": [{"path": "a", "timeout_s": 0}]}))
            .validate()
            .is_err());
    }

    #[test]
    fn a_work_unit_has_a_name() {
        assert!(
            parse(json!({"list": [{"path": "a", "usage": {"unit": "work"}}]}))
                .validate()
                .is_err()
        );
        parse(json!({"list": [{"path": "a", "usage": {"unit": "work", "name": "decisions"}}]}))
            .validate()
            .expect("named");
        assert!(
            parse(json!({"list": [{"path": "a", "usage": {"unit": "coins"}}]}))
                .validate()
                .is_err()
        );
    }

    #[test]
    fn only_a_media_input_may_stay_out_of_the_audit() {
        assert!(parse(json!({"list": [{"path": "a", "log_input": false}]}))
            .validate()
            .is_err());
        parse(json!({"list": [{"path": "a", "accept": ["audio/wav"], "log_input": false}]}))
            .validate()
            .expect("audio input");
    }
}
