mod output;

use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::{Context, Result, bail};
use clap::{Args, Parser, Subcommand};
use serde::Serialize;
use waxscan_core::{
    AnthropicExtractor, Candidate, DiscogsClient, Extraction, MatchedBy, Photo, ScanOptions,
    ScanReport, Scanner, SearchQuery, UNCATEGORIZED_FOLDER, find_releases, rank,
};

/// Scan a vinyl label or sleeve and find the release on Discogs.
#[derive(Parser)]
#[command(name = "waxscan", version)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Read photos of records and list the matching Discogs releases.
    Scan(ScanArgs),
    /// Search Discogs from text you type, without any photo.
    Search(SearchArgs),
    /// Add a release to your Discogs collection.
    Add(AddArgs),
}

#[derive(Args)]
struct DiscogsArgs {
    /// Discogs personal access token (discogs.com/settings/developers).
    #[arg(long, env = "DISCOGS_TOKEN", hide_env_values = true)]
    discogs_token: String,

    /// Discogs API base URL (a caching proxy, a mock).
    #[arg(long, env = "WAXSCAN_DISCOGS_URL", hide = true)]
    discogs_url: Option<String>,
}

impl DiscogsArgs {
    fn client(self) -> Result<DiscogsClient> {
        let client = DiscogsClient::new(self.discogs_token)?;
        Ok(match self.discogs_url {
            Some(url) => client.with_base_url(url),
            None => client,
        })
    }
}

#[derive(Args)]
struct MatchArgs {
    /// Maximum number of releases to list per record.
    #[arg(long, default_value_t = 8)]
    limit: usize,

    /// Search every format instead of vinyl only.
    #[arg(long)]
    any_format: bool,

    /// Print JSON instead of a table.
    #[arg(long)]
    json: bool,
}

impl MatchArgs {
    fn options(&self) -> ScanOptions {
        ScanOptions {
            vinyl_only: !self.any_format,
            max_results: self.limit,
            ..ScanOptions::default()
        }
    }
}

#[derive(Args)]
struct ScanArgs {
    /// Photos to scan. Each photo is a different record unless --together.
    #[arg(required = true)]
    images: Vec<PathBuf>,

    /// Treat all photos as views of one record (label, sleeve, spine).
    #[arg(long)]
    together: bool,

    /// Skip barcode detection and always read the text.
    #[arg(long)]
    no_barcode: bool,

    /// Anthropic API key used to read the photos.
    #[arg(long, env = "ANTHROPIC_API_KEY", hide_env_values = true)]
    anthropic_api_key: String,

    /// Vision model that reads the photos.
    #[arg(long, env = "WAXSCAN_MODEL", default_value = AnthropicExtractor::DEFAULT_MODEL)]
    model: String,

    /// Anthropic API base URL (a gateway, a mock).
    #[arg(long, env = "WAXSCAN_ANTHROPIC_URL", hide = true)]
    anthropic_url: Option<String>,

    #[command(flatten)]
    discogs: DiscogsArgs,

    #[command(flatten)]
    matching: MatchArgs,
}

#[derive(Args)]
struct SearchArgs {
    /// Catalogue number; repeat to try several.
    #[arg(long)]
    catno: Vec<String>,

    #[arg(long)]
    artist: Option<String>,

    /// Release title.
    #[arg(long)]
    title: Option<String>,

    #[arg(long)]
    label: Option<String>,

    /// EAN or UPC; when given, the other criteria only affect ranking.
    #[arg(long)]
    barcode: Option<String>,

    #[command(flatten)]
    discogs: DiscogsArgs,

    #[command(flatten)]
    matching: MatchArgs,
}

#[derive(Args)]
struct AddArgs {
    /// Discogs release id (the number in the release URL).
    release_id: u64,

    /// Collection folder id. 1 is "Uncategorized".
    #[arg(long, default_value_t = UNCATEGORIZED_FOLDER)]
    folder: u64,

    #[command(flatten)]
    discogs: DiscogsArgs,
}

