//! Human-readable output.

use waxscan_core::{Candidate, MatchedBy, ScanReport};

const TITLE_WIDTH: usize = 44;
const LABEL_WIDTH: usize = 24;

pub fn print_scan(images: &[String], report: Option<&ScanReport>, error: Option<&str>) {
    println!("{}", images.join(" + "));
    if let Some(error) = error {
        println!("  error: {error}");
    }
    if let Some(report) = report {
        print_evidence(report);
        print_candidates(&report.candidates);
    }
    println!();
}

/// What the scan read, so a miss can be told apart: nothing legible, or
/// legible but unknown to Discogs.
fn print_evidence(report: &ScanReport) {
    if !report.barcodes.is_empty() {
        println!("  barcode: {}", report.barcodes.join(", "));
    }
    let Some(extraction) = &report.extraction else {
        return;
    };
    let mut read = Vec::new();
    if !report.catnos.is_empty() {
        read.push(format!("catno {}", report.catnos.join(" | ")));
    }
    for (name, value) in [
        ("label", &extraction.label),
        ("artist", &extraction.artist),
        ("title", &extraction.title),
    ] {
        if let Some(value) = value {
            read.push(format!("{name} {value}"));
        }
    }
    if read.is_empty() {
        println!("  read: nothing usable");
    } else {
        println!("  read: {}", read.join(" · "));
    }
}

pub fn print_candidates(candidates: &[Candidate]) {
    if candidates.is_empty() {
        println!("  no matching release on Discogs");
        return;
    }

    let rows: Vec<[String; 8]> = candidates
        .iter()
        .enumerate()
        .map(|(index, candidate)| {
            let release = &candidate.release;
            [
                (index + 1).to_string(),
                format!("{:.0}%", candidate.score * 100.0),
                via(candidate.matched_by).to_string(),
                release.catno.clone().unwrap_or_default(),
                truncate(&release.title, TITLE_WIDTH),
                truncate(&release.label.join(", "), LABEL_WIDTH),
                release.year.clone().unwrap_or_default(),
                release.url(),
            ]
        })
        .collect();

    let header = [
        "#", "score", "via", "catno", "release", "label", "year", "url",
    ];
    let widths: Vec<usize> = (0..header.len())
        .map(|column| {
            rows.iter()
                .map(|row| row[column].chars().count())
                .chain([header[column].len()])
                .max()
                .unwrap_or(0)
        })
        .collect();

    print_row(&header.map(str::to_string), &widths);
    for row in &rows {
        print_row(row, &widths);
    }
}

fn print_row(cells: &[String; 8], widths: &[usize]) {
    let mut line = String::from(" ");
    for (index, (cell, width)) in cells.iter().zip(widths).enumerate() {
        line.push(' ');
        line.push_str(cell);
        // No padding after the last column: it would only be trailing space.
        if index + 1 < cells.len() {
            let padding = width.saturating_sub(cell.chars().count()) + 1;
            line.extend(std::iter::repeat_n(' ', padding));
        }
    }
    println!("{line}");
}

fn via(matched_by: MatchedBy) -> &'static str {
    match matched_by {
        MatchedBy::Barcode => "barcode",
        MatchedBy::Catno => "catno",
        MatchedBy::Text => "text",
    }
}

fn truncate(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        text.to_string()
    } else {
        let mut cut: String = text.chars().take(max_chars - 1).collect();
        cut.push('…');
        cut
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truncate_counts_characters_not_bytes() {
        assert_eq!(truncate("Émile", 5), "Émile");
        assert_eq!(truncate("Éditions Musicales", 9), "Éditions…");
    }
}
