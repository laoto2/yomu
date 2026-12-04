//! Slint shell wired to the live engine.
//!
//! Fixtures paint the first frame, then the nhentai.xxx source replaces them
//! with live listings, covers, details, related titles and reader pages.
//!
//! Slint's `Image` is not `Send`, so worker threads move `RawImage` bytes and
//! the UI thread builds the `Image` inside `invoke_from_event_loop`.

mod store;

use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use slint::{Color, ComponentHandle, Image, Model, ModelRc, SharedPixelBuffer, VecModel};
use yomu_core::nhentai::{parse_details, parse_list, parse_pages, parse_related};
use yomu_core::{Manga, NhentaiXxx, Source};

use store::Store;

slint::include_modules!();

const HOME_FIXTURE: &str = include_str!("../../core/tests/fixtures/home.html");
const GALLERY_FIXTURE: &str = include_str!("../../core/tests/fixtures/gallery.html");
const BASE_URL: &str = "https://nhentai.xxx";
const USER_AGENT: &str =
    "Mozilla/5.0 (Linux; Android 12; Pixel 6) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/124.0 Mobile Safari/537.36";
const COVER_MAX: (u32, u32) = (420, 630);
const READER_MAX: (u32, u32) = (960, 1700);
const RELATED_LIMIT: usize = 10;
const CACHE_MARGIN: usize = 6;
const DEFAULT_ASPECT: f32 = 1.414;
const PAGE_GAP: f32 = 0.0;
const MIN_SLOT_HEIGHT: f32 = 1.0;
const PAGE_CONCURRENCY: usize = 8;
const PREFETCH_AHEAD: usize = 6;
const BROWSE_PAGE_SIZE: usize = 24;
const FEED_POPULAR: u32 = 0;
const FEED_LATEST: u32 = 1;
const FEED_SEARCH: u32 = 2;

/// Latest reader window, packed as `(start << 32) | end`. Page tasks that no
/// longer sit in the window drop out before spending a request.
static CURRENT_WINDOW: AtomicU64 = AtomicU64::new(0);
static PAGE_SEMAPHORE: OnceLock<tokio::sync::Semaphore> = OnceLock::new();

#[cfg(target_os = "android")]
static ANDROID_DATA_DIR: OnceLock<std::path::PathBuf> = OnceLock::new();

#[cfg(target_os = "android")]
pub(crate) fn android_data_dir() -> Option<std::path::PathBuf> {
    ANDROID_DATA_DIR.get().cloned()
}

fn page_semaphore() -> &'static tokio::sync::Semaphore {
    PAGE_SEMAPHORE.get_or_init(|| tokio::sync::Semaphore::new(PAGE_CONCURRENCY))
}

#[derive(Clone)]
struct Ctx {
    store: Arc<Mutex<Store>>,
    generation: Arc<AtomicU64>,
    inflight: Arc<Mutex<HashSet<usize>>>,
    browse_page: Arc<AtomicU32>,
    browse_loading: Arc<AtomicBool>,
    browse_gen: Arc<AtomicU64>,
    feed: Arc<AtomicU32>,
    query: Arc<Mutex<String>>,
    updating: Arc<AtomicBool>,
    clock: Arc<Mutex<(i64, usize)>>,
    current_id: Arc<Mutex<String>>,
    current_cover: Arc<Mutex<String>>,
}

struct RawImage {
    width: u32,
    height: u32,
    rgba: Vec<u8>,
}

impl RawImage {
    fn into_image(self) -> Image {
        self.to_image()
    }

    fn to_image(&self) -> Image {
        Image::from_rgba8(SharedPixelBuffer::clone_from_slice(
            &self.rgba,
            self.width,
            self.height,
        ))
    }
}

fn runtime() -> &'static tokio::runtime::Runtime {
    static RT: OnceLock<tokio::runtime::Runtime> = OnceLock::new();
    RT.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .expect("tokio runtime")
    })
}

fn http() -> &'static reqwest::Client {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    CLIENT.get_or_init(|| {
        reqwest::Client::builder()
            .user_agent(USER_AGENT)
            .timeout(Duration::from_secs(20))
            .connect_timeout(Duration::from_secs(8))
            .pool_max_idle_per_host(8)
            .tcp_nodelay(true)
            .build()
            .expect("http client")
    })
}

fn empty_image() -> Image {
    Image::from_rgba8(SharedPixelBuffer::new(1, 1))
}

fn tint_for(seed: &str) -> Color {
    const PALETTE: [(u8, u8, u8); 6] = [
        (88, 44, 62),
        (38, 74, 92),
        (54, 52, 110),
        (92, 62, 38),
        (44, 44, 52),
        (30, 88, 74),
    ];
    let mut hash: u64 = 0xcbf29ce484222325;
    for byte in seed.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    let (r, g, b) = PALETTE[(hash as usize) % PALETTE.len()];
    Color::from_rgb_u8(r, g, b)
}

fn subtitle(manga: &Manga) -> String {
    match manga.author.as_deref() {
        Some(author) => format!("#{} · {}", manga.id, author),
        None => format!("#{} · nhentai.xxx", manga.id),
    }
}

fn manga_card(manga: &Manga) -> Card {
    CardData::from_manga(manga).into_card()
}

/// Send-safe card: the `Image` is built on the UI thread, never on a worker.
struct CardData {
    id: String,
    title: String,
    subtitle: String,
    tint: Color,
    cover: Option<Arc<RawImage>>,
    badge: String,
    progress: String,
}

impl CardData {
    fn from_manga(manga: &Manga) -> Self {
        Self {
            id: manga.id.clone(),
            title: manga.title.clone(),
            subtitle: subtitle(manga),
            tint: tint_for(&manga.id),
            cover: None,
            badge: String::new(),
            progress: String::new(),
        }
    }

    fn with_cover(mut self, cover: Option<Arc<RawImage>>) -> Self {
        self.cover = cover;
        self
    }

    fn into_card(self) -> Card {
        let loaded = self.cover.is_some();
        Card {
            id: self.id.into(),
            title: self.title.into(),
            subtitle: self.subtitle.into(),
            tint: self.tint,
            cover: self
                .cover
                .map(|cover| cover.to_image())
                .unwrap_or_else(empty_image),
            badge: self.badge.into(),
            progress: self.progress.into(),
            loaded,
        }
    }
}

async fn fetch_bytes(url: &str) -> Option<Vec<u8>> {
    let response = http()
        .get(url)
        .header(reqwest::header::REFERER, "https://nhentai.xxx/")
        .send()
        .await
        .ok()?;
    if !response.status().is_success() {
        return None;
    }
    response.bytes().await.ok().map(|bytes| bytes.to_vec())
}

