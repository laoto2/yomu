use yomu_core::nhentai::{parse_details, parse_list, parse_pages, parse_related};

const HOME: &str = include_str!("fixtures/home.html");
const GALLERY: &str = include_str!("fixtures/gallery.html");

#[test]
fn home_has_popular_items() {
    let list = parse_list(HOME);
    assert!(list.len() >= 10, "got {} items", list.len());
    assert!(list
        .iter()
        .all(|m| m.url.starts_with("https://nhentai.xxx/g/")));
    assert!(list.iter().all(|m| !m.title.is_empty()));
    assert!(list.iter().all(|m| m.cover.is_some()));
}

#[test]
fn details_reads_title_tags_and_cover() {
    let manga = parse_details(GALLERY).expect("details");
    assert_eq!(manga.id, "718181");
    assert!(manga.title.contains("My Sex Life in the Capital"));
    assert!(manga.tags.iter().any(|t| t == "big breasts"));
    assert!(manga.tags.iter().any(|t| t == "sole male"));
    assert!(manga.cover.as_deref().unwrap_or("").ends_with("/cover.jpg"));
    assert_eq!(manga.url, "https://nhentai.xxx/g/718181/");
}

#[test]
fn pages_come_from_the_embedded_json() {
    let pages = parse_pages(GALLERY).expect("pages");
    assert_eq!(pages.len(), 65);
    assert_eq!(pages[0].index, 1);
    assert_eq!(
        pages[0].image_url,
        "https://i5.nhentaimg.com/018/l59ipewx4t/1.webp"
    );
    assert_eq!(pages[64].index, 65);
    assert_eq!(
        pages[64].image_url,
        "https://i5.nhentaimg.com/018/l59ipewx4t/65.webp"
    );
    assert_eq!(pages[0].url, "https://nhentai.xxx/g/718181/1/");
}

#[test]
fn related_block_is_deduped_and_excludes_self() {
    let related = parse_related(GALLERY);
    assert!(!related.is_empty(), "no related items");
    assert!(related.len() <= 10);
    let mut urls: Vec<_> = related.iter().map(|m| m.url.as_str()).collect();
    urls.sort_unstable();
    urls.dedup();
    assert_eq!(urls.len(), related.len());
    assert!(!related.iter().any(|m| m.id == "718181"));
}
