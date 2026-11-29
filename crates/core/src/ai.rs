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
    /// Any server that speaks the OpenAI chat API: the user's own AI
    /// machine, LM Studio, vLLM, llama.cpp server and so on.
    OpenAiCompatible,
    /// An Ollama server, on this laptop or on another machine.
    Ollama,
}

impl AiProvider {
    /// True when data leaves for a third party's servers.
    pub fn is_cloud(self) -> bool {
        matches!(self, AiProvider::OpenAi)
    }

    /// Keychain entry for this provider's API key, if it uses one.
    pub fn secret_name(self) -> Option<&'static str> {
        match self {
            AiProvider::OpenAi => Some("llm:openai"),
            AiProvider::OpenAiCompatible => Some("llm:custom"),
            AiProvider::None | AiProvider::Ollama => None,
        }
    }

    pub fn default_base_url(self) -> &'static str {
        match self {
            AiProvider::OpenAi => "https://api.openai.com/v1",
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
    fn only_openai_counts_as_cloud() {
        assert!(AiProvider::OpenAi.is_cloud());
        assert!(!AiProvider::Ollama.is_cloud());
        assert!(!AiProvider::OpenAiCompatible.is_cloud());
    }
}