async fn fetch_text(url: &str) -> Option<String> {
    let response = http()
        .get(url)
        .header(reqwest::header::REFERER, "https://nhentai.xxx/")
        .send()
        .await
        .ok()?;
    if !response.status().is_success() {
        return None;
    }
    response.text().await.ok()
}

fn decode_rgba(bytes: &[u8], max: (u32, u32)) -> Option<RawImage> {
    let decoded = image::load_from_memory(bytes).ok()?;
    let rgba = decoded.thumbnail(max.0, max.1).to_rgba8();
    let (width, height) = rgba.dimensions();
    Some(RawImage {
        width,
        height,
        rgba: rgba.into_raw(),
    })
}

async fn bytes_for(url: &str) -> Option<Arc<Vec<u8>>> {
    if let Some(bytes) = cache_get(url) {
        return Some(bytes);
    }
    let bytes = Arc::new(fetch_bytes(url).await?);
    cache_put(url, bytes.clone());
    Some(bytes)
}

fn byte_cache() -> &'static Mutex<HashMap<String, Arc<Vec<u8>>>> {
    static CACHE: OnceLock<Mutex<HashMap<String, Arc<Vec<u8>>>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn cache_get(url: &str) -> Option<Arc<Vec<u8>>> {
    byte_cache()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(url)
        .cloned()
}

fn cache_put(url: &str, bytes: Arc<Vec<u8>>) {
    let mut cache = byte_cache()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    // One gallery is ~65 pages; clear rather than grow without bound when the
    // user hops between related titles.
    if cache.len() >= 160 {
        cache.clear();
    }
    cache.insert(url.to_string(), bytes);
}

fn cover_cache() -> &'static Mutex<HashMap<String, Arc<RawImage>>> {
    static CACHE: OnceLock<Mutex<HashMap<String, Arc<RawImage>>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn cover_get(url: &str) -> Option<Arc<RawImage>> {
    cover_cache()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(url)
        .cloned()
}

fn cover_put(url: &str, image: Arc<RawImage>) {
    let mut cache = cover_cache()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if cache.len() >= 120 {
        cache.clear();
    }
    cache.insert(url.to_string(), image);
}

async fn decode_blocking(bytes: Arc<Vec<u8>>, max: (u32, u32)) -> Option<RawImage> {
    tokio::task::spawn_blocking(move || decode_rgba(bytes.as_slice(), max))
        .await
        .ok()?
}

async fn load_cover_shared(url: &str) -> Option<Arc<RawImage>> {
    if let Some(image) = cover_get(url) {
        return Some(image);
    }
    let bytes = bytes_for(url).await?;
    let image = Arc::new(decode_blocking(bytes, COVER_MAX).await?);
    cover_put(url, image.clone());
    Some(image)
}

async fn load_reader_page(url: &str) -> Option<RawImage> {
    decode_blocking(bytes_for(url).await?, READER_MAX).await
}

async fn load_reader_page_retry(url: &str) -> Option<RawImage> {
    for attempt in 0..3u32 {
        if let Some(image) = load_reader_page(url).await {
            return Some(image);
        }
        if attempt < 2 {
            tokio::time::sleep(Duration::from_millis(600)).await;
        }
    }
    None
}

/// Warm the compressed-page cache in the background. The reader then only
/// pays for decode, not a round trip, when the user reaches these pages.
fn spawn_page_prefetch(urls: Vec<String>, generation: Arc<AtomicU64>, gen: u64) {
    runtime().spawn(async move {
        tokio::time::sleep(Duration::from_millis(1200)).await;
        for url in urls {
            if generation.load(Ordering::SeqCst) != gen {
                break;
            }
            if cache_get(&url).is_some() {
                continue;
            }
            if let Some(bytes) = fetch_bytes(&url).await {
                cache_put(&url, Arc::new(bytes));
            }
            tokio::time::sleep(Duration::from_millis(40)).await;
        }
    });
}

fn find_card(ui: &MainWindow, id: &str) -> Option<Card> {
    for model in [
        ui.get_browse(),
        ui.get_related(),
        ui.get_library(),
        ui.get_history(),
        ui.get_updates(),
    ] {
        for card in model.iter() {
            if card.id == id {
                return Some(card);
            }
        }
    }
    None
}

/// Map the scroll offset to the page range around the viewport using the
/// per-page aspect ratios, so mixed portrait spreads and cover pages do not
/// leave fixed-height holes.
fn page_window(
    ui: &MainWindow,
    content_y: f32,
    visible_height: f32,
    slot_width: f32,
) -> (usize, usize, usize) {
    let aspects = ui.get_page_aspects();
    let count = aspects.row_count();
    if count == 0 || slot_width <= 0.0 {
        return (0, 0, 0);
    }

    let mut offset = 0.0f32;
    let mut first = 0usize;
    let mut visible_start = 0usize;
    let mut last = count;
    let mut found_first = false;
    for idx in 0..count {
        let aspect = aspects
            .row_data(idx)
            .unwrap_or(DEFAULT_ASPECT)
            .clamp(0.25, 4.0);
        let height = (slot_width * aspect).max(MIN_SLOT_HEIGHT) + PAGE_GAP;
        if !found_first && offset + height > content_y {
            visible_start = idx;
            first = idx.saturating_sub(2);
            found_first = true;
        }
        if offset > content_y + visible_height {
            last = (idx + 2).min(count);
            break;
        }
        offset += height;
    }
    last = (last + PREFETCH_AHEAD).min(count);
    (first, visible_start, last)
}

/// Recompute the absolute page offsets used by the seamless vertical reader.
/// Slot height follows each page's real aspect ratio; width changes (rotation,
/// window resize) call this again.
fn recompute_layout(ui: &MainWindow) {
    let width = ui.get_reader_width().max(1.0);
    let aspects = ui.get_page_aspects();
    let count = aspects.row_count();
    let mut offsets = Vec::with_capacity(count);
    let mut y = 0.0f32;
    for idx in 0..count {
        offsets.push(y);
        let aspect = aspects
            .row_data(idx)
            .unwrap_or(DEFAULT_ASPECT)
            .clamp(0.25, 4.0);
        y += (width * aspect).max(MIN_SLOT_HEIGHT);
    }
    ui.set_page_offsets(ModelRc::from(Rc::new(VecModel::from(offsets))));
    ui.set_content_height(y);
}

