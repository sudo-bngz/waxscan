//! Catalogue number candidates: detection in raw text, normalisation, and
//! the spelling variants worth trying on Discogs.

use std::sync::LazyLock;

use regex::Regex;

use crate::extract::Extraction;

/// `PREFIX`, optional separator, digits, optional short suffix:
/// `MMBT006`, `MMBT 006`, `TRESOR-11`, `R&S 9301B`, `WAX.002`.
static CATNO: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\b([A-Z][A-Z&]{1,7})[ \t]?[-._/]?[ \t]?(\d{2,6}[A-Z]{0,2})\b").unwrap()
});

/// Splits a candidate into its letter prefix and the rest.
static PARTS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^([A-Za-z&]+)[ \t\-._/]*(\d.*)$").unwrap());

/// Uppercase words that precede a number on a record without being a
/// catalogue prefix (speeds, sides, rights societies, label codes, dates).
const NOT_A_PREFIX: &[&str] = &[
    "RPM", "BPM", "SIDE", "FACE", "VOL", "VOLUME", "PART", "NO", "NR", "LC", "TEL", "FAX", "BOX",
    "PO", "EAN", "UPC", "ISRC", "GEMA", "BIEM", "SACEM", "SDRM", "MADE", "IN", "AT", "JAN", "FEB",
    "MAR", "APR", "MAY", "JUN", "JUL", "AUG", "SEP", "SEPT", "OCT", "NOV", "DEC",
];

/// Comparison key: uppercase letters and digits only, so that `MMBT 006`,
/// `mmbt-006` and `MMBT006` are equal.
pub fn normalize(catno: &str) -> String {
    catno
        .chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_uppercase)
        .collect()
}

/// Catalogue-number-looking tokens found in free text, in reading order.
///
/// Only uppercase prefixes are considered: lowercase matching drowns the
/// result in "track 02" and "side 1" noise.
pub fn find_in_text(text: &str) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    for caps in CATNO.captures_iter(text) {
        let prefix = &caps[1];
        let number = &caps[2];
        if NOT_A_PREFIX.contains(&prefix) || looks_like_year(number) {
            continue;
        }
        let whole = caps[0].trim().to_string();
        if !found.iter().any(|f| normalize(f) == normalize(&whole)) {
            found.push(whole);
        }
    }
    found
}

fn looks_like_year(number: &str) -> bool {
    number.len() == 4
        && number
            .parse::<u32>()
            .is_ok_and(|n| (1950..=2040).contains(&n))
}

/// All candidates for one extraction, most trusted first: what the extractor
/// labelled as a catalogue number, then whatever the pattern finds in the
/// raw text. Deduplicated on the normalised form.
pub fn candidates(extraction: &Extraction) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let from_text = extraction.raw_text.iter().flat_map(|l| find_in_text(l));
    for candidate in extraction.catno_candidates.iter().cloned().chain(from_text) {
        let candidate = candidate.trim().to_string();
        let key = normalize(&candidate);
        if key.is_empty() || out.iter().any(|c| normalize(c) == key) {
            continue;
        }
        out.push(candidate);
    }
    out
}

/// Spellings to try on Discogs for one candidate, as read first.
///
/// Discogs stores the catalogue number as submitted, and `MMBT006`,
/// `MMBT 006` and `MMBT-006` do not match each other in search.
pub fn variants(catno: &str) -> Vec<String> {
    let catno = catno.trim();
    let mut out = vec![catno.to_string()];
    let mut push = |v: String| {
        if !v.is_empty() && !out.contains(&v) {
            out.push(v);
        }
    };
    if let Some(caps) = PARTS.captures(catno) {
        let (prefix, rest) = (&caps[1], &caps[2]);
        push(format!("{prefix} {rest}"));
        push(format!("{prefix}{rest}"));
        push(format!("{prefix}-{rest}"));
    } else {
        push(catno.replace([' ', '-', '.', '_'], ""));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_ignores_case_and_separators() {
        assert_eq!(normalize("MMBT 006"), "MMBT006");
        assert_eq!(normalize("mmbt-006"), "MMBT006");
        assert_eq!(normalize("Wax.002"), "WAX002");
    }

    #[test]
    fn finds_catnos_in_label_text() {
        let text = "MOMO'S BASEMENT  MMBT006  SIDE A 33 RPM  MADE IN FRANCE";
        assert_eq!(find_in_text(text), vec!["MMBT006"]);
    }

    #[test]
    fn finds_separated_and_suffixed_forms() {
        assert_eq!(find_in_text("TRESOR-11"), vec!["TRESOR-11"]);
        assert_eq!(find_in_text("cat: WAX 002"), vec!["WAX 002"]);
        assert_eq!(find_in_text("R&S 9301B"), vec!["R&S 9301B"]);
    }

    #[test]
    fn skips_speeds_label_codes_and_years() {
        assert!(find_in_text("RPM 45").is_empty());
        assert!(find_in_text("LC 12345").is_empty());
        assert!(find_in_text("GEMA 2019").is_empty());
        assert!(find_in_text("PARIS 2024").is_empty());
        assert!(find_in_text("track 02 side 1").is_empty());
    }

    #[test]
    fn dedupes_on_normalized_form() {
        assert_eq!(find_in_text("MMBT006 / MMBT 006"), vec!["MMBT006"]);
    }

    #[test]
    fn candidates_put_extractor_fields_first() {
        let extraction = Extraction {
            catno_candidates: vec!["MMBT 006".into()],
            raw_text: vec!["MMBT006 A".into(), "DISTRIBUTED BY XYZ 123".into()],
            ..Extraction::default()
        };
        assert_eq!(candidates(&extraction), vec!["MMBT 006", "XYZ 123"]);
    }

    #[test]
    fn variants_cover_common_spellings() {
        assert_eq!(variants("MMBT006"), vec!["MMBT006", "MMBT 006", "MMBT-006"]);
        assert_eq!(
            variants("MMBT 006"),
            vec!["MMBT 006", "MMBT006", "MMBT-006"]
        );
        assert_eq!(variants("12345"), vec!["12345"]);
        assert_eq!(variants("001-A"), vec!["001-A", "001A"]);
    }
}
