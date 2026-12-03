//! Slint shell. The engine is wired in a later slice; this build proves the
//! navigation and the reader/related layout on desktop and Android.

use std::rc::Rc;

use slint::{Color, ModelRc, VecModel};

slint::include_modules!();

fn card(title: &str, subtitle: &str, rgb: (u8, u8, u8)) -> Card {
    Card {
        title: title.into(),
        subtitle: subtitle.into(),
        tint: Color::from_rgb_u8(rgb.0, rgb.1, rgb.2),
    }
}

pub fn build() -> MainWindow {
    let ui = MainWindow::new().expect("create window");

    let browse = vec![
        card(
            "My Sex Life in the Capital",
            "Hakutamayu · 65 pages",
            (88, 44, 62),
        ),
        card(
            "The Quiet Afternoon",
            "Studio Kaze · 24 pages",
            (38, 74, 92),
        ),
        card("Blue Hour", "Aoi · 34 pages", (54, 52, 110)),
        card("Sunday Routine", "Mochi · 18 pages", (92, 62, 38)),
        card("Night Shift", "Kuro · 42 pages", (44, 44, 52)),
        card("Summer Static", "Nami · 29 pages", (30, 88, 74)),
    ];
    let related = vec![
        card("Double Boss Arc", "same tags", (88, 44, 62)),
        card("Seieki Kensa", "same artist", (54, 52, 110)),
        card("Ore no Joukyou", "same group", (38, 74, 92)),
        card("Kensa Hen 3", "tag fill", (92, 62, 38)),
        card("Night Shift", "random", (44, 44, 52)),
    ];

    ui.set_browse(ModelRc::from(Rc::new(VecModel::from(browse))));
    ui.set_related(ModelRc::from(Rc::new(VecModel::from(related))));

    let weak = ui.as_weak();
    ui.on_picked(move |title| {
        if let Some(ui) = weak.upgrade() {
            ui.set_selected_title(title);
            ui.set_selected_subtitle(
                "Engine slice: nhentai.xxx details, 65 pages, More Like This + tag fill. UI is wired next."
                    .into(),
            );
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
pub extern "C" fn android_main(app: slint::android::AndroidApp) {
    slint::android::init(app).expect("init Slint Android backend");
    build().run().expect("run Yomu");
}
