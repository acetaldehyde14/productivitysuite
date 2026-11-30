use async_trait::async_trait;
use ps_core::{Error, Result};
use serde_json::{json, Value};

use crate::{http, http_err, status_err, ChatRequest, Provider};

/// Ollama's own `/api/chat` route.
pub struct Ollama {
    base: String,
    model: String,
    client: reqwest::Client,
}

impl Ollama {
    pub fn new(base: String, model: String) -> Result<Self> {
        Ok(Self {
            base,
            model,
            client: http()?,
        })
    }
}

#[async_trait]
impl Provider for Ollama {
    fn model(&self) -> &str {
        &self.model
    }

    async fn chat(&self, req: &ChatRequest) -> Result<String> {
        let mut body = json!({
            "model": self.model,
            "messages": req.messages,
            "stream": false,
            "options": { "temperature": req.temperature, "num_predict": req.max_tokens },
        });
        if req.json {
            body["format"] = json!("json");
        }
        let res = self
            .client
            .post(format!("{}/api/chat", self.base))
            .json(&body)
            .send()
            .await
            .map_err(|e| http_err(&self.base, e))?;
        let status = res.status();
        let text = res.text().await.map_err(|e| http_err(&self.base, e))?;
        if !status.is_success() {
            return Err(status_err(&self.base, status, &text));
        }
        let v: Value = serde_json::from_str(&text)
            .map_err(|_| Error::Ai(format!("{} sent a reply that is not JSON", self.base)))?;
        v["message"]["content"]
            .as_str()
            .map(str::to_string)
            .ok_or_else(|| Error::Ai(format!("{} sent an empty reply", self.base)))
    }

    async fn models(&self) -> Result<Vec<String>> {
        let res = self
            .client
            .get(format!("{}/api/tags", self.base))
            .send()
            .await
            .map_err(|e| http_err(&self.base, e))?;
        let status = res.status();
        let text = res.text().await.map_err(|e| http_err(&self.base, e))?;
        if !status.is_success() {
            return Err(status_err(&self.base, status, &text));
        }
        crate::ids(&text, "models", "name", &self.base)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Message;
    use wiremock::matchers::{body_partial_json, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    #[tokio::test]
    async fn chats_without_streaming() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/api/chat"))
            .and(body_partial_json(
                json!({ "model": "qwen2.5:7b", "stream": false, "format": "json" }),
            ))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "message": { "role": "assistant", "content": "{}" }, "done": true
            })))
            .expect(1)
            .mount(&server)
            .await;
        let p = Ollama::new(server.uri(), "qwen2.5:7b".into()).unwrap();
        assert_eq!(
            p.chat(&ChatRequest::new(vec![Message::user("hi")]).json())
                .await
                .unwrap(),
            "{}"
        );
    }

    #[tokio::test]
    async fn lists_installed_models() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/api/tags"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "models": [{ "name": "qwen2.5:7b" }, { "name": "llama3.2:3b" }]
            })))
            .mount(&server)
            .await;
        let p = Ollama::new(server.uri(), String::new()).unwrap();
        assert_eq!(p.models().await.unwrap(), ["qwen2.5:7b", "llama3.2:3b"]);
    }

    #[tokio::test]
    async fn missing_model_hint() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(404).set_body_string("model not found"))
            .mount(&server)
            .await;
        let p = Ollama::new(server.uri(), "nope".into()).unwrap();
        let err = p
            .chat(&ChatRequest::new(vec![Message::user("hi")]))
            .await
            .unwrap_err()
            .to_string();
        assert!(err.contains("model name"), "{err}");
    }
}
