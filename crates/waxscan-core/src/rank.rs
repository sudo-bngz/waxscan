//! Scoring of Discogs releases against what was read on the record.

use std::sync::LazyLock;

use regex::Regex;
use serde::{Deserialize, Serialize};
use strsim::normalized_levenshtein;

use crate::catno;
use crate::discogs::SearchResult;
use crate::extract::Extraction;

const CATNO_WEIGHT: f64 = 0.5;
const TEXT_WEIGHT: f64 = 0.3;
const LABEL_WEIGHT: f64 = 0.2;
/// Floor for a barcode hit: it beats any text-only match.
const BARCODE_BASE: f64 = 0.9;

/// Discogs disambiguation suffix on names: `Model 500 (2)`.
static DISAMBIGUATION: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\(\d+\)").unwrap());

/// Which search surfaced a release.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MatchedBy {
    Barcode,
    Catno,
    Text,
}

/// A release with its confidence, in `0.0..=1.0`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Candidate {
    pub score: f64,
    pub matched_by: MatchedBy,
    pub release: SearchResult,
}

/// Score releases, drop duplicates, sort best first and keep `limit`.
pub fn rank(
    found: Vec<(SearchResult, MatchedBy)>,
    extraction: &Extraction,
    catnos: &[String],
    limit: usize,
) -> Vec<Candidate> {
    let mut candidates: Vec<Candidate> = Vec::new();
    for (release, matched_by) in found {
        if candidates.iter().any(|c| c.release.id == release.id) {
            continue;
        }
        candidates.push(Candidate {
            score: score(&release, extraction, catnos, matched_by),
            matched_by,
            release,
        });
    }
    // Stable sort: ties keep Discogs' own relevance order.
    candidates.sort_by(|a, b| b.score.total_cmp(&a.score));
    candidates.truncate(limit);
    candidates
}

/// Weighted agreement between a release and the evidence. Only the evidence
/// that exists counts: a photo with no legible title is not penalised for it.
pub fn score(
    release: &SearchResult,
    extraction: &Extraction,
    catnos: &[String],
    matched_by: MatchedBy,
) -> f64 {
    let mut total = 0.0;
    let mut weight = 0.0;

    if !catnos.is_empty() {
        let similarity = release
            .catno
            .as_deref()
            .map_or(0.0, |theirs| catno_similarity(catnos, theirs));
        total += CATNO_WEIGHT * similarity;
        weight += CATNO_WEIGHT;
    }
    if let Some(similarity) = text_similarity(extraction, &release.title) {
        total += TEXT_WEIGHT * similarity;
        weight += TEXT_WEIGHT;
    }
    if let Some(label) = extraction.label.as_deref() {
        let similarity = release
            .label
            .iter()
            .map(|theirs| similarity(label, theirs))
            .fold(0.0, f64::max);
        total += LABEL_WEIGHT * similarity;
        weight += LABEL_WEIGHT;
    }

    let agreement = if weight > 0.0 { total / weight } else { 0.0 };
    match matched_by {
        MatchedBy::Barcode => BARCODE_BASE + (1.0 - BARCODE_BASE) * agreement,
        MatchedBy::Catno | MatchedBy::Text => agreement,
    }
}

fn catno_similarity(ours: &[String], theirs: &str) -> f64 {
    let theirs = catno::normalize(theirs);
    ours.iter()
        .map(|candidate| {
            let ours = catno::normalize(candidate);
            if ours == theirs {
                1.0
            } else if ours.len().min(theirs.len()) >= 4
                && (ours.contains(&theirs) || theirs.contains(&ours))
            {
                0.85
            } else {
                normalized_levenshtein(&ours, &theirs)
            }
        })
        .fold(0.0, f64::max)
}

/// Compare the artist and title that were read with Discogs' `Artist - Title`.
fn text_similarity(extraction: &Extraction, release_title: &str) -> Option<f64> {
    let (their_artist, their_title) = release_title
        .split_once(" - ")
        .unwrap_or(("", release_title));
    match (extraction.artist.as_deref(), extraction.title.as_deref()) {
        (Some(artist), Some(title)) if !their_artist.is_empty() => {
            Some((similarity(artist, their_artist) + similarity(title, their_title)) / 2.0)
        }
        (Some(artist), Some(title)) => Some(similarity(&format!("{artist} {title}"), their_title)),
        (Some(artist), None) => Some(similarity(artist, their_artist)),
        (None, Some(title)) => Some(similarity(title, their_title)),
        (None, None) => None,
    }
}

