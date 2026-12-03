//! Headless CLI for the Yomu engine.
//!
//! It exists so the source behaviour can be tested and gated without an
//! Android device: `rust-anything spec check` runs these commands.

use anyhow::{anyhow, Context, Result};
use clap::{Parser, Subcommand};
use serde::Serialize;
use yomu_core::model::{Chapter, Manga};
use yomu_core::nhentai::{parse_details, parse_list, parse_pages, parse_related};
use yomu_core::{merge_unique, NhentaiXxx, Source};

const HOME_FIXTURE: &str = include_str!("../../core/tests/fixtures/home.html");
const GALLERY_FIXTURE: &str = include_str!("../../core/tests/fixtures/gallery.html");

#[derive(Parser, Debug)]
#[command(
    name = "yomu",
    version,
    about = "Yomu engine CLI: sources, details, pages, related"
)]
struct Cli {
    /// Source id. Only nhentai.xxx ships today.
    #[arg(long, global = true, default_value = "nhentai.xxx")]
    source: String,

    /// Read embedded fixture instead of the network: `home`, `gallery`, or a file path.
    #[arg(long, global = true)]
    fixture: Option<String>,

    /// Print machine-readable JSON.
    #[arg(long, global = true)]
    json: bool,

    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand, Debug)]
enum Command {
    /// Popular page.
    Popular {
        #[arg(long, default_value_t = 1)]
        page: u32,
    },
    /// Text search.
    Search {
        query: String,
        #[arg(long, default_value_t = 1)]
        page: u32,
    },
    /// Gallery details.
    Details { url: Option<String> },
    /// Chapters for a gallery (nhentai.xxx has one).
    Chapters { url: Option<String> },
    /// Page list for a gallery.
    Pages { url: Option<String> },
    /// Site recommendations plus tag fill.
    Related {
        url: Option<String>,
        /// Skip tag fill; only the site's "More Like This" block.
        #[arg(long)]
        site_only: bool,
    },
    /// List compiled sources.
    Sources,
}

fn fixture_html(name: &str) -> Result<String> {
    match name {
        "home" => Ok(HOME_FIXTURE.to_string()),
        "gallery" => Ok(GALLERY_FIXTURE.to_string()),
        path => std::fs::read_to_string(path).with_context(|| format!("reading fixture {path}")),
    }
}

fn print_json<T: Serialize + ?Sized>(value: &T) -> Result<()> {
    println!("{}", serde_json::to_string_pretty(value)?);
    Ok(())
}

fn print_list(list: &[Manga], json: bool) -> Result<()> {
    if json {
        return print_json(&list);
    }
    for manga in list {
        println!("{}\t{}", manga.id, manga.title);
    }
    Ok(())
}

fn parse_gallery_url(url: &str) -> Result<String> {
    if url.starts_with('/') {
        Ok(format!("https://nhentai.xxx{url}"))
    } else if url.starts_with("https://") || url.starts_with("http://") {
        Ok(url.to_string())
    } else {
        Err(anyhow!("expected a gallery URL, got {url}"))
    }
}

async fn run() -> Result<()> {
    let cli = Cli::parse();

    if cli.source != "nhentai.xxx" {
        return Err(anyhow!("unknown source {} (try: nhentai.xxx)", cli.source));
    }

    if let Some(name) = cli.fixture.as_deref() {
        let html = fixture_html(name)?;
        match cli.command {
            Command::Popular { .. } | Command::Search { .. } => {
                print_list(&parse_list(&html), cli.json)?;
            }
            Command::Details { .. } => {
                let manga = parse_details(&html)?;
                if cli.json {
                    print_json(&manga)?;
                } else {
                    println!("{}\t{}\t{}", manga.id, manga.title, manga.tags.join(", "));
                }
            }
            Command::Chapters { .. } => {
                let manga = parse_details(&html)?;
                let chapters = vec![Chapter {
                    id: manga.id.clone(),
                    url: manga.url.clone(),
                    title: "Gallery".to_string(),
                    number: 1.0,
                }];
                if cli.json {
                    print_json(&chapters)?;
                } else {
                    for chapter in &chapters {
                        println!("{}\t{}", chapter.id, chapter.title);
                    }
                }
            }
            Command::Pages { .. } => {
                let pages = parse_pages(&html)?;
                if cli.json {
                    print_json(&pages)?;
                } else {
                    for page in &pages {
                        println!("{}\t{}", page.index, page.image_url);
                    }
                }
            }
            Command::Related { .. } => {
                let related = parse_related(&html);
                let related = merge_unique(related, vec![], 20, "");
                print_list(&related, cli.json)?;
            }
            Command::Sources => {
                if cli.json {
                    print_json(&vec![serde_json::json!({
                        "id": "nhentai.xxx",
                        "name": "NHentai.xxx",
                    })])?;
                } else {
                    println!("nhentai.xxx\tNHentai.xxx");
                }
            }
        }
        return Ok(());
    }

    let source = NhentaiXxx::new()?;
    match cli.command {
        Command::Popular { page } => print_list(&source.popular(page).await?, cli.json)?,
        Command::Search { query, page } => {
            print_list(&source.search(&query, page).await?, cli.json)?
        }
        Command::Details { url } => {
            let url = url.ok_or_else(|| anyhow!("details needs a URL without --fixture"))?;
            let manga = source.details(&url).await?;
            if cli.json {
                print_json(&manga)?;
            } else {
                println!("{}\t{}\t{}", manga.id, manga.title, manga.tags.join(", "));
            }
        }
        Command::Chapters { url } => {
            let url = url.ok_or_else(|| anyhow!("chapters needs a URL without --fixture"))?;
            let manga = source.details(&url).await?;
            let chapters = source.chapters(&manga).await?;
            if cli.json {
                print_json(&chapters)?;
            } else {
                for chapter in &chapters {
                    println!("{}\t{}", chapter.id, chapter.title);
                }
            }
        }
        Command::Pages { url } => {
            let url = url.ok_or_else(|| anyhow!("pages needs a URL without --fixture"))?;
            let url = parse_gallery_url(&url)?;
            let manga = source.details(&url).await?;
            let chapter = source
                .chapters(&manga)
                .await?
                .into_iter()
                .next()
                .ok_or_else(|| anyhow!("no chapter"))?;
            let pages = source.pages(&chapter).await?;
            if cli.json {
                print_json(&pages)?;
            } else {
                for page in &pages {
                    println!("{}\t{}", page.index, page.image_url);
                }
            }
        }
        Command::Related { url, site_only } => {
            let url = url.ok_or_else(|| anyhow!("related needs a URL without --fixture"))?;
            let manga = source.details(&url).await?;
            let related = if site_only {
                source.related_site(&manga).await?
            } else {
                source.related(&manga).await?
            };
            let related = merge_unique(related, vec![], 20, &manga.url);
            print_list(&related, cli.json)?;
        }
        Command::Sources => {
            let rows = vec![serde_json::json!({ "id": source.id(), "name": source.name() })];
            if cli.json {
                print_json(&rows)?;
            } else {
                println!("{}\t{}", source.id(), source.name());
            }
        }
    }

    Ok(())
}

#[tokio::main]
async fn main() {
    if let Err(error) = run().await {
        eprintln!("yomu: {error:#}");
        std::process::exit(1);
    }
}