fn empty_strings() -> ModelRc<slint::SharedString> {
    ModelRc::from(Rc::new(VecModel::from(Vec::<slint::SharedString>::new())))
}

fn empty_images() -> ModelRc<Image> {
    ModelRc::from(Rc::new(VecModel::from(Vec::<Image>::new())))
}

fn empty_bools() -> ModelRc<bool> {
    ModelRc::from(Rc::new(VecModel::from(Vec::<bool>::new())))
}

fn empty_floats() -> ModelRc<f32> {
    ModelRc::from(Rc::new(VecModel::from(Vec::<f32>::new())))
}

fn clear_pages(ui: &MainWindow) {
    ui.set_page_urls(empty_strings());
    ui.set_page_images(empty_images());
    ui.set_page_loaded(empty_bools());
    ui.set_page_aspects(empty_floats());
    ui.set_page_offsets(empty_floats());
    ui.set_content_height(0.0);
    ui.set_page_count(0);
    ui.set_page(0);
    ui.set_pages_ready(false);
}

/// Fetch the page range around the viewport, evict what is far behind, and
/// keep one request per page in flight.
fn request_pages(
    ui: &MainWindow,
    inflight: &Arc<Mutex<HashSet<usize>>>,
    generation: &Arc<AtomicU64>,
    start: usize,
    visible_start: usize,
    end: usize,
) {
    let images = ui.get_page_images();
    let count = images.row_count();
    if count == 0 {
        return;
    }
    let start = start.min(count);
    let end = end.min(count);
    if end <= start {
        return;
    }
    let visible_start = visible_start.clamp(start, end);

    let loaded = ui.get_page_loaded();
    let urls = ui.get_page_urls();

    let lo = start.saturating_sub(CACHE_MARGIN);
    let hi = (end + CACHE_MARGIN).min(count);
    CURRENT_WINDOW.store(((start as u64) << 32) | end as u64, Ordering::SeqCst);

    for idx in 0..count {
        if (idx < lo || idx >= hi) && loaded.row_data(idx).unwrap_or(false) {
            loaded.set_row_data(idx, false);
            images.set_row_data(idx, empty_image());
        }
    }

    let gen = generation.load(Ordering::SeqCst);
    for idx in (visible_start..end).chain(start..visible_start) {
        if loaded.row_data(idx).unwrap_or(false) {
            continue;
        }
        let Some(url) = urls.row_data(idx) else {
            continue;
        };
        {
            let mut set = inflight
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if !set.insert(idx) {
                continue;
            }
        }

        let weak = ui.as_weak();
        let inflight = inflight.clone();
        let generation = generation.clone();
        runtime().spawn(async move {
            let Ok(_permit) = page_semaphore().acquire().await else {
                return;
            };
            let current = CURRENT_WINDOW.load(Ordering::SeqCst);
            let window_start = (current >> 32) as usize;
            let window_end = (current & 0xffff_ffff) as usize;
            let image = if idx >= window_start && idx < window_end {
                load_reader_page_retry(&url).await
            } else {
                None
            };
            if image.is_none() && idx >= window_start && idx < window_end {
                eprintln!("yomu: page {idx} failed: {url}");
            }
            let _ = slint::invoke_from_event_loop(move || {
                if let Ok(mut set) = inflight.lock() {
                    set.remove(&idx);
                }
                if generation.load(Ordering::SeqCst) != gen {
                    return;
                }
                let current = CURRENT_WINDOW.load(Ordering::SeqCst);
                let window_start = ((current >> 32) as usize).saturating_sub(CACHE_MARGIN);
                let window_end = ((current & 0xffff_ffff) as usize).saturating_add(CACHE_MARGIN);
                if idx < window_start || idx >= window_end {
                    return;
                }
                let Some(ui) = weak.upgrade() else {
                    return;
                };
                if idx >= ui.get_page_images().row_count() {
                    return;
                }
                if let Some(raw) = image {
                    let aspect = (raw.height as f32 / raw.width.max(1) as f32).clamp(0.25, 4.0);
                    let aspects = ui.get_page_aspects();
                    let previous = aspects.row_data(idx).unwrap_or(DEFAULT_ASPECT);
                    // A page above the viewport that resolves to a different
                    // height would shift the text under the reader's thumb.
                    // Move the scroll offset by the same delta to hold still.
                    if (previous - aspect).abs() > 0.001
                        && idx < ui.get_page() as usize
                        && ui.get_reader_mode() == 0
                    {
                        let width = ui.get_reader_width();
                        ui.set_scroll_y(ui.get_scroll_y() + (aspect - previous) * width);
                    }
                    aspects.set_row_data(idx, aspect);
                    ui.get_page_images().set_row_data(idx, raw.into_image());
                    ui.get_page_loaded().set_row_data(idx, true);
                    recompute_layout(&ui);
                }
            });
        });
    }
}

fn entry_card(entry: &store::Entry, shelf: i32) -> Card {
    let cover = cover_get(&entry.cover_url);
    let progress = if entry.pages > 0 {
        format!("{}/{}", (entry.last_page + 1).min(entry.pages), entry.pages)
    } else {
        "chưa đọc".to_string()
    };
    let subtitle = if shelf == 2 {
        progress.clone()
    } else if entry.author.is_empty() {
        "nhentai.xxx".to_string()
    } else {
        entry.author.clone()
    };
    Card {
        id: entry.id.clone().into(),
        title: entry.title.clone().into(),
        subtitle: subtitle.into(),
        tint: tint_for(&entry.id),
        cover: cover
            .as_ref()
            .map(|image| image.to_image())
            .unwrap_or_else(empty_image),
        badge: if shelf == 2 && entry.new_pages {
            "MỚI".into()
        } else {
            "".into()
        },
        progress: if shelf == 2 {
            "".into()
        } else {
            progress.into()
        },
        loaded: cover.is_some(),
    }
}

fn shelf_model(ui: &MainWindow, shelf: i32) -> ModelRc<Card> {
    match shelf {
        0 => ui.get_library(),
        1 => ui.get_history(),
        _ => ui.get_updates(),
    }
}

fn spawn_shelf_covers(
    weak: slint::Weak<MainWindow>,
    shelf: i32,
    entries: Vec<(usize, String, String)>,
) {
    for (idx, id, url) in entries {
        if url.is_empty() {
            continue;
        }
        let weak = weak.clone();
        runtime().spawn(async move {
            let Some(image) = load_cover_shared(&url).await else {
                return;
            };
            let _ = slint::invoke_from_event_loop(move || {
                let Some(ui) = weak.upgrade() else {
                    return;
                };
                let model = shelf_model(&ui, shelf);
                let Some(mut card) = model.row_data(idx) else {
                    return;
                };
                if card.id.as_str() != id {
                    return;
                }
                card.cover = image.to_image();
                card.loaded = true;
                model.set_row_data(idx, card);
            });
        });
    }
}

