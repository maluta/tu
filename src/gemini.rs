use std::fs;
use std::path::Path;
use std::thread;
use std::time::Duration;

use anyhow::{Context, Result, anyhow};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use reqwest::blocking::{Client, Response};
use serde::Deserialize;
use serde_json::{Value, json};

pub const DEFAULT_API_BASE: &str = "https://generativelanguage.googleapis.com";

const FILE_POLL_ATTEMPTS: usize = 90;
const FILE_POLL_INTERVAL: Duration = Duration::from_secs(2);

#[derive(Debug, Clone)]
pub struct GeminiClient {
    api_key: String,
    api_base: String,
    http: Client,
}

#[derive(Debug, Clone, Copy)]
pub struct CountResponse {
    pub total_tokens: u64,
}

impl GeminiClient {
    pub fn new(api_key: String, api_base: String) -> Result<Self> {
        let http = Client::builder()
            .timeout(Duration::from_secs(300))
            .build()
            .context("failed to build Gemini HTTP client")?;

        Ok(Self {
            api_key,
            api_base: api_base.trim_end_matches('/').to_string(),
            http,
        })
    }

    pub fn count_text(&self, model: &str, text: &str) -> Result<CountResponse> {
        self.count_parts(model, vec![json!({ "text": text })])
    }

    pub fn count_inline_image(
        &self,
        model: &str,
        mime_type: &str,
        bytes: &[u8],
    ) -> Result<CountResponse> {
        self.count_parts(
            model,
            vec![json!({
                "inline_data": {
                    "mime_type": mime_type,
                    "data": STANDARD.encode(bytes)
                }
            })],
        )
    }

    pub fn count_uploaded_video(
        &self,
        model: &str,
        path: &Path,
        mime_type: &str,
    ) -> Result<CountResponse> {
        let uploaded = self.upload_file(path, mime_type)?;
        let file_name = uploaded.name.clone();

        let result = (|| {
            let active = self.wait_for_file_active(&file_name)?;
            let file_uri = active
                .uri
                .clone()
                .ok_or_else(|| anyhow!("Gemini file is ACTIVE but has no URI"))?;
            let effective_mime = active
                .mime_type
                .clone()
                .unwrap_or_else(|| mime_type.to_string());

            self.count_parts(
                model,
                vec![json!({
                    "file_data": {
                        "mime_type": effective_mime,
                        "file_uri": file_uri
                    }
                })],
            )
        })();

        let _ = self.delete_file(&file_name);
        result
    }

    fn count_parts(&self, model: &str, parts: Vec<Value>) -> Result<CountResponse> {
        let response = self
            .http
            .post(format!(
                "{}/v1beta/{}:countTokens",
                self.api_base,
                model_resource(model)
            ))
            .query(&[("key", self.api_key.as_str())])
            .json(&json!({
                "contents": [{
                    "role": "user",
                    "parts": parts
                }]
            }))
            .send()
            .context("failed to call Gemini countTokens")?;
        let response = ensure_success(response, "Gemini countTokens")?;
        let parsed: CountTokensResponse = response
            .json()
            .context("failed to decode Gemini countTokens response")?;

        Ok(CountResponse {
            total_tokens: parsed.total_tokens,
        })
    }

    fn upload_file(&self, path: &Path, mime_type: &str) -> Result<GeminiFile> {
        let bytes = fs::read(path).with_context(|| format!("failed to read {}", path.display()))?;
        let display_name = path
            .file_name()
            .and_then(|value| value.to_str())
            .unwrap_or("tu-upload");

        let start_response = self
            .http
            .post(format!("{}/upload/v1beta/files", self.api_base))
            .query(&[("key", self.api_key.as_str())])
            .header("X-Goog-Upload-Protocol", "resumable")
            .header("X-Goog-Upload-Command", "start")
            .header(
                "X-Goog-Upload-Header-Content-Length",
                bytes.len().to_string(),
            )
            .header("X-Goog-Upload-Header-Content-Type", mime_type)
            .json(&json!({
                "file": {
                    "display_name": display_name
                }
            }))
            .send()
            .context("failed to start Gemini file upload")?;
        let start_response = ensure_success(start_response, "Gemini file upload start")?;
        let upload_url = start_response
            .headers()
            .get("x-goog-upload-url")
            .and_then(|value| value.to_str().ok())
            .ok_or_else(|| {
                anyhow!("Gemini upload start response did not include x-goog-upload-url")
            })?
            .to_string();

        let finalize_response = self
            .http
            .post(upload_url)
            .header("X-Goog-Upload-Offset", "0")
            .header("X-Goog-Upload-Command", "upload, finalize")
            .header("Content-Length", bytes.len().to_string())
            .body(bytes)
            .send()
            .context("failed to upload Gemini file bytes")?;
        let finalize_response = ensure_success(finalize_response, "Gemini file upload finalize")?;
        let parsed: FileEnvelope = finalize_response
            .json()
            .context("failed to decode Gemini file upload response")?;

        Ok(parsed.file)
    }

