//! Small JSON store for the library, reading history and reader settings.
//!
//! One file, written whole on every change: the data is a few kilobytes and a
//! torn write is worse than a slow one. Unknown fields survive because the
//! structs carry `#[serde(default)]`.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Entry {
    pub id: String,
    pub title: String,
    pub author: String,
    pub cover_url: String,
    pub pages: usize,
    pub added_at: i64,
    pub last_page: usize,
    pub read_at: i64,
    pub checked_at: i64,
    pub new_pages: bool,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// 0 = vertical webtoon, 1 = paged LTR, 2 = paged RTL.
    pub reader_mode: i32,
    /// 0 = fit width, 1 = fit screen (paged modes only).
    pub fit_mode: i32,
    pub save_history: bool,
    pub tab: i32,
    /// Browse shelves render as compact rows instead of a cover grid.
    pub list_mode: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            reader_mode: 0,
            fit_mode: 0,
            save_history: true,
            tab: 0,
            list_mode: false,
        }
    }
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Store {
    pub library: Vec<Entry>,
    pub history: Vec<Entry>,
    pub settings: Settings,
}

impl Store {
    pub fn load() -> Self {
        let path = data_file();
        let Ok(raw) = std::fs::read_to_string(&path) else {
            return Self::default();
        };
        serde_json::from_str(&raw).unwrap_or_default()
    }

    pub fn save(&self) {
        let path = data_file();
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let Ok(json) = serde_json::to_string_pretty(self) else {
            return;
        };
        let tmp = path.with_extension("json.tmp");
        if std::fs::write(&tmp, json).is_ok() {
            let _ = std::fs::rename(&tmp, &path);
        }
    }

    pub fn library_entry(&self, id: &str) -> Option<&Entry> {
        self.library.iter().find(|entry| entry.id == id)
    }

    pub fn history_entry(&self, id: &str) -> Option<&Entry> {
        self.history.iter().find(|entry| entry.id == id)
    }

    pub fn in_library(&self, id: &str) -> bool {
        self.library_entry(id).is_some()
    }

    /// Add or remove a title. Returns the new membership state.
    pub fn toggle_library(&mut self, entry: Entry) -> bool {
        if let Some(pos) = self.library.iter().position(|item| item.id == entry.id) {
            self.library.remove(pos);
            false
        } else {
            self.library.insert(0, entry);
            true
        }
    }

    /// Newest read first, one row per gallery. Keeps the furthest page so a
    /// re-open resumes where the reader stopped.
    pub fn touch_history(&mut self, entry: Entry) {
        let last_page = self
            .history
            .iter()
            .find(|item| item.id == entry.id)
            .map(|item| item.last_page)
            .unwrap_or(0);
        self.history.retain(|item| item.id != entry.id);
        let mut entry = entry;
        entry.last_page = entry.last_page.max(last_page);
        self.history.insert(0, entry);
        if self.history.len() > 200 {
            self.history.truncate(200);
        }
    }

    pub fn set_progress(&mut self, id: &str, page: usize) {
        let now = now();
        if let Some(entry) = self.history.iter_mut().find(|item| item.id == id) {
            entry.last_page = page;
            entry.read_at = now;
        }
        if let Some(entry) = self.library.iter_mut().find(|item| item.id == id) {
            entry.last_page = page;
        }
    }
}

pub fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

pub fn data_file() -> PathBuf {
    data_dir().join("yomu.json")
}

fn data_dir() -> PathBuf {
    #[cfg(target_os = "android")]
    if let Some(dir) = crate::android_data_dir() {
        return dir;
    }
    if let Ok(dir) = std::env::var("YOMU_DATA_DIR") {
        return PathBuf::from(dir);
    }
    if let Ok(appdata) = std::env::var("APPDATA") {
        return PathBuf::from(appdata).join("yomu");
    }
    if let Ok(home) = std::env::var("HOME") {
        return PathBuf::from(home).join(".local/share/yomu");
    }
    PathBuf::from(".")
}
