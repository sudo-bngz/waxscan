//! Vision LLM extractor on the Anthropic Messages API.
//!
//! The model is forced to answer through a tool call, so the reply is a JSON
//! object matching [`Extraction`] rather than prose to parse.

use async_trait::async_trait;
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde_json::{Value, json};

use super::{Extraction, Extractor};
use crate::error::{Error, Result};
use crate::photo::Photo;

const SERVICE: &str = "Anthropic";
const DEFAULT_BASE_URL: &str = "https://api.anthropic.com";
const API_VERSION: &str = "2023-06-01";
const TOOL_NAME: &str = "report_record";

/// Longest edge sent to the model: enough to read label small print while
/// keeping the upload and the image token cost down.
const MAX_EDGE: u32 = 1568;
const JPEG_QUALITY: u8 = 85;

const SYSTEM_PROMPT: &str = "\
You read photos of vinyl records: centre labels, sleeves, spines, inserts. \
All photos in one request show the same record. Transcribe what is printed; \
never guess or complete text you cannot read.

The catalogue number is a short code assigned by the label, usually a few \
letters followed by digits (MMBT006, TRESOR 11, R&S 9301). It is not the \
barcode, the label code (LC 12345), the speed (33 RPM, 45 RPM), a rights \
society (GEMA, SACEM, BIEM), a year, or a matrix number scratched in the \
run-out. Keep its spelling exactly as printed, including spaces and dashes. \
If several strings could be the catalogue number, list them all, likeliest \
first. If none is visible, return an empty list.";

pub struct AnthropicExtractor {
    http: reqwest::Client,
    api_key: String,
    model: String,
    base_url: String,
}

impl AnthropicExtractor {
    pub const DEFAULT_MODEL: &str = "claude-haiku-5-5";

    pub fn new(api_key: impl Into<String>) -> Self {
        Self {
            http: reqwest::Client::new(),
            api_key: api_key.into(),
            model: Self::DEFAULT_MODEL.to_string(),
            base_url: DEFAULT_BASE_URL.to_string(),
        }
    }

    pub fn with_model(mut self, model: impl Into<String>) -> Self {
        self.model = model.into();
        self
    }

    /// Point the client at another host (tests, a proxy, a gateway).
    pub fn with_base_url(mut self, base_url: impl Into<String>) -> Self {
        self.base_url = base_url.into().trim_end_matches('/').to_string();
        self
    }

    fn request_body(&self, photos: &[Photo]) -> Result<Value> {
        let mut content = Vec::with_capacity(photos.len() + 1);
        for photo in photos {
            let jpeg = photo.to_jpeg(MAX_EDGE, JPEG_QUALITY)?;
            content.push(json!({
                "type": "image",
                "source": {
                    "type": "base64",
                    "media_type": "image/jpeg",
                    "data": STANDARD.encode(jpeg),
                },
            }));
        }
        content.push(json!({
            "type": "text",
            "text": "Report what is printed on this record.",
        }));

        Ok(json!({
            "model": self.model,
            "max_tokens": 1024,
            "system": SYSTEM_PROMPT,
            "tools": [{
                "name": TOOL_NAME,
                "description": "Report the text read on the record.",
                "input_schema": {
                    "type": "object",
                    "properties": {
                        "catno_candidates": {
                            "type": "array",
                            "items": { "type": "string" },
                            "description": "Possible catalogue numbers exactly as printed, likeliest first.",
                        },
                        "label": {
                            "type": ["string", "null"],
                            "description": "Record label name.",
                        },
                        "artist": {
                            "type": ["string", "null"],
                            "description": "Main artist as credited.",
                        },
                        "title": {
                            "type": ["string", "null"],
                            "description": "Release title (EP or album), not a track title.",
                        },
                        "raw_text": {
                            "type": "array",
                            "items": { "type": "string" },
                            "description": "Every other legible line, one entry per line.",
                        },
                    },
                    "required": ["catno_candidates", "raw_text"],
                },
            }],
            "tool_choice": { "type": "tool", "name": TOOL_NAME },
            "messages": [{ "role": "user", "content": content }],
        }))
    }
}

#[async_trait]
impl Extractor for AnthropicExtractor {
    fn name(&self) -> &str {
        "anthropic"
    }

    async fn extract(&self, photos: &[Photo]) -> Result<Extraction> {
        if photos.is_empty() {
            return Ok(Extraction::default());
        }

        let response = self
            .http
            .post(format!("{}/v1/messages", self.base_url))
            .header("x-api-key", &self.api_key)
            .header("anthropic-version", API_VERSION)
            .json(&self.request_body(photos)?)
            .send()
            .await?;

        let status = response.status();
        if !status.is_success() {
            return Err(Error::Api {
                service: SERVICE,
                status: status.as_u16(),
                body: response.text().await.unwrap_or_default(),
            });
        }

        let payload: Value = response.json().await?;
        let input = payload["content"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|block| block["type"] == "tool_use" && block["name"] == TOOL_NAME)
            .map(|block| block["input"].clone())
            .ok_or_else(|| Error::Unexpected {
                service: SERVICE,
                message: format!(
                    "no {TOOL_NAME} tool call in the reply (stop_reason: {})",
                    payload["stop_reason"]
                ),
            })?;

        let extraction: Extraction =
            serde_json::from_value(input).map_err(|e| Error::Unexpected {
                service: SERVICE,
                message: format!("tool input does not match the schema: {e}"),
            })?;
        Ok(extraction.cleaned())
    }
}