    fn wait_for_file_active(&self, name: &str) -> Result<GeminiFile> {
        for _ in 0..FILE_POLL_ATTEMPTS {
            let response = self
                .http
                .get(format!("{}/v1beta/{}", self.api_base, name))
                .query(&[("key", self.api_key.as_str())])
                .send()
                .with_context(|| format!("failed to poll Gemini file {name}"))?;
            let response = ensure_success(response, "Gemini file get")?;
            let parsed: GeminiFile = response
                .json()
                .context("failed to decode Gemini file poll response")?;

            match parsed.state.as_deref() {
                Some("ACTIVE") => return Ok(parsed),
                Some("FAILED") => {
                    let message = parsed
                        .error
                        .and_then(|error| error.message)
                        .unwrap_or_else(|| "Gemini file processing failed".to_string());
                    return Err(anyhow!(message));
                }
                Some("PROCESSING") | None => thread::sleep(FILE_POLL_INTERVAL),
                Some(state) => return Err(anyhow!("unexpected Gemini file state: {state}")),
            }
        }

        Err(anyhow!(
            "timed out waiting for Gemini file to become ACTIVE"
        ))
    }

    fn delete_file(&self, name: &str) -> Result<()> {
        let response = self
            .http
            .delete(format!("{}/v1beta/{}", self.api_base, name))
            .query(&[("key", self.api_key.as_str())])
            .send()
            .with_context(|| format!("failed to delete Gemini file {name}"))?;
        let _ = ensure_success(response, "Gemini file delete")?;
        Ok(())
    }
}

fn model_resource(model: &str) -> String {
    if model.starts_with("models/") {
        model.to_string()
    } else {
        format!("models/{model}")
    }
}

fn ensure_success(response: Response, label: &str) -> Result<Response> {
    let status = response.status();
    if status.is_success() {
        return Ok(response);
    }

    let body = response.text().unwrap_or_default();
    let trimmed = body.trim();
    if trimmed.is_empty() {
        Err(anyhow!("{label} failed with HTTP {status}"))
    } else {
        Err(anyhow!("{label} failed with HTTP {status}: {trimmed}"))
    }
}

#[derive(Debug, Deserialize)]
struct CountTokensResponse {
    #[serde(rename = "totalTokens")]
    total_tokens: u64,
}

#[derive(Debug, Deserialize)]
struct FileEnvelope {
    file: GeminiFile,
}

#[derive(Debug, Clone, Deserialize)]
struct GeminiFile {
    name: String,
    #[serde(rename = "mimeType")]
    mime_type: Option<String>,
    uri: Option<String>,
    state: Option<String>,
    error: Option<GeminiError>,
}

#[derive(Debug, Clone, Deserialize)]
struct GeminiError {
    message: Option<String>,
}

#[cfg(test)]
mod tests {
    use std::fs;

    use mockito::{Matcher, Server};
    use tempfile::tempdir;

    use super::*;

    #[test]
    #[ignore = "requires local TCP sockets for mockito"]
    fn counts_text_tokens() {
        let mut server = Server::new();
        let _mock = server
            .mock("POST", "/v1beta/models/gemini-2.0-flash:countTokens")
            .match_query(Matcher::UrlEncoded("key".into(), "test-key".into()))
            .match_body(Matcher::Regex("hello".into()))
            .with_status(200)
            .with_header("content-type", "application/json")
            .with_body(r#"{"totalTokens":42}"#)
            .create();

        let client = GeminiClient::new("test-key".to_string(), server.url()).unwrap();
        let response = client.count_text("gemini-2.0-flash", "hello").unwrap();
        assert_eq!(response.total_tokens, 42);
    }

    #[test]
    #[ignore = "requires local TCP sockets for mockito"]
    fn uploads_counts_and_deletes_video() {
        let mut server = Server::new();
        let upload_url = format!("{}/resumable/upload-1", server.url());

        let _start = server
            .mock("POST", "/upload/v1beta/files")
            .match_query(Matcher::UrlEncoded("key".into(), "test-key".into()))
            .with_status(200)
            .with_header("x-goog-upload-url", &upload_url)
            .create();

        let _finalize = server
            .mock("POST", "/resumable/upload-1")
            .match_header("x-goog-upload-command", "upload, finalize")
            .with_status(200)
            .with_header("content-type", "application/json")
            .with_body(
                r#"{"file":{"name":"files/video-1","mimeType":"video/mp4","uri":"gs://gemini/video-1","state":"PROCESSING"}}"#,
            )
            .create();

        let _get = server
            .mock("GET", "/v1beta/files/video-1")
            .match_query(Matcher::UrlEncoded("key".into(), "test-key".into()))
            .with_status(200)
            .with_header("content-type", "application/json")
            .with_body(
                r#"{"name":"files/video-1","mimeType":"video/mp4","uri":"gs://gemini/video-1","state":"ACTIVE"}"#,
            )
            .create();

        let _count = server
            .mock("POST", "/v1beta/models/gemini-2.0-flash:countTokens")
            .match_query(Matcher::UrlEncoded("key".into(), "test-key".into()))
            .match_body(Matcher::Regex("file_uri".into()))
            .with_status(200)
            .with_header("content-type", "application/json")
            .with_body(r#"{"totalTokens":777}"#)
            .create();

        let _delete = server
            .mock("DELETE", "/v1beta/files/video-1")
            .match_query(Matcher::UrlEncoded("key".into(), "test-key".into()))
            .with_status(200)
            .create();

        let dir = tempdir().unwrap();
        let path = dir.path().join("clip.mp4");
        fs::write(&path, b"fake-video").unwrap();

        let client = GeminiClient::new("test-key".to_string(), server.url()).unwrap();
        let response = client
            .count_uploaded_video("gemini-2.0-flash", &path, "video/mp4")
            .unwrap();
        assert_eq!(response.total_tokens, 777);
    }
}
