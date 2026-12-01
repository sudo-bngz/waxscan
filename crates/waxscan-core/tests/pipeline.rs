//! End-to-end tests against mocked Discogs and Anthropic APIs.

use std::time::Duration;

use async_trait::async_trait;
use image::{DynamicImage, GrayImage, Luma, RgbImage};
use rxing::{BarcodeFormat, MultiFormatWriter, Writer};
use serde_json::json;
use waxscan_core::{
    AnthropicExtractor, DiscogsClient, Error, Extraction, Extractor, MatchedBy, Photo, Result,
    ScanOptions, Scanner, SearchQuery, find_releases,
};
use wiremock::matchers::{body_partial_json, header, method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn discogs(server: &MockServer) -> DiscogsClient {
    DiscogsClient::new("secret")
        .unwrap()
        .with_base_url(server.uri())
        .with_retry(2, Duration::from_millis(5))
}

fn blank_photo() -> Photo {
    Photo::from_image("blank", DynamicImage::ImageRgb8(RgbImage::new(64, 64)))
}

fn barcode_photo(contents: &str) -> Photo {
    let matrix = MultiFormatWriter
        .encode(contents, &BarcodeFormat::EAN_13, 400, 120)
        .unwrap();
    let margin = 40;
    let mut img = GrayImage::from_pixel(
        matrix.getWidth() + 2 * margin,
        matrix.getHeight() + 2 * margin,
        Luma([255]),
    );
    for y in 0..matrix.getHeight() {
        for x in 0..matrix.getWidth() {
            if matrix.get(x, y) {
                img.put_pixel(x + margin, y + margin, Luma([0]));
            }
        }
    }
    Photo::from_image("sleeve", DynamicImage::ImageLuma8(img))
}

fn release(id: u64, catno: &str, title: &str, label: &str) -> serde_json::Value {
    json!({
        "id": id,
        "type": "release",
        "title": title,
        "catno": catno,
        "label": [label],
        "format": ["Vinyl", "12\""],
        "year": "2024",
        "country": "France",
    })
}

fn page(results: Vec<serde_json::Value>) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_json(json!({ "results": results }))
}

/// Extractor returning a canned answer.
struct Fixed(Extraction);

#[async_trait]
impl Extractor for Fixed {
    fn name(&self) -> &str {
        "fixed"
    }

    async fn extract(&self, _photos: &[Photo]) -> Result<Extraction> {
        Ok(self.0.clone())
    }
}

/// Extractor that must not be reached.
struct Unreachable;

#[async_trait]
impl Extractor for Unreachable {
    fn name(&self) -> &str {
        "unreachable"
    }

    async fn extract(&self, _photos: &[Photo]) -> Result<Extraction> {
        panic!("the extractor was called although a barcode resolved");
    }
}

#[tokio::test]
async fn search_sends_token_and_filters() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/database/search"))
        .and(header("authorization", "Discogs token=secret"))
        .and(query_param("type", "release"))
        .and(query_param("catno", "MMBT 006"))
        .and(query_param("format", "Vinyl"))
        .respond_with(page(vec![release(7, "MMBT 006", "A - B", "L")]))
        .expect(1)
        .mount(&server)
        .await;

    let query = SearchQuery::catno("MMBT 006").with_format(Some("Vinyl"));
    let results = discogs(&server).search(&query).await.unwrap();

    assert_eq!(results.len(), 1);
    assert_eq!(results[0].id, 7);
    assert_eq!(results[0].year.as_deref(), Some("2024"));
}

#[tokio::test]
async fn rate_limited_request_is_retried() {
    let server = MockServer::start().await;
    Mock::given(path("/database/search"))
        .respond_with(ResponseTemplate::new(429))
        .up_to_n_times(1)
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(path("/database/search"))
        .respond_with(page(vec![release(1, "X1", "A - B", "L")]))
        .expect(1)
        .mount(&server)
        .await;

    let results = discogs(&server)
        .search(&SearchQuery::catno("X1"))
        .await
        .unwrap();
    assert_eq!(results.len(), 1);
}

