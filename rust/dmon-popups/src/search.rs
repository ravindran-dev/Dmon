//! Ranked search and file listing, shared by the launcher and the hub.
use gtk::glib::{self, translate::*};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Item {
    pub id: String,
    pub title: String,
    pub description: String,
    pub icon: String,
    pub tone: String,
    pub keywords: String,
}

impl Item {
    pub fn new(id: &str, title: &str, description: &str, icon: &str, tone: &str, keywords: &str) -> Self {
        let s = String::from;
        Self {
            id: s(id), title: s(title), description: s(description), icon: s(icon), tone: s(tone), keywords: s(keywords),
        }
    }
}

/// Case-folded, with accents removed.
pub fn normalized(text: &str) -> String {
    // SAFETY: plain GLib string functions on valid UTF-8; both results are owned.
    unsafe {
        let folded: glib::GString = from_glib_full(glib::ffi::g_utf8_casefold(text.to_glib_none().0, -1));
        let split: Option<glib::GString> =
            from_glib_full(glib::ffi::g_utf8_normalize(folded.to_glib_none().0, -1, glib::ffi::G_NORMALIZE_ALL));
        let split = split.map_or_else(|| folded.to_string(), |s| s.to_string());
        split.chars().filter(|c| glib::ffi::g_unichar_combining_class(*c as u32) == 0).collect()
    }
}

fn score(term: &str, title: &str, details: &str) -> Option<usize> {
    if term == title {
        return Some(0);
    }
    if let Some(at) = title.find(term) {
        return Some(if at == 0 { 10 } else { 20 + title[..at].chars().count() });
    }
    if details.contains(term) {
        return Some(48);
    }
    // letters in order, wherever they are
    let chars: Vec<char> = title.chars().collect();
    let (mut start, mut end) = (None, 0);
    for c in term.chars() {
        let at = end + chars.get(end..)?.iter().position(|t| *t == c)?;
        start.get_or_insert(at);
        end = at + 1;
    }
    let start = start?;
    Some(64 + (end - start - term.chars().count()) + start)
}

pub fn search<'a>(items: impl IntoIterator<Item = &'a Item>, query: &str, limit: usize) -> Vec<Item> {
    let query = normalized(query);
    let terms: Vec<&str> = query.split_whitespace().collect();
    let mut ranked: Vec<(usize, String, &Item)> = items
        .into_iter()
        .filter_map(|item| {
            let title = normalized(&item.title);
            let details = normalized(&format!("{} {} {}", item.description, item.keywords, item.id));
            let total = terms.iter().map(|t| score(t, &title, &details)).sum::<Option<usize>>()?;
            Some((total, title, item))
        })
        .collect();
    ranked.sort_by(|a, b| (a.0, &a.1, &a.2.id).cmp(&(b.0, &b.1, &b.2.id)));
    ranked.into_iter().take(limit).map(|r| r.2.clone()).collect()
}

/// True when every word appears as typed, not merely as scattered letters.
pub fn contains(item: &Item, query: &str) -> bool {
    let text = normalized(&format!("{} {} {}", item.title, item.description, item.keywords));
    normalized(query).split_whitespace().all(|w| text.contains(w))
}

pub const FOLDERS: [&str; 6] = ["Documents", "Downloads", "Pictures", "Desktop", "Videos", "Music"];

/// Files under the user's folders, three levels deep, hidden ones skipped.
pub fn user_files(home: &Path, folders: &[&str], limit: usize) -> Vec<PathBuf> {
    fn walk(dir: &Path, depth: usize, found: &mut Vec<PathBuf>, limit: usize) {
        let mut below = Vec::new();
        for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            if entry.file_name().as_encoded_bytes().starts_with(b".") {
                continue;
            }
            if entry.path().is_dir() {
                // like os.walk: links to folders are neither listed nor followed
                if entry.file_type().is_ok_and(|t| t.is_dir()) {
                    below.push(entry.path());
                }
            } else {
                found.push(entry.path());
            }
        }
        if depth < 2 {
            for dir in below {
                if found.len() >= limit {
                    return;
                }
                walk(&dir, depth + 1, found, limit);
            }
        }
    }
    let mut found = Vec::new();
    for folder in folders {
        walk(&home.join(folder), 0, &mut found, limit);
        if found.len() >= limit {
            break;
        }
    }
    found.truncate(limit);
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranks_exact_prefix_inside_keyword_then_scattered() {
        let item = |t: &str, k: &str| Item::new(t, t, "", "", "", k);
        let items = [item("Mozilla Café", ""), item("Files", "cafe"), item("Cafe", ""), item("Cafeteria", ""), item("Clean a Fine Egg", ""), item("Zed", "")];
        let found: Vec<String> = search(&items, "CAFÉ", 9).into_iter().map(|i| i.title).collect();
        assert_eq!(found, ["Cafe", "Cafeteria", "Mozilla Café", "Files", "Clean a Fine Egg"]);
        assert!(contains(&items[0], "cafe moz") && !contains(&items[4], "cafe"));
    }

    #[test]
    fn lists_three_levels_without_hidden_files() {
        let home = std::env::temp_dir().join(format!("dmon-files-test-{}", std::process::id()));
        std::fs::create_dir_all(home.join("Documents/a/b/c")).unwrap();
        std::fs::create_dir_all(home.join("Documents/.secret")).unwrap();
        for f in ["one", "a/two", "a/b/three", "a/b/c/four", ".hidden", ".secret/five"] {
            std::fs::write(home.join("Documents").join(f), "").unwrap();
        }
        let mut names: Vec<_> = user_files(&home, &FOLDERS, 100)
            .iter().map(|p| p.file_name().unwrap().to_string_lossy().into_owned()).collect();
        std::fs::remove_dir_all(&home).unwrap();
        names.sort();
        assert_eq!(names, ["one", "three", "two"]);
    }
}
