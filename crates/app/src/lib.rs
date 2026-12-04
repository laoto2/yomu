//! Slint shell wired to the live engine.
//!
//! Fixtures paint the first frame, then the nhentai.xxx source replaces them
//! with live listings, covers, details, related titles and reader pages.
//!
//! Slint's `Image` is not `Send`, so worker threads move `RawImage` bytes and
//! the UI thread builds the `Image` inside `invoke_from_event_loop`.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use slint::{Color, ComponentHandle, Image, Model, ModelRc, SharedPixelBuffer, VecModel};
use yomu_core::nhentai::{parse_details, parse_list, parse_pages, parse_related};
use yomu_core::{Manga, NhentaiXxx, Source};

slint::include_modules!();

const HOME_FIXTURE: &str = include_str!("../../core/tests/fixtures/home.html");
const GALLERY_FIXTURE: &str = include_str!("../../core/tests/fixtures/gallery.html");
const BASE_URL: &str = "https://nhentai.xxx";
const USER_AGENT: &str =
    "Mozilla/5.0 (Linux; Android 12; Pixel 6) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/124.0 Mobile Safari/537.36";
const COVER_MAX: (u32, u32) = (420, 630);
const READER_MAX: (u32, u32) = (960, 1700);
const RELATED_LIMIT: usize = 10;
const INITIAL_PAGES: usize = 4;
const CACHE_MARGIN: usize = 6;
const DEFAULT_ASPECT: f32 = 1.414;
const PAGE_GAP: f32 = 0.0;
const MIN_SLOT_HEIGHT: f32 = 1.0;
const PAGE_CONCURRENCY: usize = 8;
const PREFETCH_AHEAD: usize = 6;

/// Latest reader window, packed as `(start << 32) | end`. Page tasks that no
/// longer sit in the window drop out before spending a request.
static CURRENT_WINDOW: AtomicU64 = AtomicU64::new(0);
static PAGE_SEMAPHORE: OnceLock<tokio::sync::Semaphore> = OnceLock::new();

fn page_semaphore() -> &'static tokio::sync::Semaphore {
    PAGE_SEMAPHORE.get_or_init(|| tokio::sync::Semaphore::new(PAGE_CONCURRENCY))
}

struct RawImage {
    width: u32,
    height: u32,
    rgba: Vec<u8>,
}

impl RawImage {
    fn into_image(self) -> Image {
        Image::from_rgba8(SharedPixelBuffer::clone_from_slice(
            &self.rgba,
            self.width,
            self.height,
        ))
    }
}

struct CardData {
    id: String,
    title: String,
    subtitle: String,
    cover: Option<RawImage>,
}

impl CardData {
    fn into_card(self) -> Card {
        Card {
            tint: tint_for(&self.id),
            id: self.id.into(),
            title: self.title.into(),
            subtitle: self.subtitle.into(),
            cover: self
                .cover
                .map(RawImage::into_image)
                .unwrap_or_else(empty_image),
        }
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

fn card_data(manga: &Manga, cover: Option<RawImage>) -> CardData {
    CardData {
        id: manga.id.clone(),
        title: manga.title.clone(),
        subtitle: subtitle(manga),
        cover,
    }
}

fn card(manga: &Manga) -> Card {
    Card {
        tint: tint_for(&manga.id),
        id: manga.id.clone().into(),
        title: manga.title.clone().into(),
        subtitle: subtitle(manga).into(),
        cover: empty_image(),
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

async fn decode_blocking(bytes: Arc<Vec<u8>>, max: (u32, u32)) -> Option<RawImage> {
    tokio::task::spawn_blocking(move || decode_rgba(bytes.as_slice(), max))
        .await
        .ok()?
}

async fn load_cover(url: &str) -> Option<RawImage> {
    decode_blocking(bytes_for(url).await?, COVER_MAX).await
}

async fn load_reader_page(url: &str) -> Option<RawImage> {
    decode_blocking(bytes_for(url).await?, READER_MAX).await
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

fn find_card(ui: &MainWindow, id: &str) -> Option<Card> {
    for model in [ui.get_browse(), ui.get_related()] {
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
                    let aspect = raw.height as f32 / raw.width.max(1) as f32;
                    ui.get_page_aspects()
                        .set_row_data(idx, aspect.clamp(0.25, 4.0));
                    ui.get_page_images().set_row_data(idx, raw.into_image());
                    ui.get_page_loaded().set_row_data(idx, true);
                }
            });
        });
    }
}

