use async_trait::async_trait;
use ps_core::{Error, Result};
use ps_vault::{ExposeSecret, SecretString};
use serde_json::{json, Value};

use crate::{http, http_err, status_err, ChatRequest, Provider};

const HOSTED_MIN_TOKENS: u32 = 2048;

/// OpenAI's model list also holds speech, image and embedding models.
/// None of those can chat.
fn is_chat_model(id: &str) -> bool {
    const NOT_CHAT: &[&str] = &[
        "embedding",
        "tts",
        "whisper",
        "dall-e",
        "image",
        "moderation",
        "audio",
        "realtime",
        "transcribe",
        "search",
        "davinci",
        "babbage",
        "sora",
    ];
    !NOT_CHAT.iter().any(|w| id.contains(w))
}

/// OpenAI's API, or any server that copies its `/chat/completions` route,
/// such as xAI, Z.ai or the user's own AI machine.
pub struct OpenAiCompatible {
    base: String,
    model: String,
    key: Option<SecretString>,
    client: reqwest::Client,
    /// OpenAI itself. Its newer models take `max_completion_tokens` and
    /// reject a temperature other than the default.
    official: bool,
    /// Lowest `max_tokens` to send. Hosted reasoning models spend part of
    /// the budget thinking, so a tiny cap can leave an empty answer.
    min_tokens: u32,
}

impl OpenAiCompatible {
    pub fn new(base: String, model: String, key: Option<SecretString>) -> Result<Self> {
        Ok(Self {
            base,
            model,
            key,
            client: http()?,
            official: false,
            min_tokens: 0,
        })
    }

    /// Settings for OpenAI's own API.
    pub fn openai(mut self) -> Self {
        self.official = true;
        self.min_tokens = HOSTED_MIN_TOKENS;
        self
    }

    /// Settings for a hosted service that copies OpenAI's API.
    pub fn hosted(mut self) -> Self {
        self.min_tokens = HOSTED_MIN_TOKENS;
        self
    }

    async fn send(&self, body: &Value) -> Result<(reqwest::StatusCode, String)> {
        let url = format!("{}/chat/completions", self.base);
        let mut req = self.client.post(&url).json(body);
        if let Some(k) = &self.key {
            req = req.bearer_auth(k.expose_secret());
        }
        let res = req.send().await.map_err(|e| http_err(&self.base, e))?;
        let status = res.status();
        let text = res.text().await.map_err(|e| http_err(&self.base, e))?;
        Ok((status, text))
    }
}

#[async_trait]
impl Provider for OpenAiCompatible {
    fn model(&self) -> &str {
        &self.model
    }

    async fn chat(&self, req: &ChatRequest) -> Result<String> {
        let max_tokens = req.max_tokens.max(self.min_tokens);
        let mut body = if self.official {
            json!({
                "model": self.model,
                "messages": req.messages,
                "max_completion_tokens": max_tokens,
            })
        } else {
            json!({
                "model": self.model,
                "messages": req.messages,
                "temperature": req.temperature,
                "max_tokens": max_tokens,
            })
        };
        if req.json {
            body["response_format"] = json!({ "type": "json_object" });
        }
        let (mut status, mut text) = self.send(&body).await?;
        // Some local servers reject `response_format`. The prompt still asks
        // for JSON, so try once more without it.
        if req.json && status == reqwest::StatusCode::BAD_REQUEST {
            body.as_object_mut().unwrap().remove("response_format");
            (status, text) = self.send(&body).await?;
        }
        if !status.is_success() {
            return Err(status_err(&self.base, status, &text));
        }
        let v: Value = serde_json::from_str(&text)
            .map_err(|_| Error::Ai(format!("{} sent a reply that is not JSON", self.base)))?;
        v["choices"][0]["message"]["content"]
            .as_str()
            .map(str::to_string)
            .ok_or_else(|| Error::Ai(format!("{} sent an empty reply", self.base)))
    }

