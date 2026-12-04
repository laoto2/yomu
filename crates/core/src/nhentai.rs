//! nhentai.xxx source: HTML listings, gallery details, page JSON and the
//! "More Like This" block. No API key, no account.

use std::collections::HashSet;
use std::time::Duration;

use anyhow::{anyhow, Context, Result};
use async_trait::async_trait;
use regex::Regex;
use scraper::{ElementRef, Html, Selector};
use serde_json::Value;
use url::Url;

use crate::model::{Chapter, Manga, Page};
use crate::related::merge_unique;
use crate::source::Source;

pub const SOURCE_ID: &str = "nhentai.xxx";
pub const BASE_URL: &str = "https://nhentai.xxx";

const USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/124.0 Safari/537.36";

fn sel(css: &str) -> Selector {
    Selector::parse(css).expect("static CSS selector")
}

fn absolute(href: &str) -> Option<String> {
    if href.starts_with("http://") || href.starts_with("https://") {
        return Some(href.to_string());
    }
    if href.starts_with("data:") || href.is_empty() {
        return None;
    }
    Url::parse(BASE_URL)
        .ok()?
        .join(href)
        .ok()
        .map(|u| u.to_string())
}

fn gallery_id(url: &str) -> Option<String> {
    let parsed = Url::parse(url).ok()?;
    let mut segments = parsed.path_segments()?.filter(|s| !s.is_empty());
    while let Some(part) = segments.next() {
        if part == "g" {
            return segments.next().map(str::to_string);
        }
    }
    None
}

fn manga_from_item(item: &ElementRef<'_>) -> Option<Manga> {
    let anchor = item.select(&sel("a[href]")).next()?;
    let href = anchor.value().attr("href")?;
    if !href.contains("/g/") {
        return None;
    }
    let url = absolute(href)?;
    let id = gallery_id(&url)?;

    let title = item
        .select(&sel(".caption"))
        .next()
        .map(|e| e.text().collect::<String>().trim().to_string())
        .filter(|t| !t.is_empty())
        .or_else(|| {
            anchor
                .value()
                .attr("title")
                .map(str::trim)
                .filter(|t| !t.is_empty())
                .map(str::to_string)
        })?;

    let cover = item
        .select(&sel("img"))
        .next()
        .and_then(|img| {
            img.value()
                .attr("data-src")
                .or_else(|| img.value().attr("src"))
        })
        .and_then(absolute);

    let mut manga = Manga::new(SOURCE_ID, id, url, title);
    manga.cover = cover;
    Some(manga)
}

fn push_unique(out: &mut Vec<Manga>, seen: &mut HashSet<String>, manga: Manga) {
    if seen.insert(manga.url.clone()) {
        out.push(manga);
    }
}

fn collect_items<'a>(items: impl Iterator<Item = ElementRef<'a>>) -> Vec<Manga> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for item in items {
        if let Some(manga) = manga_from_item(&item) {
            push_unique(&mut out, &mut seen, manga);
        }
    }
    out
}

/// Popular / search / tag listing.
pub fn parse_list(html: &str) -> Vec<Manga> {
    let doc = Html::parse_document(html);
    collect_items(doc.select(&sel(".galleries_box .gallery_item, .fav_item")))
}

/// One homepage section. The homepage carries two boxes: "Popular Now" and
/// "New Uploads"; heading text identifies them, index is the fallback when the
/// site changes wording.
fn parse_home_box(html: &str, heading: &str, fallback: usize) -> Vec<Manga> {
    let doc = Html::parse_document(html);
    let boxes: Vec<_> = doc.select(&sel("div.content_box")).collect();
    let chosen = boxes
        .iter()
        .find(|block| {
            block
                .select(&sel("h2"))
                .next()
                .map(|h| {
                    h.text()
                        .collect::<String>()
                        .to_ascii_lowercase()
                        .contains(heading)
                })
                .unwrap_or(false)
        })
        .or_else(|| boxes.get(fallback));
    match chosen {
        Some(block) => collect_items(block.select(&sel(".galleries_box .gallery_item, .fav_item"))),
        None => Vec::new(),
    }
}

