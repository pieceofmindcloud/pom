//! The providers a node can hold keys for, reached through their
//! OpenAI-compatible chat API (endpoints from OpenMausBot's own drivers).

/// One provider: its code (the `@<code>` of its model ids), name, the
/// OpenAI-compatible API base (no trailing slash) and where to get a key.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct ProviderInfo {
    pub code: &'static str,
    pub name: &'static str,
    pub base_url: &'static str,
    pub keys_url: &'static str,
}

const fn p(
    code: &'static str,
    name: &'static str,
    base_url: &'static str,
    keys_url: &'static str,
) -> ProviderInfo {
    ProviderInfo {
        code,
        name,
        base_url,
        keys_url,
    }
}

/// In the order the Providers screen shows them.
pub(crate) const PROVIDERS: &[ProviderInfo] = &[
    p(
        "openai",
        "OpenAI",
        "https://api.openai.com/v1",
        "https://platform.openai.com/api-keys",
    ),
    // Anthropic's OpenAI SDK compatibility layer.
    p(
        "anthropic",
        "Anthropic",
        "https://api.anthropic.com/v1",
        "https://console.anthropic.com/settings/keys",
    ),
    p("xai", "xAI", "https://api.x.ai/v1", "https://console.x.ai"),
    p(
        "openrouter",
        "OpenRouter",
        "https://openrouter.ai/api/v1",
        "https://openrouter.ai/keys",
    ),
    p(
        "mistral",
        "Mistral",
        "https://api.mistral.ai/v1",
        "https://console.mistral.ai/api-keys",
    ),
    p(
        "cerebras",
        "Cerebras",
        "https://api.cerebras.ai/v1",
        "https://cloud.cerebras.ai",
    ),
    p(
        "groq",
        "Groq",
        "https://api.groq.com/openai/v1",
        "https://console.groq.com/keys",
    ),
    p(
        "greenference",
        "Greenference",
        "https://llm.eu.greenference.com/v1",
        "https://greenference.com",
    ),
    p(
        "modelgo",
        "ModelGo",
        "https://api.modelgo.ai/v1",
        "https://modelgo.ai",
    ),
    p(
        "meta",
        "Meta Model API",
        "https://api.meta.ai/v1",
        "https://llama.developer.meta.com",
    ),
    p(
        "deepseek",
        "DeepSeek",
        "https://api.deepseek.com/v1",
        "https://platform.deepseek.com/api_keys",
    ),
    p(
        "opencode",
        "OpenCode",
        "https://opencode.ai/zen/v1",
        "https://opencode.ai/auth",
    ),
];

/// The provider with this code.
pub(crate) fn provider(code: &str) -> Option<&'static ProviderInfo> {
    PROVIDERS.iter().find(|p| p.code == code)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_catalog_has_the_twelve_providers() {
        let codes: Vec<&str> = PROVIDERS.iter().map(|p| p.code).collect();
        assert_eq!(
            codes,
            [
                "openai",
                "anthropic",
                "xai",
                "openrouter",
                "mistral",
                "cerebras",
                "groq",
                "greenference",
                "modelgo",
                "meta",
                "deepseek",
                "opencode"
            ]
        );
        assert_eq!(
            provider("groq").unwrap().base_url,
            "https://api.groq.com/openai/v1"
        );
        assert!(provider("nope").is_none());
        for p in PROVIDERS {
            assert!(
                p.base_url.starts_with("https://") && !p.base_url.ends_with('/'),
                "{}",
                p.code
            );
            assert!(p.keys_url.starts_with("https://"), "{}", p.code);
        }
    }
}
