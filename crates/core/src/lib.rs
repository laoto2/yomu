//! Yomu engine: sources, models and the recommendation merge.
//!
//! The engine is UI-agnostic and runtime-agnostic. The CLI and the Slint app
//! both depend on it.

pub mod model;
pub mod nhentai;
pub mod related;
pub mod source;

pub use model::{Chapter, Manga, Page};
pub use nhentai::NhentaiXxx;
pub use related::merge_unique;
pub use source::Source;