fn refresh_shelves(ui: &MainWindow, store: &Arc<Mutex<Store>>) {
    let (library, history, updates) = {
        let store = store
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut updates: Vec<store::Entry> = store.library.clone();
        updates.sort_by_key(|entry| std::cmp::Reverse(entry.checked_at));
        (store.library.clone(), store.history.clone(), updates)
    };

    let library_cards: Vec<Card> = library.iter().map(|entry| entry_card(entry, 0)).collect();
    let history_cards: Vec<Card> = history.iter().map(|entry| entry_card(entry, 1)).collect();
    let update_cards: Vec<Card> = updates.iter().map(|entry| entry_card(entry, 2)).collect();

    ui.set_library(ModelRc::from(Rc::new(VecModel::from(library_cards))));
    ui.set_history(ModelRc::from(Rc::new(VecModel::from(history_cards))));
    ui.set_updates(ModelRc::from(Rc::new(VecModel::from(update_cards))));

    let weak = ui.as_weak();
    let missing = |entries: &[store::Entry], cards: &[Card]| -> Vec<(usize, String, String)> {
        entries
            .iter()
            .zip(cards)
            .enumerate()
            .filter(|(_, (entry, card))| !card.loaded && !entry.cover_url.is_empty())
            .map(|(idx, (entry, _))| (idx, entry.id.clone(), entry.cover_url.clone()))
            .collect()
    };
    spawn_shelf_covers(
        weak.clone(),
        0,
        missing(&library, &ui.get_library().iter().collect::<Vec<_>>()),
    );
    spawn_shelf_covers(
        weak.clone(),
        1,
        missing(&history, &ui.get_history().iter().collect::<Vec<_>>()),
    );
    spawn_shelf_covers(
        weak,
        2,
        missing(&updates, &ui.get_updates().iter().collect::<Vec<_>>()),
    );
}

fn spawn_detail(id: String, weak: slint::Weak<MainWindow>, ctx: Ctx, gen: u64, resume: usize) {
    runtime().spawn(async move {
        let Ok(source) = NhentaiXxx::new() else {
            return;
        };
        let url = format!("{BASE_URL}/g/{id}/");
        let Ok(manga) = source.details(&url).await else {
            return;
        };
        if ctx.generation.load(Ordering::SeqCst) != gen {
            return;
        }
        let Ok(chapters) = source.chapters(&manga).await else {
            return;
        };
        let Some(chapter) = chapters.into_iter().next() else {
            return;
        };
        // The cover and the page list do not depend on each other; the detail
        // screen should not wait for the slower one twice.
        let (pages, cover) = tokio::join!(source.pages(&chapter), async {
            match manga.cover.as_deref() {
                Some(url) => load_cover_shared(url).await,
                None => None,
            }
        });
        let Ok(pages) = pages else {
            return;
        };
        if ctx.generation.load(Ordering::SeqCst) != gen {
            return;
        }

        let page_urls: Vec<String> = pages.iter().map(|page| page.image_url.clone()).collect();
        let prefetch_urls = page_urls.clone();
        let page_count = page_urls.len();
        let title = manga.title.clone();
        let author = manga
            .author
            .clone()
            .unwrap_or_else(|| "không rõ".to_string());
        let description = manga.description.clone().unwrap_or_default();
        let tags: Vec<slint::SharedString> = manga.tags.iter().map(|t| t.as_str().into()).collect();
        let cover_url = manga.cover.clone().unwrap_or_default();
        *ctx.current_cover
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = cover_url.clone();
        let meta = format!(
            "{} · {} thẻ · {} trang",
            author,
            manga.tags.len(),
            page_count
        );

        {
            let mut store = ctx
                .store
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if store.settings.save_history {
                store.touch_history(store::Entry {
                    id: id.clone(),
                    title: title.clone(),
                    author: author.clone(),
                    cover_url: cover_url.clone(),
                    pages: page_count,
                    added_at: store::now(),
                    last_page: resume,
                    read_at: store::now(),
                    checked_at: 0,
                    new_pages: false,
                });
            }
            if let Some(entry) = store.library.iter_mut().find(|entry| entry.id == id) {
                entry.title = title.clone();
                entry.author = author.clone();
                entry.cover_url = cover_url.clone();
                entry.pages = page_count;
            }
            store.save();
        }

        let ctx_ui = ctx.clone();
        let id_ui = id.clone();
        let weak_ui = weak.clone();
        let _ = slint::invoke_from_event_loop(move || {
            if ctx_ui.generation.load(Ordering::SeqCst) != gen {
                return;
            }
            let Some(ui) = weak_ui.upgrade() else {
                return;
            };

            ui.set_selected_title(title.into());
            ui.set_selected_author(author.into());
            ui.set_selected_subtitle(meta.into());
            ui.set_selected_description(description.into());
            ui.set_selected_tags(ModelRc::from(Rc::new(VecModel::from(tags))));
            ui.set_page_label(
                if resume > 0 {
                    format!("{page_count} trang · đang đọc trang {}", resume + 1)
                } else {
                    format!("{page_count} trang")
                }
                .into(),
            );
            ui.set_has_progress(resume > 0);
            if let Some(cover) = cover {
                ui.set_selected_cover(cover.to_image());
            }
            ui.set_in_library(
                ctx_ui
                    .store
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .in_library(&id_ui),
            );

            ui.set_page_urls(ModelRc::from(Rc::new(VecModel::from(
                page_urls
                    .into_iter()
                    .map(slint::SharedString::from)
                    .collect::<Vec<_>>(),
            ))));
            ui.set_page_images(ModelRc::from(Rc::new(VecModel::from(vec![
                empty_image();
                page_count
            ]))));
            ui.set_page_loaded(ModelRc::from(Rc::new(VecModel::from(vec![
                false;
                page_count
            ]))));
            ui.set_page_aspects(ModelRc::from(Rc::new(VecModel::from(vec![
                DEFAULT_ASPECT;
                page_count
            ]))));
            ui.set_page_count(page_count as i32);
            recompute_layout(&ui);
            ui.set_pages_ready(true);
            refresh_shelves(&ui, &ctx_ui.store);

            let resume = resume.min(page_count.saturating_sub(1));
            ui.invoke_scroll_to_page(resume as i32);
            let start = resume.saturating_sub(2);
            let end = (resume + PREFETCH_AHEAD + 2).min(page_count);
            request_pages(
                &ui,
                &ctx_ui.inflight,
                &ctx_ui.generation,
                start,
                resume,
                end,
            );
        });

        // The reader can warm pages while the recommendation strip is still
        // being fetched.
        spawn_page_prefetch(prefetch_urls, ctx.generation.clone(), gen);

        let related = source.related(&manga).await.unwrap_or_default();
        if ctx.generation.load(Ordering::SeqCst) != gen {
            return;
        }
        let related_covers =
            futures::future::join_all(related.iter().take(RELATED_LIMIT).map(|item| async move {
                match item.cover.as_deref() {
                    Some(url) => load_cover_shared(url).await,
                    None => None,
                }
            }))
            .await;
        let related_cards: Vec<CardData> = related
            .iter()
            .take(RELATED_LIMIT)
            .zip(related_covers)
            .map(|(manga, cover)| CardData::from_manga(manga).with_cover(cover))
            .collect();

        let ctx_rel = ctx.clone();
        let _ = slint::invoke_from_event_loop(move || {
            if ctx_rel.generation.load(Ordering::SeqCst) != gen {
                return;
            }
            let Some(ui) = weak.upgrade() else {
                return;
            };
            ui.set_related(ModelRc::from(Rc::new(VecModel::from(
                related_cards
                    .into_iter()
                    .map(CardData::into_card)
                    .collect::<Vec<_>>(),
            ))));
            ui.set_related_loading(false);
        });
    });
}