fn spawn_detail(
    id: String,
    weak: slint::Weak<MainWindow>,
    inflight: Arc<Mutex<HashSet<usize>>>,
    generation: Arc<AtomicU64>,
    gen: u64,
) {
    runtime().spawn(async move {
        byte_cache()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clear();
        let Ok(source) = NhentaiXxx::new() else {
            return;
        };
        let url = format!("{BASE_URL}/g/{id}/");
        let Ok(manga) = source.details(&url).await else {
            return;
        };
        if generation.load(Ordering::SeqCst) != gen {
            return;
        }
        let Ok(chapters) = source.chapters(&manga).await else {
            return;
        };
        let Some(chapter) = chapters.into_iter().next() else {
            return;
        };
        let Ok(pages) = source.pages(&chapter).await else {
            return;
        };
        let related = source.related(&manga).await.unwrap_or_default();
        if generation.load(Ordering::SeqCst) != gen {
            return;
        }

        let cover = match manga.cover.as_deref() {
            Some(url) => load_cover(url).await,
            None => None,
        };
        let related_images =
            futures::future::join_all(related.iter().take(RELATED_LIMIT).map(|item| async move {
                match item.cover.as_deref() {
                    Some(url) => load_cover(url).await,
                    None => None,
                }
            }))
            .await;
        let initial = futures::future::join_all(
            pages
                .iter()
                .take(INITIAL_PAGES)
                .map(|page| async move { load_reader_page(&page.image_url).await }),
        )
        .await;

        let related_cards: Vec<CardData> = related
            .iter()
            .take(RELATED_LIMIT)
            .zip(related_images)
            .map(|(manga, image)| card_data(manga, image))
            .collect();
        let page_urls: Vec<String> = pages.iter().map(|page| page.image_url.clone()).collect();
        let mut initial_pages = Vec::with_capacity(initial.len());
        for (idx, image) in initial.into_iter().enumerate() {
            if let Some(image) = image {
                initial_pages.push((idx, image));
            }
        }

        let title = manga.title.clone();
        let meta = format!(
            "{} · {} tags · {} pages · nhentai.xxx",
            manga.author.as_deref().unwrap_or("unknown"),
            manga.tags.len(),
            pages.len()
        );
        let label = format!("{} pages", pages.len());
        let count = page_urls.len();
        let prefetch_urls = page_urls.clone();

        let inflight_for_ui = inflight.clone();
        let generation_for_ui = generation.clone();
        let mut initial_pages = Some(initial_pages);
        let _ = slint::invoke_from_event_loop(move || {
            if generation_for_ui.load(Ordering::SeqCst) != gen {
                return;
            }
            let Some(ui) = weak.upgrade() else {
                return;
            };

            ui.set_selected_title(title.into());
            ui.set_selected_subtitle(meta.into());
            ui.set_page_label(label.into());
            if let Some(cover) = cover {
                ui.set_selected_cover(cover.into_image());
            }

            let cards: Vec<Card> = related_cards.into_iter().map(CardData::into_card).collect();
            ui.set_related(ModelRc::from(Rc::new(VecModel::from(cards))));

            ui.set_page_urls(ModelRc::from(Rc::new(VecModel::from(
                page_urls
                    .into_iter()
                    .map(slint::SharedString::from)
                    .collect::<Vec<_>>(),
            ))));
            ui.set_page_images(ModelRc::from(Rc::new(VecModel::from(vec![
                empty_image();
                count
            ]))));
            ui.set_page_loaded(ModelRc::from(Rc::new(VecModel::from(vec![false; count]))));
            ui.set_page_aspects(ModelRc::from(Rc::new(VecModel::from(vec![
                DEFAULT_ASPECT;
                count
            ]))));
            ui.set_page_count(count as i32);

            if let Some(initial_pages) = initial_pages.take() {
                let images = ui.get_page_images();
                let loaded = ui.get_page_loaded();
                let aspects = ui.get_page_aspects();
                for (idx, raw) in initial_pages {
                    if idx < count {
                        let aspect = raw.height as f32 / raw.width.max(1) as f32;
                        aspects.set_row_data(idx, aspect.clamp(0.25, 4.0));
                        images.set_row_data(idx, raw.into_image());
                        loaded.set_row_data(idx, true);
                    }
                }
            }

            ui.set_pages_ready(true);
            if ui.get_reader() {
                request_pages(
                    &ui,
                    &inflight_for_ui,
                    &generation_for_ui,
                    0,
                    0,
                    INITIAL_PAGES,
                );
            }
        });
        spawn_page_prefetch(prefetch_urls, generation, gen);
    });
}

