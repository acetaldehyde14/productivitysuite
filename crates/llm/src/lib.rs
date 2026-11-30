//! One chat interface over every AI provider the app supports.
//!
//! Covers Anthropic's Claude (native API), OpenAI, xAI's Grok and Z.ai's GLM
//! (both OpenAI compatible), any OpenAI compatible server (the user's own AI
//! machine, LM Studio, vLLM, llama.cpp) and Ollama. Gemini and models built
//! into the app come in phase 5.
//!
//! Every hosted provider uses an API key from the keychain. Subscription
//! logins (Claude Pro, ChatGPT Plus) cannot be used by other apps.
//!
//! This crate only moves text. It has no tools and no way to act. Callers
//! decide what a reply means, and treat it as untrusted.

mod anthropic;
mod ollama;
mod openai;

use std::time::Duration;

use async_trait::async_trait;
use ps_core::{AiProvider, AiSettings, Error, Result};
use ps_vault::SecretString;
use serde::{Deserialize, Serialize};

pub use anthropic::Anthropic;
pub use ollama::Ollama;
pub use openai::OpenAiCompatible;

/// Local models on a laptop CPU can be slow, so allow plenty of time.
pub const REQUEST_TIMEOUT: Duration = Duration::from_secs(180);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    System,
    User,
    Assistant,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Message {
    pub role: Role,
    pub content: String,
}