fn open_gallery(ui: &MainWindow, id: String, keep_reader: bool, ctx: &Ctx) {
    let gen = ctx.generation.fetch_add(1, Ordering::SeqCst) + 1;
    *ctx.current_id
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) = id.clone();
    *ctx.current_cover
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) = String::new();
    *ctx.clock
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) = (0, usize::MAX);

    let (resume, in_library) = {
        let store = ctx
            .store
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let history_page = store
            .history_entry(&id)
            .map(|entry| entry.last_page)
            .unwrap_or(0);
        let library_page = store
            .library_entry(&id)
            .map(|entry| entry.last_page)
            .unwrap_or(0);
        (history_page.max(library_page), store.in_library(&id))
    };

    if let Some(card) = find_card(ui, &id) {
        ui.set_selected_title(card.title.clone());
        ui.set_selected_author("".into());
        ui.set_selected_subtitle(card.subtitle.clone());
        ui.set_selected_cover(card.cover.clone());
    }
    ui.set_in_library(in_library);
    ui.set_selected_tags(empty_strings());
    ui.set_selected_description("".into());
    ui.set_has_progress(false);
    ui.set_update_status("".into());
    ui.set_related(ModelRc::from(Rc::new(VecModel::from(Vec::<Card>::new()))));
    ui.set_related_loading(true);
    ui.set_page_label("".into());
    ui.set_detail(!keep_reader);
    ui.set_reader(keep_reader);
    ui.set_reader_end(false);
    ui.set_overlay(false);
    ui.set_zoom(1.0);
    ui.set_pan_x(0.0);
    ui.set_pan_y(0.0);
    ui.set_drag_x(0.0);
    ui.set_scroll_y(0.0);
    clear_pages(ui);
    CURRENT_WINDOW.store(u64::MAX, Ordering::SeqCst);

    spawn_detail(id, ui.as_weak(), ctx.clone(), gen, resume);
}

fn step_gallery(ui: &MainWindow, delta: i32, ctx: &Ctx) {
    let current = ctx
        .current_id
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone();
    let related = ui.get_related();
    let ids: Vec<String> = related.iter().map(|card| card.id.to_string()).collect();
    if ids.is_empty() {
        return;
    }
    let next = match ids.iter().position(|id| *id == current) {
        Some(pos) => {
            let len = ids.len() as i32;
            ((pos as i32 + delta).rem_euclid(len)) as usize
        }
        None if delta < 0 => ids.len() - 1,
        None => 0,
    };
    let id = ids[next].clone();
    open_gallery(ui, id, true, ctx);
}

fn record_progress(ui: &MainWindow, ctx: &Ctx, page: usize) {
    if !ui.get_save_history() {
        return;
    }
    let id = ctx
        .current_id
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone();
    if id.is_empty() {
        return;
    }
    let now = store::now();
    let mut clock = ctx
        .clock
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if clock.1 == page {
        return;
    }
    clock.1 = page;
    let mut store = ctx
        .store
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    store.set_progress(&id, page);
    if now - clock.0 >= 3 {
        clock.0 = now;
        store.save();
    }
}

fn load_browse(page: u32, weak: slint::Weak<MainWindow>, ctx: Ctx, replace: bool) {
    if ctx.browse_loading.swap(true, Ordering::SeqCst) {
        return;
    }
    let gen = ctx.browse_gen.load(Ordering::SeqCst);
    let feed = ctx.feed.load(Ordering::SeqCst);
    let query = ctx
        .query
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone();
    let task = ctx.clone();
    runtime().spawn(async move {
        let list = async {
            let source = NhentaiXxx::new().ok()?;
            match feed {
                FEED_LATEST => source.latest(page).await.ok(),
                FEED_SEARCH => source.search(&query, page).await.ok(),
                _ => source.popular(page).await.ok(),
            }
        }
        .await;
        let cards: Option<Vec<CardData>> = match list {
            Some(list) => {
                let covers = futures::future::join_all(list.iter().take(BROWSE_PAGE_SIZE).map(
                    |manga| async move {
                        match manga.cover.as_deref() {
                            Some(url) => load_cover_shared(url).await,
                            None => None,
                        }
                    },
                ))
                .await;
                Some(
                    list.iter()
                        .take(BROWSE_PAGE_SIZE)
                        .zip(covers)
                        .map(|(manga, cover)| CardData::from_manga(manga).with_cover(cover))
                        .collect(),
                )
            }
            None => None,
        };
        if task.browse_gen.load(Ordering::SeqCst) != gen {
            return;
        }
        task.browse_loading.store(false, Ordering::SeqCst);
        if cards.is_some() {
            task.browse_page.store(page, Ordering::SeqCst);
        }
        let _ = slint::invoke_from_event_loop(move || {
            let Some(ui) = weak.upgrade() else {
                return;
            };
            if task.browse_gen.load(Ordering::SeqCst) != gen {
                return;
            }
            ui.set_browse_loading(false);
            let Some(cards) = cards else {
                if replace {
                    ui.set_browse(ModelRc::from(Rc::new(VecModel::from(Vec::<Card>::new()))));
                }
                ui.set_update_status("Không tải được danh sách. Kiểm tra kết nối mạng.".into());
                return;
            };
            ui.set_update_status("".into());
            let mut all: Vec<Card> = if replace {
                Vec::new()
            } else {
                ui.get_browse().iter().collect()
            };
            for data in cards {
                let card = data.into_card();
                if !all.iter().any(|existing| existing.id == card.id) {
                    all.push(card);
                }
            }
            ui.set_browse(ModelRc::from(Rc::new(VecModel::from(all))));
        });
    });
}