/// Outcome for one record, as printed by `scan --json`.
#[derive(Serialize)]
struct ScanOutcome {
    images: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    report: Option<ScanReport>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

#[derive(Serialize)]
struct SearchOutcome {
    catnos: Vec<String>,
    candidates: Vec<Candidate>,
}

#[tokio::main]
async fn main() -> ExitCode {
    let cli = Cli::parse();
    let result = match cli.command {
        Command::Scan(args) => scan(args).await,
        Command::Search(args) => search(args).await.map(|()| true),
        Command::Add(args) => add(args).await.map(|()| true),
    };
    match result {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(error) => {
            eprintln!("error: {error:#}");
            ExitCode::FAILURE
        }
    }
}

/// Returns `false` when at least one record could not be processed.
async fn scan(args: ScanArgs) -> Result<bool> {
    let mut extractor = AnthropicExtractor::new(args.anthropic_api_key).with_model(args.model);
    if let Some(url) = args.anthropic_url {
        extractor = extractor.with_base_url(url);
    }
    let discogs = args.discogs.client()?;
    let options = ScanOptions {
        use_barcode: !args.no_barcode,
        ..args.matching.options()
    };
    let scanner = Scanner::new(Box::new(extractor), discogs).with_options(options);

    let records: Vec<Vec<PathBuf>> = if args.together {
        vec![args.images]
    } else {
        args.images.into_iter().map(|image| vec![image]).collect()
    };

    let mut outcomes = Vec::with_capacity(records.len());
    for paths in records {
        let images: Vec<String> = paths.iter().map(|p| p.display().to_string()).collect();
        let outcome = match scan_record(&scanner, &paths).await {
            Ok(report) => ScanOutcome {
                images,
                report: Some(report),
                error: None,
            },
            Err(error) => ScanOutcome {
                images,
                report: None,
                error: Some(format!("{error:#}")),
            },
        };
        // In a batch, show each record as soon as it is done.
        if !args.matching.json {
            output::print_scan(
                &outcome.images,
                outcome.report.as_ref(),
                outcome.error.as_deref(),
            );
        }
        outcomes.push(outcome);
    }

    if args.matching.json {
        println!("{}", serde_json::to_string_pretty(&outcomes)?);
    }
    Ok(outcomes.iter().all(|outcome| outcome.error.is_none()))
}

async fn scan_record(scanner: &Scanner, paths: &[PathBuf]) -> Result<ScanReport> {
    let photos = paths
        .iter()
        .map(|path| Photo::open(path).with_context(|| format!("opening {}", path.display())))
        .collect::<Result<Vec<_>>>()?;
    Ok(scanner.scan(&photos).await?)
}

async fn search(args: SearchArgs) -> Result<()> {
    let extraction = Extraction {
        catno_candidates: args.catno,
        label: args.label,
        artist: args.artist,
        title: args.title,
        raw_text: Vec::new(),
    }
    .cleaned();
    let barcode = args.barcode.filter(|b| !b.trim().is_empty());
    if extraction.is_empty() && barcode.is_none() {
        bail!("give at least one of --catno, --artist, --title, --label, --barcode");
    }

    let discogs = args.discogs.client()?;
    let options = args.matching.options();

    let outcome = if let Some(barcode) = barcode {
        let format = options.vinyl_only.then_some("Vinyl");
        let query = SearchQuery::barcode(barcode.trim()).with_format(format);
        let found = discogs
            .search(&query)
            .await?
            .into_iter()
            .map(|release| (release, MatchedBy::Barcode))
            .collect();
        let catnos = extraction.catno_candidates.clone();
        SearchOutcome {
            candidates: rank(found, &extraction, &catnos, options.max_results),
            catnos,
        }
    } else {
        let (catnos, candidates) = find_releases(&discogs, &extraction, &options).await?;
        SearchOutcome { catnos, candidates }
    };

    if args.matching.json {
        println!("{}", serde_json::to_string_pretty(&outcome)?);
    } else {
        output::print_candidates(&outcome.candidates);
    }
    Ok(())
}

async fn add(args: AddArgs) -> Result<()> {
    let discogs = args.discogs.client()?;
    let me = discogs
        .identity()
        .await
        .context("checking which account the token belongs to")?;
    let instance = discogs
        .add_to_collection(&me.username, args.folder, args.release_id)
        .await
        .with_context(|| format!("adding release {} to the collection", args.release_id))?;
    println!(
        "Added release {} to {}'s collection (folder {}, instance {instance}).",
        args.release_id, me.username, args.folder
    );
    Ok(())
}
