use async_trait::async_trait;
use ps_core::{Error, Result};
use ps_vault::{ExposeSecret, SecretString};
use serde_json::{json, Value};

use crate::{http, http_err, status_err, ChatRequest, Provider};

/// OpenAI's API, or any server that copies its `/chat/completions` route.
pub struct OpenAiCompatible {
    base: String,
    model: String,
    key: Option<SecretString>,
    client: reqwest::Client,
}

impl OpenAiCompatible {
    pub fn new(base: String, model: String, key: Option<SecretString>) -> Result<Self> {
        Ok(Self {
            base,
            model,
            key,
            client: http()?,
        })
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
        let mut body = json!({
            "model": self.model,
            "messages": req.messages,
            "temperature": req.temperature,
            "max_tokens": req.max_tokens,
        });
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