fn similarity(a: &str, b: &str) -> f64 {
    let (a, b) = (fold(a), fold(b));
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    if a == b {
        return 1.0;
    }
    let distance = normalized_levenshtein(&a, &b);
    // "Momo's Basement" against "Momo's Basement Records".
    if a.len().min(b.len()) >= 4 && (a.contains(&b) || b.contains(&a)) {
        distance.max(0.9)
    } else {
        distance
    }
}

/// Lowercase, letters and digits only, single spaces, no Discogs suffixes.
fn fold(text: &str) -> String {
    let text = DISAMBIGUATION.replace_all(text, " ");
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if c.is_alphanumeric() {
            out.extend(c.to_lowercase());
        } else if c.is_whitespace() && !out.ends_with(' ') {
            out.push(' ');
        }
    }
    out.trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release(id: u64, catno: &str, title: &str, label: &str) -> SearchResult {
        SearchResult {
            id,
            catno: Some(catno.to_string()),
            title: title.to_string(),
            label: vec![label.to_string()],
            ..SearchResult::default()
        }
    }

    fn evidence() -> (Extraction, Vec<String>) {
        let extraction = Extraction {
            catno_candidates: vec!["MMBT006".into()],
            label: Some("Momo's Basement".into()),
            artist: Some("Model 500".into()),
            title: Some("Night Drive".into()),
            raw_text: vec![],
        };
        let catnos = vec!["MMBT006".to_string()];
        (extraction, catnos)
    }

    #[test]
    fn exact_match_scores_one() {
        let (extraction, catnos) = evidence();
        let exact = release(
            1,
            "MMBT 006",
            "Model 500 (2) - Night Drive",
            "Momo's Basement",
        );
        let score = score(&exact, &extraction, &catnos, MatchedBy::Catno);
        assert!((score - 1.0).abs() < 1e-9, "score was {score}");
    }

    #[test]
    fn fold_strips_disambiguation_and_punctuation() {
        assert_eq!(fold("Model 500 (2)"), "model 500");
        assert_eq!(fold("  Momo's   Basement* "), "momos basement");
    }

    #[test]
    fn right_release_outranks_same_catno_on_another_label() {
        let (extraction, catnos) = evidence();
        let ranked = rank(
            vec![
                (
                    release(2, "MMBT006", "Someone Else - Other Record", "Other Label"),
                    MatchedBy::Catno,
                ),
                (
                    release(1, "MMBT 006", "Model 500 - Night Drive", "Momo's Basement"),
                    MatchedBy::Catno,
                ),
            ],
            &extraction,
            &catnos,
            10,
        );
        assert_eq!(ranked[0].release.id, 1);
        assert!(ranked[0].score > ranked[1].score + 0.2);
    }

    #[test]
    fn barcode_hit_beats_text_only_match() {
        let ranked = rank(
            vec![
                (
                    release(1, "MMBT 006", "Model 500 - Night Drive", "Momo's Basement"),
                    MatchedBy::Text,
                ),
                (
                    release(2, "X", "Unknown - Unknown", "Unknown"),
                    MatchedBy::Barcode,
                ),
            ],
            &Extraction::default(),
            &[],
            10,
        );
        assert_eq!(ranked[0].release.id, 2);
    }

    #[test]
    fn duplicates_are_dropped_and_limit_applies() {
        let (extraction, catnos) = evidence();
        let same = release(1, "MMBT006", "A - B", "L");
        let found = vec![
            (same.clone(), MatchedBy::Catno),
            (same, MatchedBy::Text),
            (release(2, "MMBT006", "C - D", "L"), MatchedBy::Catno),
            (release(3, "MMBT006", "E - F", "L"), MatchedBy::Catno),
        ];

        let all = rank(found.clone(), &extraction, &catnos, 10);
        let mut ids: Vec<u64> = all.iter().map(|c| c.release.id).collect();
        ids.sort_unstable();
        assert_eq!(ids, vec![1, 2, 3]);

        assert_eq!(rank(found, &extraction, &catnos, 2).len(), 2);
    }

    #[test]
    fn missing_evidence_is_not_penalised() {
        let extraction = Extraction::default();
        let catnos = vec!["MMBT006".to_string()];
        let found = release(1, "MMBT-006", "A - B", "L");
        assert_eq!(score(&found, &extraction, &catnos, MatchedBy::Catno), 1.0);
    }
}