/// "Popular Now" box from the homepage.
pub fn parse_popular(html: &str) -> Vec<Manga> {
    parse_home_box(html, "popular", 0)
}

/// "New Uploads" box from the homepage.
pub fn parse_latest(html: &str) -> Vec<Manga> {
    parse_home_box(html, "new upload", 1)
}

/// Gallery detail page: title, cover, tags, artist/group.
pub fn parse_details(html: &str) -> Result<Manga> {
    let doc = Html::parse_document(html);
    let info = doc
        .select(&sel(".gallery_top .info"))
        .next()
        .ok_or_else(|| anyhow!("gallery detail block not found"))?;

    let title = info
        .select(&sel("h1"))
        .next()
        .map(|e| e.text().collect::<String>().trim().to_string())
        .filter(|t| !t.is_empty())
        .ok_or_else(|| anyhow!("gallery title not found"))?;

    let id = doc
        .select(&sel("input#gallery_id"))
        .next()
        .and_then(|e| e.value().attr("value"))
        .map(str::to_string)
        .or_else(|| {
            info.select(&sel(".gallery_id"))
                .next()
                .map(|e| e.text().collect::<String>().trim().to_string())
        })
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow!("gallery id not found"))?;

    let cover = doc
        .select(&sel(".gallery_top .cover img"))
        .next()
        .and_then(|img| {
            img.value()
                .attr("data-src")
                .or_else(|| img.value().attr("src"))
        })
        .and_then(absolute);

    let mut tags: Vec<String> = Vec::new();
    let mut artists: Option<String> = None;
    let mut groups: Option<String> = None;
    for row in info.select(&sel("li.tags")) {
        let label = row
            .select(&sel(".text"))
            .next()
            .map(|e| e.text().collect::<String>().trim().to_string())
            .unwrap_or_default();
        let names: Vec<String> = row
            .select(&sel("a.tag_btn .tag_name"))
            .map(|e| e.text().collect::<String>().trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        match label.as_str() {
            "Tags" => tags.extend(names),
            "Artists" => artists = names.into_iter().next(),
            "Groups" => groups = names.into_iter().next(),
            _ => {}
        }
    }
    tags.dedup();

    let author = artists.or(groups);

    let mut manga = Manga::new(SOURCE_ID, &id, format!("{BASE_URL}/g/{id}/"), title);
    manga.cover = cover;
    manga.author = author;
    manga.tags = tags;
    Ok(manga)
}

/// "More Like This" block on a gallery page.
pub fn parse_related(html: &str) -> Vec<Manga> {
    let doc = Html::parse_document(html);
    let mut out = Vec::new();
    let mut seen = HashSet::new();

    let related =
        sel(".content_box.related .galleries_box .gallery_item, .content_box.related .fav_item");
    for item in doc.select(&related) {
        if let Some(manga) = manga_from_item(&item) {
            push_unique(&mut out, &mut seen, manga);
        }
    }

    if out.is_empty() {
        for item in doc.select(&sel(".content_box.related .gallery_item")) {
            if let Some(manga) = manga_from_item(&item) {
                push_unique(&mut out, &mut seen, manga);
            }
        }
    }

    out
}

fn ext_for(code: &str) -> &'static str {
    match code {
        "p" => "png",
        "b" => "bmp",
        "g" => "gif",
        "w" => "webp",
        _ => "jpg",
    }
}