#[tokio::test]
async fn persistent_rate_limit_becomes_an_error() {
    let server = MockServer::start().await;
    Mock::given(path("/database/search"))
        .respond_with(ResponseTemplate::new(429).set_body_string("slow down"))
        .expect(3) // first attempt + 2 retries
        .mount(&server)
        .await;

    let error = discogs(&server)
        .search(&SearchQuery::catno("X1"))
        .await
        .unwrap_err();
    assert!(matches!(error, Error::Api { status: 429, .. }), "{error}");
}

#[tokio::test]
async fn add_to_collection_posts_to_the_user_folder() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/oauth/identity"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({ "id": 1, "username": "nico" })),
        )
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/users/nico/collection/folders/1/releases/249504"))
        .respond_with(ResponseTemplate::new(201).set_body_json(json!({ "instance_id": 99 })))
        .expect(1)
        .mount(&server)
        .await;

    let client = discogs(&server);
    let me = client.identity().await.unwrap();
    let instance = client
        .add_to_collection(&me.username, 1, 249504)
        .await
        .unwrap();
    assert_eq!(instance, 99);
}

#[tokio::test]
async fn anthropic_extractor_reads_the_tool_call() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/messages"))
        .and(header("x-api-key", "sk-test"))
        .and(header("anthropic-version", "2023-06-01"))
        .and(body_partial_json(json!({
            "model": "test-model",
            "tool_choice": { "type": "tool", "name": "report_record" },
        })))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "stop_reason": "tool_use",
            "content": [{
                "type": "tool_use",
                "id": "toolu_1",
                "name": "report_record",
                "input": {
                    "catno_candidates": [" MMBT006 ", ""],
                    "label": "Momo's Basement",
                    "artist": null,
                    "raw_text": ["SIDE A", "33 RPM"],
                },
            }],
        })))
        .expect(1)
        .mount(&server)
        .await;

    let extractor = AnthropicExtractor::new("sk-test")
        .with_model("test-model")
        .with_base_url(server.uri());
    let extraction = extractor.extract(&[blank_photo()]).await.unwrap();

    assert_eq!(extraction.catno_candidates, vec!["MMBT006"]);
    assert_eq!(extraction.label.as_deref(), Some("Momo's Basement"));
    assert_eq!(extraction.artist, None);
    assert_eq!(extraction.raw_text, vec!["SIDE A", "33 RPM"]);

    // The photo travels as a base64 JPEG block ahead of the instruction.
    let requests = server.received_requests().await.unwrap();
    let body: serde_json::Value = requests[0].body_json().unwrap();
    let content = &body["messages"][0]["content"];
    assert_eq!(content[0]["type"], "image");
    assert_eq!(content[0]["source"]["media_type"], "image/jpeg");
    assert_eq!(content[1]["type"], "text");
}

#[tokio::test]
async fn anthropic_error_status_is_reported() {
    let server = MockServer::start().await;
    Mock::given(path("/v1/messages"))
        .respond_with(ResponseTemplate::new(401).set_body_string("invalid x-api-key"))
        .mount(&server)
        .await;

    let extractor = AnthropicExtractor::new("bad").with_base_url(server.uri());
    let error = extractor.extract(&[blank_photo()]).await.unwrap_err();
    assert!(matches!(error, Error::Api { status: 401, .. }), "{error}");
}

#[tokio::test]
async fn scan_tries_catno_spellings_and_ranks_the_right_release_first() {
    let server = MockServer::start().await;
    // Discogs has it as "MMBT 006"; the label prints "MMBT006".
    Mock::given(path("/database/search"))
        .and(query_param("catno", "MMBT006"))
        .respond_with(page(vec![]))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(path("/database/search"))
        .and(query_param("catno", "MMBT 006"))
        .respond_with(page(vec![
            release(2, "MMBT 006", "Someone Else - Other Record", "Other Label"),
            release(1, "MMBT 006", "Model 500 - Night Drive", "Momo's Basement"),
        ]))
        .expect(1)
        .mount(&server)
        .await;

    let extraction = Extraction {
        catno_candidates: vec!["MMBT006".into()],
        label: Some("Momo's Basement".into()),
        artist: Some("Model 500".into()),
        title: Some("Night Drive".into()),
        raw_text: vec!["MMBT006".into(), "33 RPM".into()],
    };
    let scanner = Scanner::new(Box::new(Fixed(extraction)), discogs(&server));
    let report = scanner.scan(&[blank_photo()]).await.unwrap();

    assert_eq!(report.extractor.as_deref(), Some("fixed"));
    assert_eq!(report.catnos, vec!["MMBT006"]);
    assert_eq!(report.candidates.len(), 2);
    assert_eq!(report.candidates[0].release.id, 1);
    assert_eq!(report.candidates[0].matched_by, MatchedBy::Catno);
    assert!(report.candidates[0].score > 0.99);
}

