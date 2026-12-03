//! Domain types shared by every source and by the app.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manga {
    pub source: String,
    pub id: String,
    pub url: String,
    pub title: String,
    pub cover: Option<String>,
    pub author: Option<String>,
    pub tags: Vec<String>,
    pub description: Option<String>,
}

impl Manga {
    pub fn new(
        source: impl Into<String>,
        id: impl Into<String>,
        url: impl Into<String>,
        title: impl Into<String>,
    ) -> Self {
        Self {
            source: source.into(),
            id: id.into(),
            url: url.into(),
            title: title.into(),
            cover: None,
            author: None,
            tags: Vec::new(),
            description: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Chapter {
    pub id: String,
    pub url: String,
    pub title: String,
    pub number: f32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Page {
    pub index: u32,
    pub url: String,
    pub image_url: String,
}
