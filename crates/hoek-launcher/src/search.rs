use std::collections::BTreeMap;
use std::path::PathBuf;

/// Keep the executable identity separate from (untrusted, display-only) labels.
pub struct Entry {
    pub label: String,
    pub path: PathBuf,
    key: String,
    group: String,
}

impl Entry {
    pub fn new(label: String, group: String, path: PathBuf) -> Self {
        Self {
            key: label.to_lowercase(),
            label,
            group: group.to_lowercase(),
            path,
        }
    }
}

/// Windows often has the same shortcut name in several programs' folders. Never
/// silently collapse those different destinations into one executable.
pub fn distinguish_duplicates(entries: &mut [Entry]) {
    let mut counts = BTreeMap::<String, usize>::new();
    for entry in entries.iter() {
        *counts.entry(entry.key.clone()).or_default() += 1;
    }
    for entry in entries {
        if counts.get(&entry.key).copied().unwrap_or(0) > 1 {
            if let Some(parent) = entry.path.parent() {
                entry.label = format!("{}  ·  {}", entry.label, parent.display());
            }
        }
    }
}

/// Rank exact/prefix matches first, then all-token matches in name and folder.
/// Lower score is better. Results are stable regardless of file-system enumeration order.
pub fn filter(entries: &[Entry], input: &str, limit: usize) -> Vec<usize> {
    let query = input.trim().to_lowercase();
    let tokens: Vec<_> = query.split_whitespace().collect();
    let mut hits = Vec::new();
    for (i, entry) in entries.iter().enumerate() {
        let rank = if tokens.is_empty() || entry.key == query {
            0
        } else if entry.key.starts_with(&query) {
            1
        } else if tokens.iter().all(|t| entry.key.contains(t)) {
            2
        } else if tokens.iter().all(|t| entry.key.contains(t) || entry.group.contains(t)) {
            3
        } else {
            continue;
        };
        hits.push((rank, &entry.key, &entry.group, &entry.path, i));
    }
    if hits.len() > limit {
        hits.select_nth_unstable(limit);
        hits.truncate(limit);
    }
    hits.sort_unstable();
    hits.into_iter().take(limit).map(|h| h.4).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    fn app(name: &str, folder: &str) -> Entry {
        Entry::new(name.into(), folder.into(), PathBuf::from(folder).join(format!("{name}.lnk")))
    }
    #[test]
    fn exact_then_prefix_then_match_then_folder() {
        let apps = [app("Tools", "Edge utilities"), app("Edge Dev", ""), app("MS Edge", ""), app("Edge", "")];
        assert_eq!(filter(&apps, "  EdGe ", 20), [3, 1, 2, 0]);
        assert_eq!(filter(&apps, "EdGe", 2), [3, 1]);
    }
    #[test]
    fn multi_token_local_alphabet_and_no_match() {
        let apps = [app("Настройки", "Система"), app("Системный монитор", "")];
        assert_eq!(filter(&apps, "СИСТ НАСТ", 10), [0]);
        assert!(filter(&apps, "cmd /c echo", 10).is_empty());
    }
    #[test]
    fn ambiguous_shortcuts_show_their_distinct_locations() {
        let mut apps = [app("Tools", "Program A"), app("TOOLS", "Program B"), app("Reader", "")];
        distinguish_duplicates(&mut apps);
        assert!(apps[0].label.contains("Program A"));
        assert!(apps[1].label.contains("Program B"));
        assert_eq!(apps[2].label, "Reader");
        assert_eq!(filter(&apps, "tools", 2), [0,1]);
    }
    #[test]
    fn empty_query_is_bounded_and_sorted() {
        let apps = [app("Z", ""), app("A", "")];
        assert_eq!(filter(&apps, "  ", 8), [1, 0]);
        assert!(filter(&apps, "", 0).is_empty());
        assert_eq!(apps[0].label, "Z");
    }
}
