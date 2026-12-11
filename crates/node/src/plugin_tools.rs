//! The MCP tools plugins declare in their release manifest: the registry the
//! node's MCP server lists from, and the forwarding of a call to the plugin's
//! `rpc.tools.call` operation. A tool is exposed as `<plugin_code>.<name>`.

use std::time::Duration;

use enterprise_protocol::PluginTool;
use serde_json::{json, Value};

use crate::gateway::GatewayState;
use crate::plugins::PluginManager;

/// What one active plugin offers.
pub(crate) struct ToolGroup {
    pub code: String,
    pub summary: String,
    pub tools: Vec<PluginTool>,
}

/// Who asks: the profile the node resolved for the caller and, when another
/// plugin makes the call, its code.
pub(crate) struct Caller {
    pub profile: String,
    pub plugin: Option<String>,
}

/// What a tool returned: the plugin's content blocks, verbatim, and whether
/// the plugin flagged them as an error of the tool itself.
#[derive(Debug, PartialEq)]
pub(crate) struct ToolOutput {
    pub content: Vec<Value>,
    pub is_error: bool,
}

/// A failure of the node's side of the call, not of the tool.
#[derive(Debug, PartialEq)]
pub(crate) enum ToolError {
    NotFound,
    NotRunning,
    Timeout,
    Failed(String),
}

/// The longest a tool call may take, on-demand start included. A tool answers
/// within it; long work returns a handle the agent polls.
const CALL_TIMEOUT: Duration = Duration::from_secs(10);
/// The IPC timeout of the `rpc.tools.call` query (the host serves one IPC
/// request at a time; other queries keep the default 3 s).
pub(crate) const TOOL_IPC_TIMEOUT: Duration = Duration::from_secs(10);
/// The largest serialized `content` a call may return.
pub(crate) const MAX_RESULT_BYTES: usize = 1024 * 1024;

/// The active plugins that declare tools, sorted by code.
pub(crate) async fn groups(plugins: &PluginManager) -> Vec<ToolGroup> {
    plugins
        .active_tools()
        .await
        .into_iter()
        .filter(|(_, declared)| !declared.list.is_empty())
        .map(|(code, declared)| ToolGroup {
            code,
            summary: declared.summary,
            tools: declared.list,
        })
        .collect()
}

/// Every tool group the node's MCP offers: the active plugins' and one per
/// registered remote MCP server (`crate::mcp_servers`, codes `mcp-<id>`).
pub(crate) async fn all_groups(state: &GatewayState) -> Vec<ToolGroup> {
    let mut groups = groups(&state.plugins).await;
    groups.extend(state.mcp_servers.groups().await);
    groups
}

pub(crate) async fn call(
    state: &GatewayState,
    full_name: &str,
    arguments: Value,
    caller: Caller,
) -> Result<ToolOutput, ToolError> {
    if full_name.starts_with(crate::mcp_servers::CODE_PREFIX) {
        return call_remote(state, full_name, arguments, caller).await;
    }
    call_plugins(&state.plugins, full_name, arguments, caller).await
}

/// A remote MCP server's tool, traced like a plugin's.
async fn call_remote(
    state: &GatewayState,
    full_name: &str,
    arguments: Value,
    caller: Caller,
) -> Result<ToolOutput, ToolError> {
    let (code, name) = full_name.split_once('.').ok_or(ToolError::NotFound)?;
    let caller_label = caller.plugin.clone().unwrap_or_else(|| caller.profile.clone());
    let source = format!("mcp:{code}");
    crate::trace::record(
        &source,
        "tool.call",
        "",
        &format!("{full_name} (from {caller_label})"),
        json!({ "name": full_name, "arguments": arguments, "caller": caller_label }),
    );
    let started = std::time::Instant::now();
    let result = state.mcp_servers.call(code, name, arguments).await;
    let ms = started.elapsed().as_millis() as u64;
    let payload = match &result {
        Ok(output) => json!({ "name": full_name, "is_error": output.is_error, "content": output.content, "ms": ms }),
        Err(error) => json!({ "name": full_name, "error": format!("{error:?}"), "ms": ms }),
    };
    crate::trace::record(&source, "tool.result", "", &format!("{full_name} in {ms} ms"), payload);
    result
}

