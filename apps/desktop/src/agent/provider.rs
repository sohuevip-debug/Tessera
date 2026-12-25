//! OpenAI-compatible [`Provider`] for the desktop agent host (streaming SSE or plain JSON).
use serde_json::Value;
use std::io::Read;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tessera_agent::{Provider, ProviderResponse, parse_assistant_message};

pub(super) struct OpenAiProvider {
    pub endpoint: String,
    pub cancel: Arc<AtomicBool>,
    pub progress: Arc<Mutex<String>>,
    pub preview: Arc<Mutex<String>>,
}

impl Provider for OpenAiProvider {
    fn complete(&self, model: &str, messages: &[Value], tools: &[Value]) -> Result<ProviderResponse, String> {
        let url = reqwest::Url::parse(&self.endpoint).map_err(|_| "Invalid provider URL")?;
        if url.scheme() != "https" || url.host_str().is_none() || !url.username().is_empty() || url.password().is_some() {
            return Err("Provider must use HTTPS without embedded credentials".into());
        }
        if messages.iter().any(|m| m["content"].as_str().unwrap_or("").len() > 65536)
            || serde_json::to_vec(messages).map_err(|_| "Invalid conversation")?.len() > 262144
            || model.len() > 256
        {
            return Err("Request exceeds size limit".into());
        }
        let key = std::env::var("TESSERA_API_KEY").map_err(|_| "Set TESSERA_API_KEY before launching Tessera")?;
        let client = reqwest::blocking::Client::builder()
            .timeout(Duration::from_secs(120))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|_| "Cannot initialize HTTP client")?;
        if self.cancel.load(Ordering::Relaxed) {
            return Err("Request cancelled".into());
        }
        if let Ok(mut p) = self.progress.lock() {
            *p = "Waiting for provider".into();
        }
        if let Ok(mut p) = self.preview.lock() {
            p.clear();
        }
        let body = tessera_agent::provider::request_body(model, messages, tools, true);
        let response = client.post(url).bearer_auth(&key).json(&body).send().map_err(|_| "Provider request failed")?;
        if !response.status().is_success() {
            return Err(format!("Provider HTTP {}", response.status()));
        }
        if let Ok(mut p) = self.progress.lock() {
            *p = "Receiving response".into();
        }
        let streaming = response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| v.starts_with("text/event-stream"));
        let message = if streaming {
            let preview = self.preview.clone();
            super::stream::read_stream(response, &self.cancel, move |delta| {
                if let Ok(mut p) = preview.lock() {
                    p.push_str(delta);
                }
            })?
        } else {
            let mut bytes = Vec::new();
            response.take(2_097_153).read_to_end(&mut bytes).map_err(|_| "Cannot read provider response")?;
            if bytes.len() > 2_097_152 {
                return Err("Provider response exceeds 2 MiB".into());
            }
            if self.cancel.load(Ordering::Relaxed) {
                return Err("Request cancelled".into());
            }
            let value: Value = serde_json::from_slice(&bytes).map_err(|_| "Invalid provider response")?;
            value["choices"][0]["message"].clone()
        };
        if self.cancel.load(Ordering::Relaxed) {
            return Err("Request cancelled".into());
        }
        parse_assistant_message(&message)
    }
}