impl Message {
    pub fn system(s: impl Into<String>) -> Self {
        Self {
            role: Role::System,
            content: s.into(),
        }
    }
    pub fn user(s: impl Into<String>) -> Self {
        Self {
            role: Role::User,
            content: s.into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ChatRequest {
    pub messages: Vec<Message>,
    /// Ask the server for a JSON object reply, where it supports that.
    pub json: bool,
    pub temperature: f32,
    pub max_tokens: u32,
}

impl ChatRequest {
    pub fn new(messages: Vec<Message>) -> Self {
        Self {
            messages,
            json: false,
            temperature: 0.2,
            max_tokens: 800,
        }
    }
    pub fn json(mut self) -> Self {
        self.json = true;
        self
    }
}

#[async_trait]
pub trait Provider: Send + Sync {
    /// The model name, recorded next to anything it produced.
    fn model(&self) -> &str;
    /// Sends the conversation and returns the reply text.
    async fn chat(&self, req: &ChatRequest) -> Result<String>;
    /// Model names the server offers, for the picker in Settings.
    async fn models(&self) -> Result<Vec<String>> {
        Ok(Vec::new())
    }
}

/// Reads `{ <list>: [{ <field>: "..." }] }`, the shape every model list
/// route uses.
pub(crate) fn ids(text: &str, list: &str, field: &str, base: &str) -> Result<Vec<String>> {
    let v: serde_json::Value = serde_json::from_str(text)
        .map_err(|_| Error::Ai(format!("{base} sent a model list that is not JSON")))?;
    Ok(v[list]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|m| m[field].as_str())
        .map(str::to_string)
        .collect())
}

pub(crate) fn http() -> Result<reqwest::Client> {
    reqwest::Client::builder()
        .timeout(REQUEST_TIMEOUT)
        .connect_timeout(Duration::from_secs(15))
        .user_agent(concat!("productivity-suite/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|e| Error::Ai(format!("could not set up HTTP: {e}")))
}

/// Turns an HTTP failure into a message a person can act on.
pub(crate) fn http_err(base: &str, e: reqwest::Error) -> Error {
    if e.is_timeout() {
        Error::Ai(format!("{base} took too long to answer"))
    } else if e.is_connect() {
        Error::Ai(format!("could not reach {base}. Is the AI server running?"))
    } else {
        Error::Ai(format!("request to {base} failed: {e}"))
    }
}

pub(crate) fn status_err(base: &str, status: reqwest::StatusCode, body: &str) -> Error {
    let hint = match status.as_u16() {
        401 | 403 => " Check the API key.",
        404 => " Check the server address and model name.",
        429 => " The provider is rate limiting or the account is out of credit.",
        _ => "",
    };
    let body: String = body.chars().take(300).collect();
    Error::Ai(
        format!("{base} answered {status}.{hint} {body}")
            .trim()
            .to_string(),
    )
}

/// Builds the provider the settings ask for. `key` is the API key from the
/// keychain, if the provider uses one. Returns `None` when AI is off.
pub fn from_settings(
    ai: &AiSettings,
    local_only: bool,
    key: Option<SecretString>,
) -> Result<Option<Box<dyn Provider>>> {
    ai.validate()?;
    build(ai, local_only, key)
}

fn build(
    ai: &AiSettings,
    local_only: bool,
    key: Option<SecretString>,
) -> Result<Option<Box<dyn Provider>>> {
    if local_only && ai.provider.is_cloud() {
        return Err(Error::Invalid(
            "local only mode is on, so cloud AI providers are turned off".into(),
        ));
    }
    let base = ai.effective_base_url();
    let model = ai.model.trim().to_string();
    let need_key = |key: Option<SecretString>| {
        key.ok_or_else(|| {
            Error::Invalid(format!("save your {} API key first", ai.provider.label()))
        })
    };
    Ok(match ai.provider {
        AiProvider::None => None,
        AiProvider::Anthropic => Some(Box::new(Anthropic::new(base, model, need_key(key)?)?)),
        AiProvider::OpenAi => Some(Box::new(
            OpenAiCompatible::new(base, model, Some(need_key(key)?))?.openai(),
        )),
        AiProvider::Xai | AiProvider::Zai => Some(Box::new(
            OpenAiCompatible::new(base, model, Some(need_key(key)?))?.hosted(),
        )),
        AiProvider::OpenAiCompatible => Some(Box::new(OpenAiCompatible::new(base, model, key)?)),
        AiProvider::Ollama => Some(Box::new(Ollama::new(base, model)?)),
    })
}

/// Models for the picker in Settings: the suggested ones first, then what
/// the provider itself lists. When the provider cannot be asked, the
/// suggestions come back along with the reason.
pub async fn list_models(
    ai: &AiSettings,
    local_only: bool,
    key: Option<SecretString>,
) -> (Vec<String>, Option<String>) {
    let mut out: Vec<String> = ai
        .provider
        .suggested_models()
        .iter()
        .map(|m| m.to_string())
        .collect();
    let live = match build(ai, local_only, key) {
        Ok(Some(p)) => p.models().await,
        Ok(None) => Ok(Vec::new()),
        Err(e) => Err(e),
    };
    match live {
        Ok(ids) => {
            for id in ids {
                if !out.contains(&id) {
                    out.push(id);
                }
            }
            (out, None)
        }
        Err(e) => (out, Some(e.to_string())),
    }
}

/// Pulls the first JSON object out of a model reply. Models often wrap it
/// in a code fence or add a sentence before it.
pub fn extract_json(reply: &str) -> Option<serde_json::Value> {
    let start = reply.find('{')?;
    let mut depth = 0i32;
    let mut in_str = false;
    let mut escaped = false;
    for (i, c) in reply[start..].char_indices() {
        if in_str {
            match c {
                _ if escaped => escaped = false,
                '\\' => escaped = true,
                '"' => in_str = false,
                _ => {}
            }
            continue;
        }
        match c {
            '"' => in_str = true,
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return serde_json::from_str(&reply[start..start + i + 1]).ok();
                }
            }
            _ => {}
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_json_from_chatty_replies() {
        let v =
            extract_json("Sure! ```json\n{\"a\": \"x}\", \"b\": {\"c\": 1}}\n``` hope that helps")
                .unwrap();
        assert_eq!(v["a"], "x}");
        assert_eq!(v["b"]["c"], 1);
        assert!(extract_json("no json here").is_none());
        assert!(extract_json("{ broken").is_none());
    }

    #[test]
    fn settings_pick_the_provider() {
        let mut ai = AiSettings {
            provider: AiProvider::None,
            base_url: String::new(),
            model: String::new(),
        };
        assert!(from_settings(&ai, false, None).unwrap().is_none());

        ai = AiSettings {
            provider: AiProvider::Ollama,
            base_url: String::new(),
            model: "qwen2.5:7b".into(),
        };
        assert_eq!(
            from_settings(&ai, true, None).unwrap().unwrap().model(),
            "qwen2.5:7b"
        );

        ai.provider = AiProvider::OpenAi;
        // Cloud is blocked in local only mode, and OpenAI needs a key.
        assert!(from_settings(&ai, true, Some("k".into())).is_err());
        assert!(from_settings(&ai, false, None).is_err());
        assert!(from_settings(&ai, false, Some("k".into()))
            .unwrap()
            .is_some());

        // Your own server may not need a key.
        ai.provider = AiProvider::OpenAiCompatible;
        assert!(from_settings(&ai, true, None).unwrap().is_some());

        // Every hosted service needs its key and is blocked in local only mode.
        for p in [AiProvider::Anthropic, AiProvider::Xai, AiProvider::Zai] {
            ai.provider = p;
            let err = from_settings(&ai, false, None).err().unwrap().to_string();
            assert!(err.contains(p.label()), "{err}");
            assert!(from_settings(&ai, true, Some("k".into())).is_err());
            assert!(from_settings(&ai, false, Some("k".into()))
                .unwrap()
                .is_some());
        }
    }

    #[tokio::test]
    async fn model_list_falls_back_to_suggestions() {
        let ai = AiSettings {
            provider: AiProvider::Anthropic,
            base_url: String::new(),
            model: String::new(),
        };
        // No key: suggestions only, with the reason.
        let (models, err) = list_models(&ai, false, None).await;
        assert_eq!(models[0], "claude-opus-5-5");
        assert!(err.unwrap().contains("API key"));
    }

    #[tokio::test]
    async fn model_list_merges_live_models_after_suggestions() {
        use wiremock::matchers::{method, path};
        use wiremock::{Mock, MockServer, ResponseTemplate};
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/models"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "data": [{ "id": "glm-5.3" }, { "id": "glm-new" }]
            })))
            .mount(&server)
            .await;
        let ai = AiSettings {
            provider: AiProvider::Zai,
            base_url: server.uri(),
            model: String::new(),
        };
        let (models, err) = list_models(&ai, false, Some("k".into())).await;
        assert!(err.is_none());
        assert_eq!(models, ["glm-5.3", "glm-5.2", "glm-4.7", "glm-new"]);
    }
}