/// Every call goes to the event trace (`crate::trace`): `tool.call` with its
/// arguments and caller when it starts, `tool.result` with the outcome and
/// the time when it ends, under the same `call` number.
pub(crate) async fn call_plugins(
    plugins: &PluginManager,
    full_name: &str,
    arguments: Value,
    caller: Caller,
) -> Result<ToolOutput, ToolError> {
    static NEXT_CALL: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let number = NEXT_CALL.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let source = match full_name.split_once('.') {
        Some((code, _)) => format!("plugin:{code}"),
        None => "plugin:?".to_owned(),
    };
    let caller_label = caller
        .plugin
        .clone()
        .unwrap_or_else(|| caller.profile.clone());
    crate::trace::record(
        &source,
        "tool.call",
        "",
        &format!("{full_name} (call {number}, from {caller_label})"),
        json!({ "call": number, "name": full_name, "arguments": arguments, "caller": caller_label }),
    );
    let started = std::time::Instant::now();
    let result = call_plugins_inner(plugins, full_name, arguments, caller).await;
    let elapsed_ms = started.elapsed().as_millis() as u64;
    let (summary, payload) = match &result {
        Ok(output) => (
            format!(
                "{full_name} (call {number}) {} in {elapsed_ms} ms",
                if output.is_error { "tool error" } else { "ok" }
            ),
            json!({ "call": number, "name": full_name, "is_error": output.is_error, "content": output.content, "ms": elapsed_ms }),
        ),
        Err(error) => (
            format!("{full_name} (call {number}) failed in {elapsed_ms} ms: {error:?}"),
            json!({ "call": number, "name": full_name, "error": format!("{error:?}"), "ms": elapsed_ms }),
        ),
    };
    crate::trace::record(&source, "tool.result", "", &summary, payload);
    result
}

async fn call_plugins_inner(
    plugins: &PluginManager,
    full_name: &str,
    arguments: Value,
    caller: Caller,
) -> Result<ToolOutput, ToolError> {
    // Plugin codes contain no '.', so the first one ends the code.
    let (code, name) = full_name.split_once('.').ok_or(ToolError::NotFound)?;
    groups(plugins)
        .await
        .into_iter()
        .find(|group| group.code == code)
        .filter(|group| group.tools.iter().any(|tool| tool.name == name))
        .ok_or(ToolError::NotFound)?;
    let status = plugins.status(code).await.ok_or(ToolError::NotFound)?;
    let mut query = json!({
        "params": { "name": name, "arguments": arguments },
        "profile": caller.profile,
    });
    if let Some(plugin) = caller.plugin {
        query["caller_plugin"] = json!(plugin);
    }
    let reply = tokio::time::timeout(CALL_TIMEOUT, async {
        if !status.running {
            // An on-demand plugin starts for the call.
            if plugins.open_on_demand(code).await.is_err() {
                return Err(ToolError::NotRunning);
            }
        }
        plugins
            .query_audit_with_timeout(code, "rpc.tools.call", query, TOOL_IPC_TIMEOUT)
            .await
            .ok_or_else(|| ToolError::Failed("the plugin did not answer the call".into()))
    })
    .await
    .map_err(|_| ToolError::Timeout)??;
    content_of(reply)
}

/// `{content: [..], is_error?}` passes through; any other reply is one text block.
fn content_of(reply: Value) -> Result<ToolOutput, ToolError> {
    let (content, is_error) = match &reply {
        Value::Object(object) if object.get("content").is_some_and(Value::is_array) => (
            object["content"].as_array().cloned().unwrap_or_default(),
            object
                .get("is_error")
                .and_then(Value::as_bool)
                .unwrap_or(false),
        ),
        other => {
            let text = match other {
                Value::String(text) => text.clone(),
                other => other.to_string(),
            };
            (vec![json!({ "type": "text", "text": text })], false)
        }
    };
    let size = serde_json::to_vec(&content)
        .map(|bytes| bytes.len())
        .unwrap_or(0);
    if size > MAX_RESULT_BYTES {
        return Err(ToolError::Failed(format!(
            "the tool result is larger than {MAX_RESULT_BYTES} bytes"
        )));
    }
    Ok(ToolOutput { content, is_error })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_plain_json_reply_becomes_one_text_block() {
        let content = content_of(json!({"sent": true})).expect("content").content;
        assert_eq!(
            content,
            vec![json!({"type": "text", "text": "{\"sent\":true}"})]
        );
    }

    #[test]
    fn a_content_reply_passes_through_and_is_error_fails() {
        let blocks = json!([{"type": "text", "text": "hi"}]);
        let ok = content_of(json!({"content": blocks})).expect("content");
        assert_eq!(ok.content, blocks.as_array().cloned().unwrap());
        assert!(!ok.is_error);
        let failed = content_of(json!({"content": blocks, "is_error": true})).expect("content");
        assert_eq!(failed.content, blocks.as_array().cloned().unwrap());
        assert!(failed.is_error);
    }

    #[test]
    fn a_reply_over_1_mib_is_an_error() {
        let big = "x".repeat(MAX_RESULT_BYTES + 1);
        assert!(matches!(
            content_of(json!({"content": [{"type": "text", "text": big}]})),
            Err(ToolError::Failed(_))
        ));
    }
}
