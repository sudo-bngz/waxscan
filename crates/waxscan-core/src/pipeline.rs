//! The scan pipeline: barcode, then text extraction, then Discogs.

use serde::Serialize;

use crate::discogs::{DiscogsClient, SearchQuery, SearchResult};
use crate::error::Result;
use crate::extract::{Extraction, Extractor};
use crate::photo::Photo;
use crate::rank::{Candidate, MatchedBy, rank};
use crate::{barcode, catno};

#[derive(Debug, Clone)]
pub struct ScanOptions {
    /// Try to decode a barcode before calling the extractor.
    pub use_barcode: bool,
    /// Restrict Discogs searches to the `Vinyl` format.
    pub vinyl_only: bool,
    /// How many candidates to keep.
    pub max_results: usize,
    /// How many catalogue number candidates to search for.
    pub max_catnos: usize,
}

impl Default for ScanOptions {
    fn default() -> Self {
        Self {
            use_barcode: true,
            vinyl_only: true,
            max_results: 8,
            max_catnos: 4,
        }
    }
}

impl ScanOptions {
    fn format(&self) -> Option<&'static str> {
        self.vinyl_only.then_some("Vinyl")
    }
}

/// Everything learned about one record, for display and for debugging a miss.
#[derive(Debug, Clone, Serialize)]
pub struct ScanReport {
    /// Barcodes decoded from the photos.
    pub barcodes: Vec<String>,
    /// Extractor that read the text; `None` when a barcode was enough.
    pub extractor: Option<String>,
    pub extraction: Option<Extraction>,
    /// Catalogue numbers that were searched, likeliest first.
    pub catnos: Vec<String>,
    /// Discogs releases, best match first.
    pub candidates: Vec<Candidate>,
}

pub struct Scanner {
    extractor: Box<dyn Extractor>,
    discogs: DiscogsClient,
    options: ScanOptions,
}

impl Scanner {
    pub fn new(extractor: Box<dyn Extractor>, discogs: DiscogsClient) -> Self {
        Self {
            extractor,
            discogs,
            options: ScanOptions::default(),
        }
    }

    pub fn with_options(mut self, options: ScanOptions) -> Self {
        self.options = options;
        self
    }

    /// Identify one record from one or more photos of it.
    ///
    /// A barcode that resolves on Discogs short-circuits the extractor: it
    /// is both cheaper and more reliable than reading the label.
    pub async fn scan(&self, photos: &[Photo]) -> Result<ScanReport> {
        let mut barcodes: Vec<String> = Vec::new();
        if self.options.use_barcode {
            // Decoding is CPU-bound; a server should move it to a blocking
            // thread.
            for code in photos.iter().filter_map(barcode::decode) {
                if !barcodes.contains(&code) {
                    barcodes.push(code);
                }
            }
        }

        let mut found = Vec::new();
        for code in &barcodes {
            found.extend(self.search_barcode(code).await?);
        }
        if !found.is_empty() {
            let candidates = rank(found, &Extraction::default(), &[], self.options.max_results);
            return Ok(ScanReport {
                barcodes,
                extractor: None,
                extraction: None,
                catnos: Vec::new(),
                candidates,
            });
        }

        let extraction = self.extractor.extract(photos).await?;
        let (catnos, candidates) = find_releases(&self.discogs, &extraction, &self.options).await?;
        Ok(ScanReport {
            barcodes,
            extractor: Some(self.extractor.name().to_string()),
            extraction: Some(extraction),
            catnos,
            candidates,
        })
    }

    async fn search_barcode(&self, code: &str) -> Result<Vec<(SearchResult, MatchedBy)>> {
        for variant in barcode::variants(code) {
            let query = SearchQuery::barcode(variant).with_format(self.options.format());
            let results = self.discogs.search(&query).await?;
            if !results.is_empty() {
                return Ok(tag(results, MatchedBy::Barcode));
            }
        }
        Ok(Vec::new())
    }
}

/// Search Discogs for what was read and rank the results. Returns the
/// catalogue numbers that were tried along with the candidates.
///
/// Usable without any extractor: fill an [`Extraction`] by hand.
pub async fn find_releases(
    discogs: &DiscogsClient,
    extraction: &Extraction,
    options: &ScanOptions,
) -> Result<(Vec<String>, Vec<Candidate>)> {
    let mut catnos = catno::candidates(extraction);
    catnos.truncate(options.max_catnos);

    let mut found = Vec::new();
    for candidate in &catnos {
        // A bare number ("001") matches thousands of releases: narrow it
        // with the label when there is one.
        let needs_label = !catno::normalize(candidate).chars().any(char::is_alphabetic);
        for variant in catno::variants(candidate) {
            let mut query = SearchQuery::catno(variant).with_format(options.format());
            if needs_label {
                query.label = extraction.label.clone();
            }
            let results = discogs.search(&query).await?;
            if !results.is_empty() {
                found.extend(tag(results, MatchedBy::Catno));
                break;
            }
        }
    }

    // No catalogue number, or none known to Discogs: fall back to the text.
    if found.is_empty() && (extraction.artist.is_some() || extraction.title.is_some()) {
        let structured = SearchQuery {
            artist: extraction.artist.clone(),
            release_title: extraction.title.clone(),
            ..SearchQuery::default()
        }
        .with_format(options.format());
        let mut results = discogs.search(&structured).await?;

        if results.is_empty() {
            let words: Vec<&str> = [&extraction.artist, &extraction.title, &extraction.label]
                .into_iter()
                .filter_map(|field| field.as_deref())
                .collect();
            let free_text = SearchQuery {
                query: Some(words.join(" ")),
                ..SearchQuery::default()
            }
            .with_format(options.format());
            results = discogs.search(&free_text).await?;
        }
        found.extend(tag(results, MatchedBy::Text));
    }

    let candidates = rank(found, extraction, &catnos, options.max_results);
    Ok((catnos, candidates))
}

fn tag(results: Vec<SearchResult>, matched_by: MatchedBy) -> Vec<(SearchResult, MatchedBy)> {
    results
        .into_iter()
        .map(|release| (release, matched_by))
        .collect()
}
