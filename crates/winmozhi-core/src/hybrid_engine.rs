use crate::history_db::SqliteHistoryDatabase;
use crate::mozhi_parser::SimpleMozhiParser;
use crate::offline_engine::TrieOfflineEngine;
use crate::online_engine::GoogleOnlineEngine;
use std::sync::Arc;

pub struct HybridTransliterationEngine {
    pub offline: Arc<TrieOfflineEngine>,
    pub online: Arc<GoogleOnlineEngine>,
    pub history: Arc<SqliteHistoryDatabase>,
}

impl HybridTransliterationEngine {
    pub fn new(
        offline: Arc<TrieOfflineEngine>,
        online: Arc<GoogleOnlineEngine>,
        history: Arc<SqliteHistoryDatabase>,
    ) -> Self {
        Self {
            offline,
            online,
            history,
        }
    }

    /// Instant local suggestions (History DB + Offline Trie/Corpus + SimpleMozhiParser).
    pub fn get_instant_suggestions(&self, manglish: &str) -> Vec<String> {
        let trimmed = manglish.trim();
        if trimmed.is_empty() {
            return Vec::new();
        }

        let mut results: Vec<String> = Vec::with_capacity(7);

        // 1. User learned history first
        for w in self.history.find_suggestions(trimmed, 4) {
            push_unique(&mut results, w);
        }

        // 2. Offline corpus/Trie
        for w in self.offline.find_suggestions(trimmed, 5) {
            if results.len() >= 7 {
                break;
            }
            push_unique(&mut results, w);
        }

        // 3. Phonetic Mozhi parser fallback
        let parsed = SimpleMozhiParser::parse(trimmed);
        if !parsed.is_empty() && results.len() < 7 {
            push_unique(&mut results, parsed);
        }

        results
    }

    pub fn get_online_suggestions(&self, manglish: &str) -> Vec<String> {
        self.online.get_suggestions(manglish)
    }

    /// Mirrors PopupViewModel.MergeSuggestionsAsync
    pub fn merge_suggestions(
        instant: &[String],
        online: &[String],
        original_manglish: &str,
    ) -> Vec<String> {
        let mut result: Vec<String> = Vec::with_capacity(7);

        if instant.len() > 1 {
            result.push(instant[0].clone());
        }

        for word in online {
            if result.len() >= 7 {
                break;
            }
            push_unique(&mut result, word.clone());
        }

        if !original_manglish.is_empty() {
            push_unique(&mut result, original_manglish.to_string());
        }

        result
    }
}

fn push_unique(list: &mut Vec<String>, candidate: String) {
    if !list.iter().any(|w| w.eq_ignore_ascii_case(&candidate)) {
        list.push(candidate);
    }
}