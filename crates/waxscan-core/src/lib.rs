//! waxscan-core: from a photo of a record to a ranked list of Discogs releases.
//!
//! The pipeline is deliberately "extract candidates, search, let the user
//! confirm" rather than "OCR and trust it":
//!
//! 1. [`barcode`] tries to decode an EAN/UPC from the photo (fast path).
//! 2. An [`Extractor`] reads the text printed on the label or sleeve.
//! 3. [`catno`] turns that text into catalogue number candidates and
//!    spelling variants.
//! 4. [`discogs`] searches the Discogs database.
//! 5. [`rank`] scores every release against what was read.

pub mod barcode;
pub mod catno;
pub mod discogs;
pub mod error;
pub mod extract;
mod heic;
pub mod photo;
pub mod pipeline;
pub mod rank;

pub use discogs::{DiscogsClient, Identity, SearchQuery, SearchResult, UNCATEGORIZED_FOLDER};
pub use error::{Error, Result};
pub use extract::{AnthropicExtractor, Extraction, Extractor};
pub use photo::Photo;
pub use pipeline::{ScanOptions, ScanReport, Scanner, find_releases};
pub use rank::{Candidate, MatchedBy, rank};