    async fn models(&self) -> Result<Vec<String>> {
        let mut req = self.client.get(format!("{}/models", self.base));
        if let Some(k) = &self.key {
            req = req.bearer_auth(k.expose_secret());
        }
        let res = req.send().await.map_err(|e| http_err(&self.base, e))?;
        let status = res.status();
        let text = res.text().await.map_err(|e| http_err(&self.base, e))?;
        if !status.is_success() {
            return Err(status_err(&self.base, status, &text));
        }
        let mut ids = crate::ids(&text, "data", "id", &self.base)?;
        if self.official {
            ids.retain(|id| is_chat_model(id));
            ids.sort();
        }
        Ok(ids)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Message;
    use wiremock::matchers::{body_partial_json, header, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    fn reply(content: &str) -> ResponseTemplate {
        ResponseTemplate::new(200).set_body_json(json!({
            "choices": [{ "message": { "role": "assistant", "content": content } }]
        }))
    }

    #[tokio::test]
    async fn sends_key_model_and_json_mode() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/v1/chat/completions"))
            .and(header("authorization", "Bearer sk-test"))
            .and(body_partial_json(
                json!({ "model": "gpt-test", "response_format": { "type": "json_object" } }),
            ))
            .respond_with(reply("{\"ok\":true}"))
            .expect(1)
            .mount(&server)
            .await;
        let p = OpenAiCompatible::new(
            format!("{}/v1", server.uri()),
            "gpt-test".into(),
            Some("sk-test".into()),
        )
        .unwrap();
        let out = p
            .chat(&ChatRequest::new(vec![Message::user("hi")]).json())
            .await
            .unwrap();
        assert_eq!(out, "{\"ok\":true}");
    }

    #[tokio::test]
    async fn retries_without_json_mode_on_400() {
        let server = MockServer::start().await;
        Mock::given(body_partial_json(
            json!({ "response_format": { "type": "json_object" } }),
        ))
        .respond_with(ResponseTemplate::new(400).set_body_string("unknown field"))
        .expect(1)
        .mount(&server)
        .await;
        Mock::given(method("POST"))
            .respond_with(reply("plain"))
            .mount(&server)
            .await;
        let p = OpenAiCompatible::new(server.uri(), "m".into(), None).unwrap();
        assert_eq!(
            p.chat(&ChatRequest::new(vec![Message::user("hi")]).json())
                .await
                .unwrap(),
            "plain"
        );
    }

    #[tokio::test]
    async fn explains_auth_errors() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(401).set_body_string("bad key"))
            .mount(&server)
            .await;
        let p = OpenAiCompatible::new(server.uri(), "m".into(), Some("x".into())).unwrap();
        let err = p
            .chat(&ChatRequest::new(vec![Message::user("hi")]))
            .await
            .unwrap_err()
            .to_string();
        assert!(err.contains("Check the API key"), "{err}");
    }

    #[tokio::test]
    async fn openai_itself_gets_completion_tokens_and_no_temperature() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(reply("OK"))
            .mount(&server)
            .await;
        let p = OpenAiCompatible::new(server.uri(), "m".into(), Some("k".into()))
            .unwrap()
            .openai();
        let r = ChatRequest {
            max_tokens: 10,
            ..ChatRequest::new(vec![Message::user("hi")])
        };
        p.chat(&r).await.unwrap();
        let sent: Value = server.received_requests().await.unwrap()[0]
            .body_json()
            .unwrap();
        assert!(sent.get("temperature").is_none());
        assert!(sent.get("max_tokens").is_none());
        assert_eq!(sent["max_completion_tokens"], HOSTED_MIN_TOKENS);
    }

    #[tokio::test]
    async fn lists_models_and_drops_non_chat_ones_for_openai() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/models"))
            .and(header("authorization", "Bearer k"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "object": "list",
                "data": [
                    { "id": "gpt-b" }, { "id": "text-embedding-3-small" },
                    { "id": "gpt-a" }, { "id": "whisper-1" }
                ]
            })))
            .mount(&server)
            .await;
        let p = OpenAiCompatible::new(server.uri(), "m".into(), Some("k".into())).unwrap();
        assert_eq!(p.models().await.unwrap().len(), 4);
        let p = p.openai();
        assert_eq!(p.models().await.unwrap(), ["gpt-a", "gpt-b"]);
    }

    #[tokio::test]
    async fn unreachable_server_is_a_clear_error() {
        let p = OpenAiCompatible::new("http://127.0.0.1:9".into(), "m".into(), None).unwrap();
        let err = p
            .chat(&ChatRequest::new(vec![Message::user("hi")]))
            .await
            .unwrap_err()
            .to_string();
        assert!(err.contains("could not reach"), "{err}");
    }
}