/// Switch the browse feed. Bumping the generation drops any response that was
/// already in flight for the previous feed.
fn apply_feed(ui: &MainWindow, ctx: &Ctx, feed: u32, query: String) {
    ctx.browse_gen.fetch_add(1, Ordering::SeqCst);
    ctx.browse_loading.store(false, Ordering::SeqCst);
    ctx.browse_page.store(0, Ordering::SeqCst);
    ctx.feed.store(feed, Ordering::SeqCst);
    if let Ok(mut current) = ctx.query.lock() {
        *current = query.clone();
    }
    ui.set_feed(feed as i32);
    ui.set_active_filter(
        if feed == FEED_SEARCH {
            query.clone()
        } else {
            String::new()
        }
        .into(),
    );
    ui.set_search_query(query.clone().into());
    ui.set_browse_loading(true);
    ui.set_update_status("".into());
    ui.set_browse(ModelRc::from(Rc::new(VecModel::from(Vec::<Card>::new()))));
    load_browse(1, ui.as_weak(), ctx.clone(), true);
}

fn spawn_random(ui: &MainWindow, ctx: &Ctx) {
    let weak = ui.as_weak();
    let ctx = ctx.clone();
    runtime().spawn(async move {
        let Ok(source) = NhentaiXxx::new() else {
            return;
        };
        match source.random().await {
            Ok(manga) => {
                let id = manga.id.clone();
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(ui) = weak.upgrade() {
                        open_gallery(&ui, id, false, &ctx);
                    }
                });
            }
            Err(_) => {
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(ui) = weak.upgrade() {
                        ui.set_update_status("Không lấy được truyện ngẫu nhiên.".into());
                    }
                });
            }
        }
    });
}

fn spawn_updates(ui: &MainWindow, ctx: &Ctx) {
    if ctx.updating.swap(true, Ordering::SeqCst) {
        return;
    }
    let weak = ui.as_weak();
    let ctx_task = ctx.clone();
    runtime().spawn(async move {
        let entries = {
            let store = ctx_task
                .store
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            store.library.clone()
        };
        let mut checked = 0usize;
        let mut changed = 0usize;
        for entry in entries.iter().take(40) {
            let url = format!("{BASE_URL}/g/{}/", entry.id);
            let Some(html) = fetch_text(&url).await else {
                continue;
            };
            let Ok(pages) = parse_pages(&html) else {
                continue;
            };
            let count = pages.len();
            checked += 1;
            let mut store = ctx_task
                .store
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if let Some(item) = store.library.iter_mut().find(|item| item.id == entry.id) {
                if item.pages != count && count > 0 {
                    changed += 1;
                    item.new_pages = true;
                }
                item.pages = count;
                item.checked_at = store::now();
            }
            store.save();
        }
        ctx_task.updating.store(false, Ordering::SeqCst);
        let _ = slint::invoke_from_event_loop(move || {
            let Some(ui) = weak.upgrade() else {
                return;
            };
            ui.set_updating(false);
            ui.set_update_status(
                if checked == 0 {
                    "Không kiểm tra được. Kiểm tra kết nối mạng.".to_string()
                } else {
                    format!("Đã kiểm tra {checked} bộ · {changed} có thay đổi")
                }
                .into(),
            );
            refresh_shelves(&ui, &ctx_task.store);
        });
    });
}

