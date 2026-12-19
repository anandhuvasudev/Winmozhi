use crate::learned_store::LearnedStore;
use crate::mozhi_parser::SimpleMozhiParser;
use crate::offline_engine::FstOfflineEngine;
use crate::online_engine::GoogleOnlineEngine;
use std::sync::Arc;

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

        // 1. Learned user vocabulary (lock-free RAM: exact + prefix + phonetic skeleton)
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