use serde::{Deserialize, Serialize};
use specta::Type;

use crate::{Error, Result};

/// Which AI service sorts mail and writes summaries.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum AiProvider {
    /// No AI. Mail still syncs, but nothing gets sorted or summarized.
    None,
    /// OpenAI's cloud API.
    OpenAi,
    /// Anthropic's Claude, through its own Messages API.
    Anthropic,
    /// xAI's Grok. Its API copies OpenAI's.
    Xai,
    /// Z.ai's GLM models. Its API copies OpenAI's.
    Zai,
    /// Any server that speaks the OpenAI chat API: the user's own AI
    /// machine, LM Studio, vLLM, llama.cpp server and so on.
    OpenAiCompatible,
    /// An Ollama server, on this laptop or on another machine.
    Ollama,
}

impl AiProvider {
    /// True when data leaves for a third party's servers.
    pub fn is_cloud(self) -> bool {
        matches!(
            self,
            AiProvider::OpenAi | AiProvider::Anthropic | AiProvider::Xai | AiProvider::Zai
        )
    }

    /// True when the provider refuses requests without an API key.
    pub fn needs_key(self) -> bool {
        self.is_cloud()
    }

    /// The name people know the service by, for messages.
    pub fn label(self) -> &'static str {
        match self {
            AiProvider::None => "No AI",
            AiProvider::OpenAi => "OpenAI",
            AiProvider::Anthropic => "Claude",
            AiProvider::Xai => "Grok",
            AiProvider::Zai => "Z.ai",
            AiProvider::OpenAiCompatible => "Your AI server",
            AiProvider::Ollama => "Ollama",
        }
    }

    /// Keychain entry for this provider's API key, if it uses one.
    pub fn secret_name(self) -> Option<&'static str> {
        match self {
            AiProvider::OpenAi => Some("llm:openai"),
            AiProvider::Anthropic => Some("llm:anthropic"),
            AiProvider::Xai => Some("llm:xai"),
            AiProvider::Zai => Some("llm:zai"),
            AiProvider::OpenAiCompatible => Some("llm:custom"),
            AiProvider::None | AiProvider::Ollama => None,
        }
    }

    /// Models to offer before the provider's own list loads, or when it
    /// cannot load. The first one is the default for a new setup. Providers
    /// that list their models reliably start empty, so no stale name is
    /// ever suggested.
    pub fn suggested_models(self) -> &'static [&'static str] {
        match self {
            AiProvider::Anthropic => &["claude-opus-5-5", "claude-sonnet-5-5", "claude-haiku-5-5"],
            // Z.ai has no documented model list route.
            AiProvider::Zai => &["glm-5.3", "glm-5.2", "glm-4.7"],
            _ => &[],
        }
    }

    pub fn default_base_url(self) -> &'static str {
        match self {
            AiProvider::OpenAi => "https://api.openai.com/v1",
            AiProvider::Anthropic => "https://api.anthropic.com/v1",
            AiProvider::Xai => "https://api.x.ai/v1",
            // The general API. Z.ai's coding plan URL is only allowed in
            // coding tools, so this app does not use it.
            AiProvider::Zai => "https://api.z.ai/api/paas/v4",
            AiProvider::OpenAiCompatible => "http://localhost:8000/v1",
            AiProvider::Ollama => "http://localhost:11434",
            AiProvider::None => "",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(default, rename_all = "camelCase")]
pub struct AiSettings {
    pub provider: AiProvider,
    /// Server address. Empty means the provider's default.
    pub base_url: String,
    /// Model name, such as `gpt-4o-mini` or `qwen2.5:7b`.
    pub model: String,
}

impl Default for AiSettings {
    fn default() -> Self {
        Self {
            provider: AiProvider::None,
            base_url: String::new(),
            model: String::new(),
        }
    }
}

impl AiSettings {
    /// The address to call, with the default filled in and no trailing slash.
    pub fn effective_base_url(&self) -> String {
        let url = self.base_url.trim();
        let url = if url.is_empty() {
            self.provider.default_base_url()
        } else {
            url
        };
        url.trim_end_matches('/').to_string()
    }

    pub fn validate(&self) -> Result<()> {
        if self.provider == AiProvider::None {
            return Ok(());
        }
        let url = self.effective_base_url();
        if !(url.starts_with("http://") || url.starts_with("https://")) {
            return Err(Error::Invalid(
                "the AI server address must start with http:// or https://".into(),
            ));
        }
        if self.model.trim().is_empty() {
            return Err(Error::Invalid("enter the AI model name".into()));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn none_needs_nothing() {
        AiSettings::default().validate().unwrap();
    }

    #[test]
    fn fills_default_url_and_trims_slash() {
        let s = AiSettings {
            provider: AiProvider::Ollama,
            base_url: String::new(),
            model: "qwen2.5:7b".into(),
        };
        assert_eq!(s.effective_base_url(), "http://localhost:11434");
        let s = AiSettings {
            base_url: "http://ai.local:8080/v1/".into(),
            ..s
        };
        assert_eq!(s.effective_base_url(), "http://ai.local:8080/v1");
    }

    #[test]
    fn needs_model_and_http_url() {
        let mut s = AiSettings {
            provider: AiProvider::OpenAiCompatible,
            base_url: "ai.local".into(),
            model: "m".into(),
        };
        assert!(s.validate().is_err());
        s.base_url = "http://ai.local/v1".into();
        s.validate().unwrap();
        s.model = " ".into();
        assert!(s.validate().is_err());
    }

    #[test]
    fn hosted_services_count_as_cloud() {
        for p in [
            AiProvider::OpenAi,
            AiProvider::Anthropic,
            AiProvider::Xai,
            AiProvider::Zai,
        ] {
            assert!(p.is_cloud(), "{p:?}");
            assert!(p.needs_key(), "{p:?}");
            assert!(p.secret_name().unwrap().starts_with("llm:"));
            assert!(p.default_base_url().starts_with("https://"));
        }
        assert!(!AiProvider::Ollama.is_cloud());
        assert!(!AiProvider::OpenAiCompatible.is_cloud());
        assert!(!AiProvider::OpenAiCompatible.needs_key());
    }

    #[test]
    fn provider_names_are_stable() {
        // Saved settings hold these strings, so they must never change.
        let names: Vec<String> = [
            AiProvider::None,
            AiProvider::OpenAi,
            AiProvider::Anthropic,
            AiProvider::Xai,
            AiProvider::Zai,
            AiProvider::OpenAiCompatible,
            AiProvider::Ollama,
        ]
        .iter()
        .map(|p| serde_json::to_string(p).unwrap())
        .collect();
        assert_eq!(
            names,
            [
                "\"none\"",
                "\"openAi\"",
                "\"anthropic\"",
                "\"xai\"",
                "\"zai\"",
                "\"openAiCompatible\"",
                "\"ollama\""
            ]
        );
    }
}
