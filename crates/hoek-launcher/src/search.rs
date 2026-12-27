use std::collections::BTreeMap;
use std::path::PathBuf;

/// Keep the executable identity separate from (untrusted, display-only) labels.
#[derive(Clone)]
pub struct Entry {
    pub label: String,
    pub path: PathBuf,
    key: String,
    group: String,
    initials: String,
}

impl Entry {
    pub fn new(label: String, group: String, path: PathBuf) -> Self {
        let key = label.to_lowercase();
        let initials = key.split(|c: char| !c.is_alphanumeric())
            .filter_map(|word| word.chars().next()).collect();
        Self {
            key,
            initials,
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

/// A bounded subsequence score, favoring contiguous characters and short gaps.
/// Tokens shorter than three characters and punctuation are never fuzzed.
/// Accept typing "vscode" or "vsc" for "Visual Studio Code", but not random
/// distant letters in lengthy shortcut names.
fn fuzzy_score(entry: &Entry, token: &str) -> Option<usize> {
    let len = token.chars().count();
    if len < 3 || !token.chars().all(char::is_alphanumeric) {
        return None;
    }
    if entry.initials.starts_with(token) {
        return Some(entry.initials.chars().count().saturating_sub(len));
    }
    let mut wanted = token.chars();
    let mut current = wanted.next()?;
    let mut first = None;
    for (index, ch) in entry.key.chars().enumerate() {
        if ch != current { continue; }
        let start = *first.get_or_insert(index);
        if let Some(next) = wanted.next() {
            current = next;
        } else {
            let gaps = index + 1 - start - len;
            if gaps <= len * 2 + 2 && start <= 12 {
                return Some(8 + gaps * 2 + start);
            }
            return None;
        }
    }
    None
}

/// Rank exact/prefix, all-token direct name/folder matches, then bounded
/// acronym/subsequence matches. Stable tie-breaks are independent of scan order.
pub fn filter(entries: &[Entry], input: &str, limit: usize) -> Vec<usize> {
    if limit == 0 { return Vec::new(); }
    let query = input.trim().to_lowercase();
    let tokens: Vec<_> = query.split_whitespace().collect();
    let mut hits = Vec::new();
    for (i, entry) in entries.iter().enumerate() {
        let rank = if tokens.is_empty() || entry.key == query {
            (0, 0)
        } else if entry.key.starts_with(&query) {
            (1, 0)
        } else if tokens.iter().all(|t| entry.key.contains(t)) {
            (2, 0)
        } else if tokens.iter().all(|t| entry.key.contains(t) || entry.group.contains(t)) {
            (3, 0)
        } else {
            let mut score = 0usize;
            let mut matches = true;
            for token in &tokens {
                if entry.key.contains(token) { continue; }
                if entry.group.contains(token) { score += 12; continue; }
                if let Some(n) = fuzzy_score(entry, token) { score += n; }
                else { matches = false; break; }
            }
            if !matches { continue; }
            (4, score)
        };
        hits.push((rank, &entry.key, &entry.group, &entry.path, i));
    }
    if hits.len() > limit {
        hits.select_nth_unstable(limit);
        hits.truncate(limit);
    }
    hits.sort_unstable();
    hits.into_iter().map(|h| h.4).collect()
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
    fn fuzzy_direct_matches_first_and_acronyms() {
        let apps = [app("Visual Studio Code", ""), app("VSC Viewer", ""), app("Video Sync Console", ""), app("V Z C", "")];
        assert_eq!(filter(&apps, "vsc", 20)[0], 1);
        assert!(filter(&apps, "vscode", 20).contains(&0));
        assert!(filter(&apps, "vsc", 20).contains(&2));
        assert!(!filter(&apps, "vsc", 20).contains(&3));
        assert!(filter(&apps, "vc", 20).is_empty());
    }
    #[test]
    fn fuzzy_rejects_long_gappy_and_punctuation_queries() {
        let apps = [app("a12345678901234567890b12345678901234567890c", ""), app("foo bar baz", "")];
        assert!(filter(&apps, "abc", 20).is_empty());
        assert!(filter(&apps, "f/b", 20).is_empty());
        assert_eq!(filter(&apps, "fbb", 20), [1]);
    }
    #[test]
    fn empty_query_is_bounded_and_sorted() {
        let apps = [app("Z", ""), app("A", "")];
        assert_eq!(filter(&apps, "  ", 8), [1, 0]);
        assert!(filter(&apps, "", 0).is_empty());
        assert_eq!(apps[0].label, "Z");
    }
}
