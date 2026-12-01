//! Minimal Discogs API client: database search, identity, add to collection.
//!
//! Authentication uses a personal access token
//! (<https://www.discogs.com/settings/developers>). Discogs allows 60
//! authenticated requests per minute; the client backs off on 429 and slows
//! down when the remaining budget reported by the API is nearly spent.

use std::time::Duration;

use reqwest::header::{AUTHORIZATION, RETRY_AFTER};
use reqwest::{RequestBuilder, Response, StatusCode};
use serde::{Deserialize, Deserializer, Serialize};

use crate::error::{Error, Result};

const SERVICE: &str = "Discogs";
const DEFAULT_BASE_URL: &str = "https://api.discogs.com";
const USER_AGENT: &str = concat!(
    "waxscan/",
    env!("CARGO_PKG_VERSION"),
    " +https://github.com/sudo-bngz/waxscan"
);
const REMAINING_HEADER: &str = "x-discogs-ratelimit-remaining";

/// Folder every Discogs collection has; new items land here by default.
pub const UNCATEGORIZED_FOLDER: u64 = 1;

#[derive(Debug, Clone)]
pub struct DiscogsClient {
    http: reqwest::Client,
    token: String,
    base_url: String,
    max_retries: u32,
    retry_base: Duration,
    low_budget_pause: Duration,
}

/// Filters for `GET /database/search`. Empty fields are not sent.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SearchQuery {
    /// Free-text query.
    pub query: Option<String>,
    pub catno: Option<String>,
    pub barcode: Option<String>,
    pub label: Option<String>,
    pub artist: Option<String>,
    pub release_title: Option<String>,
    /// Discogs format name, e.g. `Vinyl`.
    pub format: Option<String>,
    /// Results per page (Discogs caps this at 100). Defaults to 25.
    pub per_page: Option<u32>,
}

impl SearchQuery {
    pub fn catno(catno: impl Into<String>) -> Self {
        Self {
            catno: Some(catno.into()),
            ..Self::default()
        }
    }

    pub fn barcode(barcode: impl Into<String>) -> Self {
        Self {
            barcode: Some(barcode.into()),
            ..Self::default()
        }
    }

    pub fn with_format(mut self, format: Option<&str>) -> Self {
        self.format = format.map(str::to_string);
        self
    }

    fn params(&self) -> Vec<(&'static str, String)> {
        let mut params = vec![
            ("type", "release".to_string()),
            ("per_page", self.per_page.unwrap_or(25).to_string()),
        ];
        let fields = [
            ("q", &self.query),
            ("catno", &self.catno),
            ("barcode", &self.barcode),
            ("label", &self.label),
            ("artist", &self.artist),
            ("release_title", &self.release_title),
            ("format", &self.format),
        ];
        for (key, value) in fields {
            if let Some(value) = value.as_deref().map(str::trim).filter(|v| !v.is_empty()) {
                params.push((key, value.to_string()));
            }
        }
        params
    }
}

/// One release from a database search.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchResult {
    pub id: u64,
    /// `Artist - Title`, as Discogs formats it.
    #[serde(default, deserialize_with = "null_as_default")]
    pub title: String,
    #[serde(default, deserialize_with = "string_or_number")]
    pub year: Option<String>,
    #[serde(default)]
    pub country: Option<String>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub format: Vec<String>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub label: Vec<String>,
    #[serde(default)]
    pub catno: Option<String>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub barcode: Vec<String>,
    #[serde(default)]
    pub thumb: Option<String>,
}