fn input_value(doc: &Html, id: &str) -> Option<String> {
    doc.select(&sel(&format!("input#{id}")))
        .next()
        .and_then(|e| e.value().attr("value"))
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

/// Page list from the `g_th` JSON embedded in the gallery HTML.
pub fn parse_pages(html: &str) -> Result<Vec<Page>> {
    let doc = Html::parse_document(html);

    let server = input_value(&doc, "load_server").ok_or_else(|| anyhow!("load_server missing"))?;
    let dir = input_value(&doc, "load_dir").ok_or_else(|| anyhow!("load_dir missing"))?;
    let load_id = input_value(&doc, "load_id").ok_or_else(|| anyhow!("load_id missing"))?;
    let gallery = input_value(&doc, "gallery_id").ok_or_else(|| anyhow!("gallery_id missing"))?;

    let re =
        Regex::new(r#"(?s)var\s+g_th\s*=\s*\$\.parseJSON\('(\{.*?\})'\);"#).expect("static regex");
    let captured = re
        .captures(html)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str())
        .ok_or_else(|| anyhow!("g_th page JSON not found"))?;

    let json: Value = serde_json::from_str(captured).context("g_th JSON is invalid")?;
    let fl = json
        .get("fl")
        .and_then(Value::as_object)
        .ok_or_else(|| anyhow!("g_th JSON has no fl map"))?;

    let host = if server.is_empty() {
        "i.nhentaimg.com".to_string()
    } else {
        format!("i{server}.nhentaimg.com")
    };

    let mut entries: Vec<(u32, &'static str)> = fl
        .iter()
        .filter_map(|(key, value)| {
            let index = key.parse::<u32>().ok()?;
            let code = value.as_str()?.split(',').next()?;
            Some((index, ext_for(code)))
        })
        .collect();
    entries.sort_by_key(|(index, _)| *index);

    if entries.is_empty() {
        return Err(anyhow!("g_th fl map is empty"));
    }

    Ok(entries
        .into_iter()
        .map(|(index, ext)| Page {
            index,
            url: format!("{BASE_URL}/g/{gallery}/{index}/"),
            image_url: format!("https://{host}/{dir}/{load_id}/{index}.{ext}"),
        })
        .collect())
}

fn is_meta_tag(tag: &str) -> bool {
    matches!(
        tag,
        "english"
            | "japanese"
            | "chinese"
            | "translated"
            | "speechless"
            | "doujinshi"
            | "manga"
            | "artist cg"
            | "game cg"
            | "image set"
            | "cosplay"
            | "western"
            | "non-h"
            | "anthology"
    )
}

pub fn tag_slug(tag: &str) -> String {
    let mut out = String::with_capacity(tag.len());
    let mut dash = false;
    for ch in tag.trim().to_lowercase().chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch);
            dash = false;
        } else if !dash && !out.is_empty() {
            out.push('-');
            dash = true;
        }
    }
    out.trim_end_matches('-').to_string()
}

pub struct NhentaiXxx {
    client: reqwest::Client,
    base: String,
}

impl NhentaiXxx {
    pub fn new() -> Result<Self> {
        Self::with_base(BASE_URL)
    }

    pub fn with_base(base: impl Into<String>) -> Result<Self> {
        let client = reqwest::Client::builder()
            .user_agent(USER_AGENT)
            .timeout(Duration::from_secs(30))
            .build()
            .context("building HTTP client")?;
        Ok(Self {
            client,
            base: base.into().trim_end_matches('/').to_string(),
        })
    }

    async fn get(&self, url: &str) -> Result<String> {
        let response = self
            .client
            .get(url)
            .header("Accept", "text/html,application/xhtml+xml")
            .send()
            .await
            .with_context(|| format!("GET {url}"))?
            .error_for_status()
            .with_context(|| format!("GET {url}"))?;
        response.text().await.context("reading response body")
    }

    /// Same as [`get`](Self::get) but also reports where redirects landed.
    async fn get_with_final_url(&self, url: &str) -> Result<(String, String)> {
        let response = self
            .client
            .get(url)
            .header("Accept", "text/html,application/xhtml+xml")
            .send()
            .await
            .with_context(|| format!("GET {url}"))?
            .error_for_status()
            .with_context(|| format!("GET {url}"))?;
        let final_url = response.url().to_string();
        let body = response.text().await.context("reading response body")?;
        Ok((final_url, body))
    }

    fn gallery_url(&self, id: &str) -> String {
        format!("{}/g/{id}/", self.base)
    }

    fn tag_url(&self, tag: &str, page: u32) -> String {
        format!("{}/tag/{}/?page={page}", self.base, tag_slug(tag))
    }

    /// Only the site's "More Like This" block; no tag fill.
    pub async fn related_site(&self, manga: &Manga) -> Result<Vec<Manga>> {
        let html = self.get(&self.gallery_url(&manga.id)).await?;
        Ok(parse_related(&html))
    }
}