pub fn build() -> MainWindow {
    let ui = MainWindow::new().expect("create window");
    let generation = Arc::new(AtomicU64::new(0));
    let inflight: Arc<Mutex<HashSet<usize>>> = Arc::new(Mutex::new(HashSet::new()));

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
                ui.set_pages_ready(true);
                ui.set_reader(true);
                ui.set_selected_title("local test page".into());
                ui.set_page_label("test".into());
            }
        }
    }

    let details = parse_details(GALLERY_FIXTURE).ok();
    let related: Vec<Card> = parse_related(GALLERY_FIXTURE).iter().map(card).collect();
    let page_count = parse_pages(GALLERY_FIXTURE)
        .map(|pages| pages.len())
        .unwrap_or(0);
    let tags = details.as_ref().map(|manga| manga.tags.len()).unwrap_or(0);
    let author = details
        .as_ref()
        .and_then(|manga| manga.author.clone())
        .unwrap_or_else(|| "unknown".to_string());

    let initial: Vec<Card> = parse_list(HOME_FIXTURE).iter().take(20).map(card).collect();
    ui.set_browse(ModelRc::from(Rc::new(VecModel::from(initial))));
    ui.set_related(ModelRc::from(Rc::new(VecModel::from(related))));
    ui.set_page_label(format!("{page_count} pages").into());
    ui.set_selected_subtitle(
        format!("{author} · {tags} tags · {page_count} pages · nhentai.xxx").into(),
    );

    // Live browse: fetch the first page and all covers, then swap the model.
    {
        let weak = ui.as_weak();
        runtime().spawn(async move {
            let Ok(source) = NhentaiXxx::new() else {
                return;
            };
            let Ok(popular) = source.popular(1).await else {
                return;
            };
            let covers =
                futures::future::join_all(popular.iter().take(20).map(|manga| async move {
                    match manga.cover.as_deref() {
                        Some(url) => load_cover(url).await,
                        None => None,
                    }
                }))
                .await;
            let cards: Vec<CardData> = popular
                .iter()
                .take(20)
                .zip(covers)
                .map(|(manga, cover)| card_data(manga, cover))
                .collect();
            let _ = slint::invoke_from_event_loop(move || {
                if let Some(ui) = weak.upgrade() {
                    let cards: Vec<Card> = cards.into_iter().map(CardData::into_card).collect();
                    ui.set_browse(ModelRc::from(Rc::new(VecModel::from(cards))));
                }
            });
        });
    }

    {
        let weak = ui.as_weak();
        let generation = generation.clone();
        let inflight = inflight.clone();
        ui.on_picked(move |id| {
            let gen = generation.fetch_add(1, Ordering::SeqCst) + 1;
            let Some(ui) = weak.upgrade() else {
                return;
            };
            if let Some(card) = find_card(&ui, &id) {
                ui.set_selected_title(card.title.clone());
                ui.set_selected_subtitle(card.subtitle.clone());
                ui.set_selected_cover(card.cover.clone());
            }
            ui.set_detail(true);
            ui.set_reader(false);
            ui.set_pages_ready(false);
            ui.set_page_urls(ModelRc::from(Rc::new(VecModel::from(Vec::<
                slint::SharedString,
            >::new()))));
            ui.set_page_images(ModelRc::from(Rc::new(VecModel::from(Vec::<Image>::new()))));
            ui.set_page_loaded(ModelRc::from(Rc::new(VecModel::from(Vec::<bool>::new()))));
            ui.set_page_aspects(ModelRc::from(Rc::new(VecModel::from(Vec::<f32>::new()))));
            ui.set_page_count(0);
            ui.set_page_label("".into());
            spawn_detail(
                id.to_string(),
                weak.clone(),
                inflight.clone(),
                generation.clone(),
                gen,
            );
        });
    }

    {
        let weak = ui.as_weak();
        ui.on_back(move || {
            if let Some(ui) = weak.upgrade() {
                ui.set_detail(false);
                ui.set_reader(false);
            }
        });
    }

    {
        let weak = ui.as_weak();
        let inflight = inflight.clone();
        let generation = generation.clone();
        ui.on_read(move || {
            if let Some(ui) = weak.upgrade() {
                ui.set_reader(true);
                request_pages(&ui, &inflight, &generation, 0, 0, INITIAL_PAGES);
            }
        });
    }

    {
        let weak = ui.as_weak();
        let inflight = inflight.clone();
        let generation = generation.clone();
        ui.on_ensure_pages(move |content_y, visible_height, slot_width| {
            let Some(ui) = weak.upgrade() else {
                return;
            };
            if !ui.get_reader() || slot_width <= 1.0 {
                return;
            }
            let (first, visible, last) = page_window(&ui, content_y, visible_height, slot_width);
            request_pages(&ui, &inflight, &generation, first, visible, last);
        });
    }

    ui
}

#[cfg(target_os = "android")]
#[no_mangle]
#[allow(improper_ctypes_definitions)]
pub extern "C" fn android_main(app: slint::android::AndroidApp) {
    slint::android::init(app).expect("init Slint Android backend");
    build().run().expect("run Yomu");
}
