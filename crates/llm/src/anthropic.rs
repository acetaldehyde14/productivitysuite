use async_trait::async_trait;
use ps_core::{Error, Result};
use ps_vault::{ExposeSecret, SecretString};
use serde_json::{json, Value};

use crate::{http, http_err, status_err, ChatRequest, Provider, Role};

/// The API version this client is written against.
const API_VERSION: &str = "2026-10-21";
/// Lets the API retry on another Claude model when a safety check declines
/// a request, instead of failing it. Mail text sometimes trips those checks.
const FALLBACK_BETA: &str = "server-side-fallback-2026-07-01";
/// Current Claude models think before they answer, and that counts against
/// `max_tokens`. A small cap could leave no room for the answer itself.
const MIN_TOKENS: u32 = 2048;

/// Anthropic's Claude, through its native Messages API.
pub struct Anthropic {
    base: String,
    model: String,
    key: SecretString,
    client: reqwest::Client,
}

impl Anthropic {
    pub fn new(base: String, model: String, key: SecretString) -> Result<Self> {
        Ok(Self {
            base,
            model,
            key,
            client: http()?,
        })
    }

    fn body(&self, req: &ChatRequest, extras: bool) -> Result<Value> {
        // Claude takes system text as its own field, not as a message.
        let system: Vec<&str> = req
            .messages
            .iter()
            .filter(|m| m.role == Role::System)
            .map(|m| m.content.as_str())
            .collect();
        let messages: Vec<Value> = req
            .messages
            .iter()
            .filter(|m| m.role != Role::System)
            .map(|m| json!({ "role": m.role, "content": m.content }))
            .collect();
        if messages.is_empty() {
            return Err(Error::Ai("nothing to send to Claude".into()));
        }
        // No temperature: this API version rejects it. JSON replies come
        // from the prompt, and callers parse them with `extract_json`.
        let mut body = json!({
            "model": self.model,
            "max_tokens": req.max_tokens.max(MIN_TOKENS),
            "messages": messages,
        });
        if !system.is_empty() {
            body["system"] = json!(system.join("\n\n"));
        }
        if extras {
            // Sorting mail is simple work, so keep thinking short and cheap.
            body["output_config"] = json!({ "effort": "low" });
            body["fallbacks"] = json!("default");
        }
        Ok(body)
    }

    async fn send(&self, body: &Value, extras: bool) -> Result<(reqwest::StatusCode, String)> {
        let mut req = self
            .client
            .post(format!("{}/messages", self.base))
            .header("x-api-key", self.key.expose_secret())
            .header("anthropic-version", API_VERSION)
            .json(body);
        if extras {
            req = req.header("anthropic-beta", FALLBACK_BETA);
        }
        let res = req.send().await.map_err(|e| http_err(&self.base, e))?;
        let status = res.status();
        let text = res.text().await.map_err(|e| http_err(&self.base, e))?;
        Ok((status, text))
    }
}

#[async_trait]
impl Provider for Anthropic {
    fn model(&self) -> &str {
        &self.model
    }

    async fn chat(&self, req: &ChatRequest) -> Result<String> {
        let (mut status, mut text) = self.send(&self.body(req, true)?, true).await?;
        // Older Claude models reject effort or fallbacks. Try once without.
        if status == reqwest::StatusCode::BAD_REQUEST {
            (status, text) = self.send(&self.body(req, false)?, false).await?;
        }
        if !status.is_success() {
            return Err(status_err(&self.base, status, &text));
        }
        let v: Value = serde_json::from_str(&text)
            .map_err(|_| Error::Ai(format!("{} sent a reply that is not JSON", self.base)))?;
        if v["stop_reason"] == "refusal" {
            return Err(Error::Ai("Claude declined to answer this request".into()));
        }
        // The reply is a list of blocks. Thinking blocks are skipped.
        let out: String = v["content"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|b| b["type"] == "text")
            .filter_map(|b| b["text"].as_str())
            .collect();
        if out.trim().is_empty() {
            return Err(Error::Ai(format!("{} sent an empty reply", self.base)));
        }
        Ok(out)
    }