#[async_trait]
impl Source for NhentaiXxx {
    fn id(&self) -> &'static str {
        SOURCE_ID
    }

    fn name(&self) -> &'static str {
        "NHentai.xxx"
    }

    async fn popular(&self, page: u32) -> Result<Vec<Manga>> {
        let url = if page <= 1 {
            format!("{}/", self.base)
        } else {
            format!("{}/?page={page}", self.base)
        };
        // The homepage only carries five "Popular Now" entries. The full box
        // list keeps the feed dense; those five stay first.
        Ok(parse_list(&self.get(&url).await?))
    }

    async fn latest(&self, page: u32) -> Result<Vec<Manga>> {
        let url = if page <= 1 {
            format!("{}/", self.base)
        } else {
            format!("{}/?page={page}", self.base)
        };
        Ok(parse_latest(&self.get(&url).await?))
    }

    async fn random(&self) -> Result<Manga> {
        let url = format!("{}/random/", self.base);
        let (final_url, html) = self.get_with_final_url(&url).await?;
        let id = gallery_id(&final_url)
            .ok_or_else(|| anyhow!("random did not land on a gallery: {final_url}"))?;
        let mut manga = parse_details(&html)?;
        manga.id = id.clone();
        manga.url = self.gallery_url(&id);
        Ok(manga)
    }

    async fn search(&self, query: &str, page: u32) -> Result<Vec<Manga>> {
        let mut url = Url::parse(&format!("{}/search/", self.base))?;
        {
            let mut pairs = url.query_pairs_mut();
            pairs.append_pair("key", query);
            if page > 1 {
                pairs.append_pair("page", &page.to_string());
            }
        }
        Ok(parse_list(&self.get(url.as_str()).await?))
    }

    async fn details(&self, url: &str) -> Result<Manga> {
        let absolute = absolute(url).ok_or_else(|| anyhow!("invalid manga URL: {url}"))?;
        let mut manga = parse_details(&self.get(&absolute).await?)?;
        manga.url = self.gallery_url(&manga.id);
        Ok(manga)
    }

    async fn chapters(&self, manga: &Manga) -> Result<Vec<Chapter>> {
        Ok(vec![Chapter {
            id: manga.id.clone(),
            url: self.gallery_url(&manga.id),
            title: "Gallery".to_string(),
            number: 1.0,
        }])
    }

    async fn pages(&self, chapter: &Chapter) -> Result<Vec<Page>> {
        parse_pages(&self.get(&chapter.url).await?)
    }

    async fn related(&self, manga: &Manga) -> Result<Vec<Manga>> {
        let site = self.related_site(manga).await?;

        let mut fill = Vec::new();
        for tag in manga.tags.iter().filter(|tag| !is_meta_tag(tag)).take(2) {
            let page = fastrand::u32(1..=3);
            let url = self.tag_url(tag, page);
            if let Ok(html) = self.get(&url).await {
                fill.extend(parse_list(&html));
            }
        }

        Ok(merge_unique(site, fill, 20, &manga.url))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tag_slug_is_url_safe() {
        assert_eq!(tag_slug("Big Breasts"), "big-breasts");
        assert_eq!(tag_slug("ffm threesome"), "ffm-threesome");
        assert_eq!(tag_slug("  sole   male  "), "sole-male");
    }

    #[test]
    fn parses_item_urls_and_ids() {
        let html = r#"<div class="galleries_box"><div class="gallery_item">
            <a href="/g/718181/" title="Title"><img data-src="https://i5.nhentaimg.com/018/x/thumb.jpg"></a>
            <div class="caption">Title</div>
        </div></div>"#;
        let list = parse_list(html);
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].id, "718181");
        assert_eq!(list[0].url, "https://nhentai.xxx/g/718181/");
    }

    #[test]
    fn splits_home_sections() {
        let html = include_str!("../tests/fixtures/home.html");
        let popular = parse_popular(html);
        let latest = parse_latest(html);
        assert_eq!(popular.len(), 5);
        assert_eq!(latest.len(), 25);
        assert!(popular.iter().all(|m| latest.iter().all(|l| l.id != m.id)));
        assert_eq!(popular[0].id, "718181");
        assert_eq!(latest[0].id, "718848");
    }
}
