# waxscan

Scan a vinyl label or sleeve, find the catalogue number, match it on Discogs.

Filling a Discogs collection by hand is slow. waxscan takes a photo of the
centre label or the sleeve, reads what is printed on it, and returns a short
ranked list of Discogs releases to confirm. It never trusts a single read: the
pipeline is *extract candidates → search → confirm*.

## Status

First milestone: the pipeline as a library plus a CLI, to measure the hit rate
on real records before building the web app.

The test suite runs against mocked Discogs and Anthropic APIs. Nothing here
has been run against the live services yet: the first thing to do is scan a
few dozen records and see what misses.

## Install

```sh
cargo install --path crates/waxscan-cli
```

Rust 1.85 or later.

### HEIC photos (iPhone)

iPhones shoot HEIC by default. Reading it needs
[libheif](https://github.com/strukturag/libheif) 1.17 or later and the `heic`
feature:

```sh
brew install libheif            # Debian/Ubuntu: apt install libheif-dev libheif-plugin-libde265
cargo install --path crates/waxscan-cli --features heic
```

Without the feature the build stays pure Rust, and a HEIC photo is rejected
with a message pointing here.

## Configure

| Variable            | What it is                                                                                |
| ------------------- | ----------------------------------------------------------------------------------------- |
| `DISCOGS_TOKEN`     | Personal access token from [discogs.com/settings/developers](https://www.discogs.com/settings/developers) |
| `ANTHROPIC_API_KEY` | Key for the vision model that reads the photos (`scan` only)                              |
| `WAXSCAN_MODEL`     | Optional. Vision model id, `claude-haiku-5-5` by default                                  |

## Use

Scan records, one photo each:

```sh
waxscan scan label-1.jpg label-2.jpg label-3.jpg
```

```
label-1.jpg
  read: catno ABC012 · label Example Records · artist Some Artist · title Some Title
  #  score  via    catno    release                    label            year  url
  1  98%    catno  ABC 012  Some Artist - Some Title   Example Records  2024  https://www.discogs.com/release/1
  2  59%    catno  ABC 012  Someone Else - Other Title Other Label      2011  https://www.discogs.com/release/2
```

Several photos of the same record (label, sleeve back, spine):

```sh
waxscan scan --together label.jpg sleeve-back.jpg
```

Search without a photo, to test the Discogs side or to type a catalogue number
the camera cannot read:

```sh
waxscan search --catno "MMBT 006"
waxscan search --artist "Model 500" --title "Night Drive"
waxscan search --barcode 5901234123457
```

Add the release you picked to your collection:

```sh
waxscan add 249504
```

`scan` and `search` take `--json` for machine-readable output, `--limit N`,
and `--any-format` to search beyond vinyl. `scan --no-barcode` skips barcode
detection. In a batch, a photo that fails does not stop the others; the exit
code is non-zero if any failed.

## How a scan works

1. **Barcode.** If the photo shows an EAN or UPC, it is decoded locally and
   searched on Discogs. A hit skips the next step entirely: no model call.
2. **Text extraction.** The photo goes to a vision model, which returns the
   likely catalogue numbers, label, artist, title, and every other legible
   line.
3. **Catalogue number candidates.** The model's candidates come first, then
   anything in the raw text that looks like one (`MMBT006`, `TRESOR-11`,
   `R&S 9301B`), minus the usual impostors (`33 RPM`, `LC 12345`, years).
4. **Discogs search.** Each candidate is tried in its common spellings
   (`MMBT006`, `MMBT 006`, `MMBT-006`), because Discogs stores the catalogue
   number as submitted. With no catalogue number hit, the search falls back
   to artist and title.
5. **Ranking.** Each release is scored on catalogue number, artist and title,
   and label agreement. Evidence that could not be read does not count
   against a release.

## Layout

```
crates/
  waxscan-core/   pipeline library
    photo.rs      image loading, EXIF orientation, JPEG re-encoding
    heic.rs       HEIC decoding (libheif, `heic` feature)
    barcode.rs    EAN/UPC decoding (rxing)
    extract/      Extractor trait + Anthropic vision implementation
    catno.rs      candidate detection, normalisation, spelling variants
    discogs.rs    search, identity, add to collection, 429 backoff
    rank.rs       scoring
    pipeline.rs   Scanner and find_releases
  waxscan-cli/    the `waxscan` binary
```

Text extraction sits behind the `Extractor` trait, so a local OCR engine can
replace or back up the vision model without touching the rest.

## Known limits

- Run-out / matrix etchings are not read. They identify the exact pressing,
  but photograph badly; pick the pressing from the candidate list instead.
- `add` does not check whether the release is already in the collection.
  Discogs stores duplicates.
- Discogs allows 60 authenticated requests per minute. The client backs off
  on 429, so a large batch slows down rather than fails.

## Next

- Web app: axum server and a camera capture page reusing `waxscan-core`.
- Batch review queue: confirmed, ambiguous, not found.
- Local OCR extractor.

## Develop

```sh
cargo test --workspace
cargo test --workspace --features waxscan-core/heic   # needs libheif
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all
```