    async fn models(&self) -> Result<Vec<String>> {
        let res = self
            .client
            .get(format!("{}/models?limit=100", self.base))
            .header("x-api-key", self.key.expose_secret())
            .header("anthropic-version", API_VERSION)
            .send()
            .await
            .map_err(|e| http_err(&self.base, e))?;
        let status = res.status();
        let text = res.text().await.map_err(|e| http_err(&self.base, e))?;
        if !status.is_success() {
            return Err(status_err(&self.base, status, &text));
        }
        crate::ids(&text, "data", "id", &self.base)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Message;
    use wiremock::matchers::{body_partial_json, header, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    fn reply(blocks: Value, stop: &str) -> ResponseTemplate {
        ResponseTemplate::new(200).set_body_json(json!({
            "type": "message", "role": "assistant", "content": blocks, "stop_reason": stop
        }))
    }

    fn claude(server: &MockServer) -> Anthropic {
        Anthropic::new(
            format!("{}/v1", server.uri()),
            "claude-test".into(),
            "sk-ant-test".into(),
        )
        .unwrap()
    }

    fn req() -> ChatRequest {
        ChatRequest::new(vec![Message::system("be brief"), Message::user("hi")]).json()
    }

    #[tokio::test]
    async fn sends_key_version_and_system_and_reads_text_blocks() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/v1/messages"))
            .and(header("x-api-key", "sk-ant-test"))
            .and(header("anthropic-version", API_VERSION))
            .and(header("anthropic-beta", FALLBACK_BETA))
            .and(body_partial_json(json!({
                "model": "claude-test",
                "system": "be brief",
                "messages": [{ "role": "user", "content": "hi" }],
                "output_config": { "effort": "low" },
                "fallbacks": "default",
            })))
            .respond_with(reply(
                json!([
                    { "type": "thinking", "thinking": "" },
                    { "type": "text", "text": "{\"ok\":" },
                    { "type": "text", "text": "true}" }
                ]),
                "end_turn",
            ))
            .expect(1)
            .mount(&server)
            .await;
        assert_eq!(claude(&server).chat(&req()).await.unwrap(), "{\"ok\":true}");
    }

    #[tokio::test]
    async fn never_sends_temperature_and_leaves_room_to_think() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(reply(json!([{ "type": "text", "text": "OK" }]), "end_turn"))
            .mount(&server)
            .await;
        let r = ChatRequest {
            max_tokens: 10,
            ..req()
        };
        claude(&server).chat(&r).await.unwrap();
        let sent: Value = server.received_requests().await.unwrap()[0]
            .body_json()
            .unwrap();
        assert!(sent.get("temperature").is_none());
        assert_eq!(sent["max_tokens"], MIN_TOKENS);
    }

    #[tokio::test]
    async fn retries_without_extras_on_400() {
        let server = MockServer::start().await;
        Mock::given(header("anthropic-beta", FALLBACK_BETA))
            .respond_with(ResponseTemplate::new(400).set_body_string("effort not supported"))
            .expect(1)
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .respond_with(reply(
                json!([{ "type": "text", "text": "plain" }]),
                "end_turn",
            ))
            .mount(&server)
            .await;
        assert_eq!(claude(&server).chat(&req()).await.unwrap(), "plain");
        let second: Value = server.received_requests().await.unwrap()[1]
            .body_json()
            .unwrap();
        assert!(second.get("output_config").is_none());
        assert!(second.get("fallbacks").is_none());
    }

    #[tokio::test]
    async fn refusal_is_a_clear_error() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(reply(json!([]), "refusal"))
            .mount(&server)
            .await;
        let err = claude(&server).chat(&req()).await.unwrap_err().to_string();
        assert!(err.contains("declined"), "{err}");
    }

    #[tokio::test]
    async fn bad_key_hint() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(401).set_body_string("invalid x-api-key"))
            .mount(&server)
            .await;
        let err = claude(&server).chat(&req()).await.unwrap_err().to_string();
        assert!(err.contains("Check the API key"), "{err}");
    }

    #[tokio::test]
    async fn lists_models() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/v1/models"))
            .and(header("x-api-key", "sk-ant-test"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "data": [{ "id": "claude-a" }, { "id": "claude-b" }], "has_more": false
            })))
            .mount(&server)
            .await;
        assert_eq!(
            claude(&server).models().await.unwrap(),
            ["claude-a", "claude-b"]
        );
    }
}