impl SearchResult {
    /// Public page of the release.
    pub fn url(&self) -> String {
        format!("https://www.discogs.com/release/{}", self.id)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Identity {
    pub id: u64,
    pub username: String,
}

#[derive(Deserialize)]
struct SearchPage {
    // Required on purpose: a 200 without `results` is not a search page, and
    // must not be mistaken for "no match".
    results: Vec<SearchResult>,
}

#[derive(Deserialize)]
struct AddedInstance {
    instance_id: u64,
}

impl DiscogsClient {
    pub fn new(token: impl Into<String>) -> Result<Self> {
        Ok(Self {
            http: reqwest::Client::builder().user_agent(USER_AGENT).build()?,
            token: token.into(),
            base_url: DEFAULT_BASE_URL.to_string(),
            max_retries: 3,
            retry_base: Duration::from_secs(2),
            low_budget_pause: Duration::from_secs(2),
        })
    }

    /// Point the client at another host (tests, a caching proxy).
    pub fn with_base_url(mut self, base_url: impl Into<String>) -> Self {
        self.base_url = base_url.into().trim_end_matches('/').to_string();
        self
    }

    /// Tune the 429 backoff: `base`, then doubled on each further retry,
    /// unless the response carries `Retry-After`.
    pub fn with_retry(mut self, max_retries: u32, base: Duration) -> Self {
        self.max_retries = max_retries;
        self.retry_base = base;
        self
    }

    /// Search releases. Returns the first page only: a scan needs the best
    /// few matches, not the long tail.
    pub async fn search(&self, query: &SearchQuery) -> Result<Vec<SearchResult>> {
        let url = format!("{}/database/search", self.base_url);
        let params = query.params();
        let response = self.send(|| self.http.get(&url).query(&params)).await?;
        Ok(response.json::<SearchPage>().await?.results)
    }

    /// The account the token belongs to.
    pub async fn identity(&self) -> Result<Identity> {
        let url = format!("{}/oauth/identity", self.base_url);
        let response = self.send(|| self.http.get(&url)).await?;
        Ok(response.json().await?)
    }

    /// Add a release to a collection folder. Returns the new instance id.
    ///
    /// Discogs happily stores duplicates: calling this twice adds two copies.
    pub async fn add_to_collection(
        &self,
        username: &str,
        folder_id: u64,
        release_id: u64,
    ) -> Result<u64> {
        let url = format!(
            "{}/users/{username}/collection/folders/{folder_id}/releases/{release_id}",
            self.base_url
        );
        let response = self.send(|| self.http.post(&url)).await?;
        Ok(response.json::<AddedInstance>().await?.instance_id)
    }

    async fn send(&self, build: impl Fn() -> RequestBuilder) -> Result<Response> {
        let mut attempt = 0;
        loop {
            let response = build()
                .header(AUTHORIZATION, format!("Discogs token={}", self.token))
                .send()
                .await?;
            let status = response.status();

            if status == StatusCode::TOO_MANY_REQUESTS && attempt < self.max_retries {
                let wait = header_u64(&response, RETRY_AFTER.as_str())
                    .map(Duration::from_secs)
                    .unwrap_or(self.retry_base * 2u32.pow(attempt));
                tokio::time::sleep(wait).await;
                attempt += 1;
                continue;
            }

            if !status.is_success() {
                return Err(Error::Api {
                    service: SERVICE,
                    status: status.as_u16(),
                    body: response.text().await.unwrap_or_default(),
                });
            }

            // The budget is a moving one-minute window: when it is nearly
            // spent, a short pause is cheaper than a 429 round trip.
            if header_u64(&response, REMAINING_HEADER).is_some_and(|left| left <= 1) {
                tokio::time::sleep(self.low_budget_pause).await;
            }
            return Ok(response);
        }
    }
}

fn header_u64(response: &Response, name: &str) -> Option<u64> {
    response
        .headers()
        .get(name)?
        .to_str()
        .ok()?
        .trim()
        .parse()
        .ok()
}

fn null_as_default<'de, D, T>(deserializer: D) -> std::result::Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Default + Deserialize<'de>,
{
    Ok(Option::<T>::deserialize(deserializer)?.unwrap_or_default())
}

/// Discogs sends `year` as a string in search results and as a number
/// elsewhere; accept both, and treat `0` or blank as unknown.
fn string_or_number<'de, D>(deserializer: D) -> std::result::Result<Option<String>, D::Error>
where
    D: Deserializer<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Raw {
        Text(String),
        Number(u64),
    }
    let value = match Option::<Raw>::deserialize(deserializer)? {
        Some(Raw::Text(text)) => text.trim().to_string(),
        Some(Raw::Number(number)) => number.to_string(),
        None => return Ok(None),
    };
    Ok(Some(value).filter(|v| !v.is_empty() && v != "0"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_result_tolerates_sparse_payloads() {
        let result: SearchResult = serde_json::from_str(
            r#"{"id": 42, "title": "A - B", "year": 2019, "label": null, "country": null}"#,
        )
        .unwrap();
        assert_eq!(result.year.as_deref(), Some("2019"));
        assert!(result.label.is_empty());
        assert_eq!(result.country, None);
        assert_eq!(result.url(), "https://www.discogs.com/release/42");
    }

    #[test]
    fn year_zero_is_unknown() {
        let result: SearchResult = serde_json::from_str(r#"{"id": 1, "year": "0"}"#).unwrap();
        assert_eq!(result.year, None);
    }

    #[test]
    fn params_skip_empty_fields() {
        let query = SearchQuery {
            catno: Some(" MMBT006 ".into()),
            label: Some("  ".into()),
            ..SearchQuery::default()
        }
        .with_format(Some("Vinyl"));
        assert_eq!(
            query.params(),
            vec![
                ("type", "release".to_string()),
                ("per_page", "25".to_string()),
                ("catno", "MMBT006".to_string()),
                ("format", "Vinyl".to_string()),
            ]
        );
    }
}
