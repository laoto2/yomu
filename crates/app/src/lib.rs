//! Slint shell wired to the real engine fixtures.
//!
//! The browse, detail and related data come from the nhentai.xxx parser, not
//! hand-written cards. Network loading and page images are the next slice.

use std::rc::Rc;

use slint::{Color, ModelRc, VecModel};
use yomu_core::nhentai::{parse_details, parse_list, parse_pages, parse_related};
use yomu_core::Manga;

slint::include_modules!();

const HOME_FIXTURE: &str = include_str!("../../core/tests/fixtures/home.html");
const GALLERY_FIXTURE: &str = include_str!("../../core/tests/fixtures/gallery.html");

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

fn card(manga: &Manga) -> Card {
    let subtitle = match manga.author.as_deref() {
        Some(author) => format!("#{} · {}", manga.id, author),
        None => format!("#{} · nhentai.xxx", manga.id),
    };
    Card {
        title: manga.title.clone().into(),
        subtitle: subtitle.into(),
        tint: tint_for(&manga.id),
    }
}

pub fn build() -> MainWindow {
    let ui = MainWindow::new().expect("create window");

    let popular = parse_list(HOME_FIXTURE);
    let browse: Vec<Card> = popular.iter().take(20).map(card).collect();

    let details = parse_details(GALLERY_FIXTURE).ok();
    let related: Vec<Card> = parse_related(GALLERY_FIXTURE).iter().map(card).collect();

    let page_count = parse_pages(GALLERY_FIXTURE)
        .map(|pages| pages.len())
        .unwrap_or(0);
    let tags = details.as_ref().map(|m| m.tags.len()).unwrap_or(0);
    let author = details
        .as_ref()
        .and_then(|m| m.author.clone())
        .unwrap_or_else(|| "unknown".to_string());
    let meta = format!("{author} · {tags} tags · {page_count} pages · nhentai.xxx");

    ui.set_browse(ModelRc::from(Rc::new(VecModel::from(browse.clone()))));
    ui.set_related(ModelRc::from(Rc::new(VecModel::from(related))));
    ui.set_page_label(format!("{page_count} pages").into());

    let weak = ui.as_weak();
    let browse = Rc::new(browse);
    let meta = Rc::new(meta);
    ui.on_picked(move |title| {
        if let Some(ui) = weak.upgrade() {
            let card = browse.iter().find(|card| card.title == title);
            if let Some(card) = card {
                ui.set_selected_title(card.title.clone());
            } else {
                ui.set_selected_title(title);
            }
            ui.set_selected_subtitle((*meta).clone().into());
            ui.set_detail(true);
            ui.set_reader(false);
        }
    });

    let weak = ui.as_weak();
    ui.on_back(move || {
        if let Some(ui) = weak.upgrade() {
            ui.set_detail(false);
            ui.set_reader(false);
        }
    });

    let weak = ui.as_weak();
    ui.on_read(move || {
        if let Some(ui) = weak.upgrade() {
            ui.set_reader(true);
        }
    });

    ui
}

#[cfg(target_os = "android")]
#[no_mangle]
#[allow(improper_ctypes_definitions)]
pub extern "C" fn android_main(app: slint::android::AndroidApp) {
    slint::android::init(app).expect("init Slint Android backend");
    build().run().expect("run Yomu");
}
