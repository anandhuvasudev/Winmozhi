pub mod fml_converter;
pub mod hybrid_engine;
pub mod learned_store;
pub mod models;
pub mod mozhi_parser;
pub mod offline_engine;
pub mod online_engine;
pub mod phonetic;

pub use fml_converter::FmlConverter;
pub use hybrid_engine::HybridTransliterationEngine;
pub use learned_store::LearnedStore;
pub use models::{app_data_dir, LocalPreferences};
pub use mozhi_parser::SimpleMozhiParser;
pub use offline_engine::FstOfflineEngine;
pub use online_engine::GoogleOnlineEngine;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::online_engine::parse_google_input_tools_json;
    use std::sync::Arc;

    #[test]
    fn mozhi_parser_handles_shortcuts_and_phonetic() {
        assert_eq!(SimpleMozhiParser::parse("njan"), "ഞാൻ");
        assert_eq!(SimpleMozhiParser::parse("malayalam"), "മലയാളം");
        assert_eq!(SimpleMozhiParser::parse("sukhamano"), "സുഖമാണോ");
        assert_eq!(SimpleMozhiParser::parse("namaskaaram"), "നമസ്കാരം");
        assert_eq!(SimpleMozhiParser::parse("vidya"), "വിദ്യ");
    }

    #[test]
    fn learned_store_learns_prefix_and_phonetic_variants() {
        let store = LearnedStore::open_in_memory();
        store.record_selection("thiruvananthapuram", "തിരുവനന്തപുരം", false);
        store.record_selection("sughamano", "സുഖമാണോ", true);

        // Prefix retrieval after typing just 5 letters
        assert_eq!(
            store.find_suggestions("thiru", 5).first().map(String::as_str),
            Some("തിരുവനന്തപുരം")
        );
        // Phonetic skeleton retrieves spelling variant
        assert_eq!(
            store.find_suggestions("sukhamano", 5).first().map(String::as_str),
            Some("സുഖമാണോ")
        );

        store.clear_history();
        assert!(store.find_suggestions("thiru", 5).is_empty());
    }

    #[test]
    fn fst_offline_corpus_handles_exact_and_fuzzy() {
        let engine = FstOfflineEngine::new();
        assert!(!engine.find_suggestions("malayalam", 5).is_empty());
        // Fuzzy distance-1 typo tolerance
        assert!(!engine.find_suggestions("malaylam", 5).is_empty());
    }

    #[test]
    fn google_json_parser_works() {
        let sample = r#"["SUCCESS",[["njan",["ഞാൻ","ഞാന്"]]]]"#;
        assert_eq!(parse_google_input_tools_json(sample), vec!["ഞാൻ", "ഞാന്"]);
    }

    #[test]
    fn hybrid_engine_works() {
        let offline = Arc::new(FstOfflineEngine::new());
        let online = Arc::new(GoogleOnlineEngine::new());
        let learned = Arc::new(LearnedStore::open_in_memory());
        let hybrid = HybridTransliterationEngine::new(offline, online, learned);
        assert!(!hybrid.get_instant_suggestions("njan").is_empty());
    }
}

#[cfg(test)]
mod corpus_index;
