use std::collections::HashSet;

use crate::model::Manga;

/// Merge a site's recommendations with tag-search fill, preserving order,
/// dropping the current title and duplicates, and stopping at `cap`.
pub fn merge_unique(
    primary: Vec<Manga>,
    extra: Vec<Manga>,
    cap: usize,
    current_url: &str,
) -> Vec<Manga> {
    let mut seen = HashSet::new();
    let mut out = Vec::with_capacity(cap.min(primary.len() + extra.len()));

    for manga in primary.into_iter().chain(extra) {
        if manga.url == current_url {
            continue;
        }
        if seen.insert(manga.url.clone()) {
            out.push(manga);
            if out.len() == cap {
                break;
            }
        }
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn manga(id: &str) -> Manga {
        Manga::new("test", id, format!("https://example.test/g/{id}/"), id)
    }

    #[test]
    fn drops_current_and_duplicates() {
        let primary = vec![manga("1"), manga("2"), manga("2")];
        let extra = vec![manga("3"), manga("1")];
        let out = merge_unique(primary, extra, 10, "https://example.test/g/1/");
        let ids: Vec<_> = out.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(ids, ["2", "3"]);
    }

    #[test]
    fn stops_at_cap() {
        let primary: Vec<_> = (0..30).map(|i| manga(&i.to_string())).collect();
        assert_eq!(merge_unique(primary, vec![], 20, "").len(), 20);
    }
}
