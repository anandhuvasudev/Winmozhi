use crate::learned_store::LearnedStore;
use crate::mozhi_parser::SimpleMozhiParser;
use crate::offline_engine::FstOfflineEngine;
use crate::online_engine::GoogleOnlineEngine;
use std::sync::Arc;
use std::borrow::Cow;

pub struct HybridTransliterationEngine {
    pub offline: Arc<FstOfflineEngine>,
    pub online: Arc<GoogleOnlineEngine>,
    pub learned: Arc<LearnedStore>,
}

impl HybridTransliterationEngine {
    pub fn new(
        offline: Arc<FstOfflineEngine>,
        online: Arc<GoogleOnlineEngine>,
        learned: Arc<LearnedStore>,
    ) -> Self {
        Self {
            offline,
            online,
            learned,
        }
    }

    pub fn get_instant_suggestions(&self, manglish: &str) -> Vec<String> {
        let trimmed = manglish.trim();
        if trimmed.is_empty() {
            return Vec::new();
        }

        let mut results: Vec<String> = Vec::with_capacity(7);

        // 1. Learned user vocabulary (in-memory index: exact + prefix + phonetic skeleton)
        for w in self.learned.find_suggestions(trimmed, 4) {
            push_unique(&mut results, w);
        }

        // 2. Embedded FST corpus (exact + prefix + skeleton + Levenshtein typo tolerance)
        for w in self.offline.find_suggestions(trimmed, 5) {
            if results.len() >= 7 {
                break;
            }
            push_unique(&mut results, w);
        }

        // 3. Upgraded SimpleMozhiParser shortcuts + variants
        for w in SimpleMozhiParser::parse_variants(trimmed) {
            if results.len() >= 7 {
                break;
            }
            push_unique(&mut results, w);
        }

        results
    }

    pub fn get_online_suggestions(&self, manglish: &str) -> Vec<String> {
        self.online.get_suggestions(manglish)
    }

    pub fn merge_suggestions(
        instant: &[String],
        online: &[String],
        original_manglish: &str,
    ) -> Vec<String> {
        let mut result: Vec<String> = Vec::with_capacity(7);

        if let Some(first) = instant.first() {
            push_unique(&mut result, first.clone());
        }

        for word in online {
            if result.len() >= 7 {
                break;
            }
            push_unique(&mut result, word.clone());
        }

        if !original_manglish.is_empty() && result.len() < 7 {
            push_unique(&mut result, original_manglish.to_string());
        }

        result
    }
}

fn normalize_malayalam_for_dedup(s: &str) -> Cow<'_, str> {
    // Most dictionary and online words are already in composed form.
    // Avoid three heap allocations for every comparison in that common case.
    if !s.contains("\u{0D46}\u{0D3E}") && !s.contains("\u{0D47}\u{0D3E}")
        && !s.contains("\u{0D46}\u{0D57}") {
        return Cow::Borrowed(s);
    }
    Cow::Owned(s.replace("\u{0D46}\u{0D3E}", "\u{0D4A}")
        .replace("\u{0D47}\u{0D3E}", "\u{0D4B}")
        .replace("\u{0D46}\u{0D57}", "\u{0D4C}"))
}

fn push_unique(list: &mut Vec<String>, candidate: String) {
    let norm = normalize_malayalam_for_dedup(&candidate);
    if !list
        .iter()
        .any(|w| normalize_malayalam_for_dedup(w).eq_ignore_ascii_case(&norm))
    {
        list.push(candidate);
    }
}
