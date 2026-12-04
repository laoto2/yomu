use anyhow::Result;
use async_trait::async_trait;

use crate::model::{Chapter, Manga, Page};

/// A content provider. The app only talks to this trait, so a source can be
/// swapped without touching the UI or the library.
#[async_trait]
pub trait Source: Send + Sync {
    fn id(&self) -> &'static str;
    fn name(&self) -> &'static str;

    async fn popular(&self, page: u32) -> Result<Vec<Manga>>;
    /// Newest uploads, a separate feed from popular.
    async fn latest(&self, page: u32) -> Result<Vec<Manga>>;
    /// One gallery picked by the source.
    async fn random(&self) -> Result<Manga>;
    async fn search(&self, query: &str, page: u32) -> Result<Vec<Manga>>;

    async fn details(&self, url: &str) -> Result<Manga>;
    async fn chapters(&self, manga: &Manga) -> Result<Vec<Chapter>>;
    async fn pages(&self, chapter: &Chapter) -> Result<Vec<Page>>;

    /// Site recommendations, then tag-based fill. Callers cap and dedupe.
    async fn related(&self, manga: &Manga) -> Result<Vec<Manga>>;
}
