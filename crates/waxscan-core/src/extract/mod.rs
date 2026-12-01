//! Text extraction: turning photos into what is printed on the record.

mod anthropic;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

pub use anthropic::AnthropicExtractor;

use crate::error::Result;
use crate::photo::Photo;

/// What could be read from the photos of one record.
///
/// Every field is best effort. Nothing here is trusted on its own: it only
/// feeds the Discogs search and the ranking.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Extraction {
    /// Strings the extractor believes are catalogue numbers, likeliest first.
    pub catno_candidates: Vec<String>,
    pub label: Option<String>,
    pub artist: Option<String>,
    pub title: Option<String>,
    /// Every other line of text that was legible, as printed.
    pub raw_text: Vec<String>,
}

impl Extraction {
    pub fn is_empty(&self) -> bool {
        self.catno_candidates.is_empty()
            && self.label.is_none()
            && self.artist.is_none()
            && self.title.is_none()
            && self.raw_text.is_empty()
    }

    /// Trim everything and drop blank strings, so downstream code can rely
    /// on `Some` meaning "there is text".
    pub fn cleaned(mut self) -> Self {
        fn clean(value: Option<String>) -> Option<String> {
            value
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
        }
        fn clean_all(values: Vec<String>) -> Vec<String> {
            values
                .into_iter()
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
                .collect()
        }
        self.catno_candidates = clean_all(self.catno_candidates);
        self.raw_text = clean_all(self.raw_text);
        self.label = clean(self.label);
        self.artist = clean(self.artist);
        self.title = clean(self.title);
        self
    }
}

/// Reads the text on a record. Implementations: a vision LLM today, local
/// OCR tomorrow.
#[async_trait]
pub trait Extractor: Send + Sync {
    /// Short identifier shown in reports (`anthropic`, `ocrs`, ...).
    fn name(&self) -> &str;

    /// All photos show the same record (label, sleeve front, sleeve back).
    async fn extract(&self, photos: &[Photo]) -> Result<Extraction>;
}