#[tokio::test]
async fn find_releases_falls_back_to_artist_and_title() {
    let server = MockServer::start().await;
    Mock::given(path("/database/search"))
        .and(query_param("artist", "Model 500"))
        .and(query_param("release_title", "Night Drive"))
        .respond_with(page(vec![release(
            5,
            "none",
            "Model 500 - Night Drive",
            "Metroplex",
        )]))
        .expect(1)
        .mount(&server)
        .await;

    let extraction = Extraction {
        artist: Some("Model 500".into()),
        title: Some("Night Drive".into()),
        ..Extraction::default()
    };
    let (catnos, candidates) =
        find_releases(&discogs(&server), &extraction, &ScanOptions::default())
            .await
            .unwrap();

    assert!(catnos.is_empty());
    assert_eq!(candidates.len(), 1);
    assert_eq!(candidates[0].matched_by, MatchedBy::Text);
    assert!(candidates[0].score > 0.99);
}

#[tokio::test]
async fn bare_number_catno_is_narrowed_by_label() {
    let server = MockServer::start().await;
    Mock::given(path("/database/search"))
        .and(query_param("catno", "001"))
        .and(query_param("label", "Metroplex"))
        .respond_with(page(vec![release(3, "001", "A - B", "Metroplex")]))
        .expect(1)
        .mount(&server)
        .await;

    let extraction = Extraction {
        catno_candidates: vec!["001".into()],
        label: Some("Metroplex".into()),
        ..Extraction::default()
    };
    let (_, candidates) = find_releases(&discogs(&server), &extraction, &ScanOptions::default())
        .await
        .unwrap();
    assert_eq!(candidates[0].release.id, 3);
}

#[tokio::test]
async fn barcode_hit_skips_the_extractor() {
    let server = MockServer::start().await;
    Mock::given(path("/database/search"))
        .and(query_param("barcode", "5901234123457"))
        .respond_with(page(vec![release(11, "ABC 1", "A - B", "L")]))
        .expect(1)
        .mount(&server)
        .await;

    let scanner = Scanner::new(Box::new(Unreachable), discogs(&server));
    let report = scanner
        .scan(&[barcode_photo("5901234123457")])
        .await
        .unwrap();

    assert_eq!(report.barcodes, vec!["5901234123457"]);
    assert_eq!(report.extractor, None);
    assert_eq!(report.candidates[0].release.id, 11);
    assert_eq!(report.candidates[0].matched_by, MatchedBy::Barcode);
}

#[tokio::test]
async fn unknown_barcode_falls_through_to_the_extractor() {
    let server = MockServer::start().await;
    Mock::given(path("/database/search"))
        .and(query_param("barcode", "5901234123457"))
        .respond_with(page(vec![]))
        .mount(&server)
        .await;
    Mock::given(path("/database/search"))
        .and(query_param("catno", "ABC 1"))
        .respond_with(page(vec![release(11, "ABC 1", "A - B", "L")]))
        .mount(&server)
        .await;

    let extraction = Extraction {
        catno_candidates: vec!["ABC 1".into()],
        ..Extraction::default()
    };
    let scanner = Scanner::new(Box::new(Fixed(extraction)), discogs(&server));
    let report = scanner
        .scan(&[barcode_photo("5901234123457")])
        .await
        .unwrap();

    assert_eq!(report.barcodes, vec!["5901234123457"]);
    assert_eq!(report.extractor.as_deref(), Some("fixed"));
    assert_eq!(report.candidates[0].matched_by, MatchedBy::Catno);
}