pub fn build() -> MainWindow {
    let ui = MainWindow::new().expect("create window");
    let store = Arc::new(Mutex::new(Store::load()));
    let ctx = Ctx {
        store: store.clone(),
        generation: Arc::new(AtomicU64::new(0)),
        inflight: Arc::new(Mutex::new(HashSet::new())),
        browse_page: Arc::new(AtomicU32::new(0)),
        browse_loading: Arc::new(AtomicBool::new(false)),
        browse_gen: Arc::new(AtomicU64::new(0)),
        feed: Arc::new(AtomicU32::new(FEED_POPULAR)),
        query: Arc::new(Mutex::new(String::new())),
        updating: Arc::new(AtomicBool::new(false)),
        clock: Arc::new(Mutex::new((0, usize::MAX))),
        current_id: Arc::new(Mutex::new(String::new())),
        current_cover: Arc::new(Mutex::new(String::new())),
    };

    {
        let store = store
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        ui.set_tab(store.settings.tab.clamp(0, 4));
        ui.set_reader_mode(store.settings.reader_mode);
        ui.set_fit_mode(store.settings.fit_mode);
        ui.set_settings_reader_mode(store.settings.reader_mode);
        ui.set_settings_fit_mode(store.settings.fit_mode);
        ui.set_save_history(store.settings.save_history);
        ui.set_browse_list(store.settings.list_mode);
    }

    if let Ok(path) = std::env::var("YOMU_TEST_PAGE") {
        if let Ok(bytes) = std::fs::read(&path) {
            if let Some(raw) = decode_rgba(&bytes, READER_MAX) {
                let aspect = (raw.height as f32 / raw.width.max(1) as f32).clamp(0.25, 4.0);
                let image = raw.into_image();
                ui.set_page_images(ModelRc::from(Rc::new(VecModel::from(vec![
                    image.clone(),
                    image.clone(),
                    image,
                ]))));
                ui.set_page_loaded(ModelRc::from(Rc::new(VecModel::from(vec![
                    true, true, true,
                ]))));
                ui.set_page_aspects(ModelRc::from(Rc::new(VecModel::from(vec![
                    aspect, aspect, aspect,
                ]))));
                ui.set_page_count(3);
                ui.set_page_offsets(ModelRc::from(Rc::new(VecModel::from(vec![
                    0.0,
                    aspect * 420.0,
                    aspect * 840.0,
                ]))));
                ui.set_pages_ready(true);
                ui.set_reader(true);
                ui.set_selected_title("local test page".into());
                ui.set_page_label("test".into());
            }
        }
    }

    let details = parse_details(GALLERY_FIXTURE).ok();
    let related: Vec<Card> = parse_related(GALLERY_FIXTURE)
        .iter()
        .map(manga_card)
        .collect();
    let page_count = parse_pages(GALLERY_FIXTURE)
        .map(|pages| pages.len())
        .unwrap_or(0);
    let tags = details.as_ref().map(|manga| manga.tags.len()).unwrap_or(0);
    let author = details
        .as_ref()
        .and_then(|manga| manga.author.clone())
        .unwrap_or_else(|| "không rõ".to_string());

    let initial: Vec<Card> = parse_list(HOME_FIXTURE)
        .iter()
        .take(20)
        .map(manga_card)
        .collect();
    ui.set_browse(ModelRc::from(Rc::new(VecModel::from(initial))));
    ui.set_related(ModelRc::from(Rc::new(VecModel::from(related))));
    ui.set_page_label(format!("{page_count} trang").into());
    ui.set_selected_subtitle(format!("{author} · {tags} tags · {page_count} trang").into());
    refresh_shelves(&ui, &store);

    if let Ok(path) = std::env::var("YOMU_TEST_COVER") {
        if let Ok(bytes) = std::fs::read(&path) {
            if let Some(raw) = decode_rgba(&bytes, COVER_MAX) {
                ui.set_selected_cover(raw.into_image());
            }
        }
    }
    if std::env::var("YOMU_TEST_DETAIL").is_ok() {
        if let Some(details) = details.as_ref() {
            ui.set_selected_title(details.title.clone().into());
            ui.set_selected_author(
                details
                    .author
                    .clone()
                    .unwrap_or_else(|| "không rõ".into())
                    .into(),
            );
            ui.set_selected_tags(ModelRc::from(Rc::new(VecModel::from(
                details
                    .tags
                    .iter()
                    .map(|tag| slint::SharedString::from(tag.as_str()))
                    .collect::<Vec<_>>(),
            ))));
            ui.set_selected_description(
                details
                    .description
                    .clone()
                    .unwrap_or_else(|| "Mô tả trống.".into())
                    .into(),
            );
        }
        ui.set_in_library(true);
        ui.set_detail(true);
    }

    if std::env::var("YOMU_TEST_READER_END").is_ok() {
        ui.set_reader(true);
        ui.set_reader_end(true);
    }

    if std::env::var("YOMU_TEST_LIST").is_ok() {
        ui.set_browse_list(true);
    }
    if let Ok(query) = std::env::var("YOMU_TEST_SEARCH") {
        ui.set_search_open(true);
        ui.set_search_query(query.into());
    }
    if std::env::var("YOMU_TEST_FILTER").is_ok() {
        ui.set_filter_open(true);
        ui.set_filter_query("big breasts".into());
    }

    // Live browse: fetch the first page and all covers, then swap the model.
    ui.set_browse_loading(true);
    load_browse(1, ui.as_weak(), ctx.clone(), true);

    {
        let weak = ui.as_weak();
        let ctx = ctx.clone();
        ui.on_picked(move |id| {
            if let Some(ui) = weak.upgrade() {
                open_gallery(&ui, id.to_string(), false, &ctx);
            }
        });
    }

    {
        let weak = ui.as_weak();
        let ctx = ctx.clone();
        ui.on_back(move || {
            if let Some(ui) = weak.upgrade() {
                if ui.get_reader() {
                    ui.set_reader(false);
                    ui.set_reader_end(false);
                    ui.set_detail(true);
                    ui.set_overlay(false);
                } else {
                    ui.set_detail(false);
                }
                if let Ok(store) = ctx.store.lock() {
                    store.save();
                }
            }
        });
    }

    {
        let weak = ui.as_weak();
        let ctx = ctx.clone();
        ui.on_read(move || {
            if let Some(ui) = weak.upgrade() {
                ui.set_reader(true);
                ui.set_detail(false);
                ui.set_overlay(false);
                let page = ui.get_page() as usize;
                let start = page.saturating_sub(2);
                let end = (page + PREFETCH_AHEAD + 2).min(ui.get_page_count() as usize);
                request_pages(&ui, &ctx.inflight, &ctx.generation, start, page, end);
            }
        });
    }

    {
        let weak = ui.as_weak();
        let ctx = ctx.clone();
        ui.on_ensure_pages(move |scroll_y, visible_height, width| {
            let Some(ui) = weak.upgrade() else {
                return;
            };
            if !ui.get_reader() || width <= 1.0 || ui.get_page_count() == 0 {
                return;
            }
            let (first, visible, last) = page_window(&ui, scroll_y, visible_height, width);
            if ui.get_page() != visible as i32 {
                ui.set_page(visible as i32);
            }
            record_progress(&ui, &ctx, visible);
            let key = ((first as u64) << 32) | last as u64;
            let previous = CURRENT_WINDOW.swap(key, Ordering::SeqCst);
            if previous == key {
                return;
            }
            request_pages(&ui, &ctx.inflight, &ctx.generation, first, visible, last);
        });
    }

    {
        let weak = ui.as_weak();
        ui.on_relayout(move || {
            if let Some(ui) = weak.upgrade() {
                recompute_layout(&ui);
            }
        });
    }

    {
        let weak = ui.as_weak();
        let ctx = ctx.clone();
        ui.on_tab_changed(move |tab| {
            if let Some(ui) = weak.upgrade() {
                ui.set_tab(tab);
                if let Ok(mut store) = ctx.store.lock() {
                    store.settings.tab = tab;
                    store.save();
                }
                refresh_shelves(&ui, &ctx.store);
            }
        });
    }

    {
        let weak = ui.as_weak();
        let ctx = ctx.clone();
        ui.on_toggle_library(move || {
            let Some(ui) = weak.upgrade() else {
                return;
            };
            let id = ctx
                .current_id
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .clone();
            if id.is_empty() {
                return;
            }
            let mut store = ctx
                .store
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let entry = store
                .history_entry(&id)
                .cloned()
                .unwrap_or_else(|| store::Entry {
                    id: id.clone(),
                    title: ui.get_selected_title().to_string(),
                    author: ui.get_selected_author().to_string(),
                    cover_url: ctx
                        .current_cover
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner())
                        .clone(),
                    pages: ui.get_page_count() as usize,
                    added_at: store::now(),
                    last_page: ui.get_page() as usize,
                    read_at: store::now(),
                    checked_at: 0,
                    new_pages: false,
                });
            let in_library = store.toggle_library(entry);
            store.save();
            ui.set_in_library(in_library);
            drop(store);
            refresh_shelves(&ui, &ctx.store);
        });
    }

    {
        let weak = ui.as_weak();
        let ctx = ctx.clone();
        ui.on_load_more(move |scroll, visible, total| {
            if total <= 0.0 || scroll + visible < total - 700.0 {
                return;
            }
            let Some(_ui) = weak.upgrade() else {
                return;
            };
            let page = ctx.browse_page.load(Ordering::SeqCst) + 1;
            if page < 2 {
                return;
            }
            if ctx.browse_loading.load(Ordering::SeqCst) {
                return;
            }
            load_browse(page, weak.clone(), ctx.clone(), false);
        });
    }

    {
        let weak = ui.as_weak();
        let ctx = ctx.clone();
        ui.on_refresh_browse(move || {
            if let Some(ui) = weak.upgrade() {
                let feed = ctx.feed.load(Ordering::SeqCst);
                let query = ctx
                    .query
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .clone();
                apply_feed(&ui, &ctx, feed, query);
            }
        });
    }

    {
        let weak = ui.as_weak();
        let ctx = ctx.clone();
        ui.on_refresh_updates(move || {
            let Some(ui) = weak.upgrade() else {
                return;
            };
            ui.set_updating(true);
            ui.set_update_status("Đang kiểm tra thư viện…".into());
            spawn_updates(&ui, &ctx);
        });
    }

    {
        let weak = ui.as_weak();
        let ctx = ctx.clone();
        ui.on_set_reader_mode(move |mode| {
            if let Some(ui) = weak.upgrade() {
                ui.set_reader_mode(mode);
                ui.set_settings_reader_mode(mode);
                ui.set_zoom(1.0);
                ui.set_pan_x(0.0);
                if mode == 0 {
                    let page = ui.get_page() as usize;
                    if let Some(offset) = ui.get_page_offsets().row_data(page) {
                        ui.set_scroll_y(offset);
                    }
                }
            }
            if let Ok(mut store) = ctx.store.lock() {
                store.settings.reader_mode = mode;
                store.save();
            }
        });
    }

    {
        let weak = ui.as_weak();
        let ctx = ctx.clone();
        ui.on_set_fit(move |mode| {
            if let Some(ui) = weak.upgrade() {
                ui.set_fit_mode(mode);
                ui.set_settings_fit_mode(mode);
            }
            if let Ok(mut store) = ctx.store.lock() {
                store.settings.fit_mode = mode;
                store.save();
            }
        });
    }

    {
        let weak = ui.as_weak();
        let ctx = ctx.clone();
        ui.on_toggle_save_history(move |value| {
            if let Some(ui) = weak.upgrade() {
                ui.set_save_history(value);
            }
            if let Ok(mut store) = ctx.store.lock() {
                store.settings.save_history = value;
                store.save();
            }
        });
    }

    {
        let weak = ui.as_weak();
        let ctx = ctx.clone();
        ui.on_clear_history(move || {
            if let Ok(mut store) = ctx.store.lock() {
                store.history.clear();
                store.save();
            }
            if let Some(ui) = weak.upgrade() {
                ui.set_update_status("Đã xoá lịch sử đọc".into());
                refresh_shelves(&ui, &ctx.store);
            }
        });
    }

    {
        let weak = ui.as_weak();
        let ctx = ctx.clone();
        ui.on_step_gallery(move |delta| {
            if let Some(ui) = weak.upgrade() {
                step_gallery(&ui, delta, &ctx);
            }
        });
    }

    {
        let weak = ui.as_weak();
        let ctx = ctx.clone();
        ui.on_related_picked(move |id| {
            if let Some(ui) = weak.upgrade() {
                open_gallery(&ui, id.to_string(), true, &ctx);
            }
        });
    }

    {
        let weak = ui.as_weak();
        let ctx = ctx.clone();
        ui.on_toggle_browse_list(move || {
            if let Some(ui) = weak.upgrade() {
                let list = !ui.get_browse_list();
                ui.set_browse_list(list);
                if let Ok(mut store) = ctx.store.lock() {
                    store.settings.list_mode = list;
                    store.save();
                }
            }
        });
    }

    {
        let weak = ui.as_weak();
        let ctx = ctx.clone();
        ui.on_search_submitted(move |query| {
            let query = query.trim().to_string();
            if query.is_empty() {
                return;
            }
            if let Some(ui) = weak.upgrade() {
                apply_feed(&ui, &ctx, FEED_SEARCH, query);
            }
        });
    }

    {
        let weak = ui.as_weak();
        let ctx = ctx.clone();
        ui.on_close_search(move || {
            if let Some(ui) = weak.upgrade() {
                ui.set_search_open(false);
                ui.set_search_query("".into());
                if ui.get_feed() == FEED_SEARCH as i32 {
                    apply_feed(&ui, &ctx, FEED_POPULAR, String::new());
                }
            }
        });
    }

    {
        let weak = ui.as_weak();
        let ctx = ctx.clone();
        ui.on_feed_changed(move |feed| {
            if let Some(ui) = weak.upgrade() {
                apply_feed(&ui, &ctx, feed.clamp(0, 1) as u32, String::new());
            }
        });
    }

    {
        let weak = ui.as_weak();
        let ctx = ctx.clone();
        ui.on_random_requested(move || {
            if let Some(ui) = weak.upgrade() {
                ui.set_update_status("Đang chọn truyện ngẫu nhiên…".into());
                spawn_random(&ui, &ctx);
            }
        });
    }

    {
        let weak = ui.as_weak();
        let ctx = ctx.clone();
        ui.on_filter_apply(move |query| {
            let query = query.trim().to_string();
            if let Some(ui) = weak.upgrade() {
                if query.is_empty() {
                    apply_feed(&ui, &ctx, FEED_POPULAR, String::new());
                } else {
                    apply_feed(&ui, &ctx, FEED_SEARCH, query);
                }
            }
        });
    }

    {
        let weak = ui.as_weak();
        let ctx = ctx.clone();
        ui.on_filter_clear(move || {
            if let Some(ui) = weak.upgrade() {
                ui.set_search_query("".into());
                apply_feed(&ui, &ctx, FEED_POPULAR, String::new());
            }
        });
    }

    ui
}

#[cfg(target_os = "android")]
#[no_mangle]
#[allow(improper_ctypes_definitions)]
pub extern "C" fn android_main(app: slint::android::AndroidApp) {
    if let Some(dir) = app.internal_data_path() {
        let _ = ANDROID_DATA_DIR.set(dir);
    }
    slint::android::init(app).expect("init Slint Android backend");
    build().run().expect("run Yomu");
}
