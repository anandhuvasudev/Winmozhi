pub mod fml_converter;
pub mod history_db;
pub mod hybrid_engine;
pub mod models;
pub mod mozhi_parser;
pub mod offline_engine;
pub mod online_engine;

pub use fml_converter::FmlConverter;
pub use history_db::SqliteHistoryDatabase;
pub use hybrid_engine::HybridTransliterationEngine;
pub use models::{app_data_dir, LocalPreferences, UserDictionaryEntry};
pub use mozhi_parser::SimpleMozhiParser;
pub use offline_engine::TrieOfflineEngine;
pub use online_engine::GoogleOnlineEngine;

pub fn sqlite_smoke_test() -> rusqlite::Result<String> {
    let conn = rusqlite::Connection::open_in_memory()?;
    conn.query_row("SELECT sqlite_version()", [], |row| row.get(0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::online_engine::parse_google_input_tools_json;
    use std::sync::Arc;

    #[test]
    fn mozhi_parser_handles_core_words() {
        assert_eq!(SimpleMozhiParser::parse("njaan"), "ഞാൻ");
        assert_eq!(SimpleMozhiParser::parse("njan"), "ഞൻ");
        assert_eq!(SimpleMozhiParser::parse("avan"), "അവൻ");
        assert_eq!(SimpleMozhiParser::parse("amma"), "അമ്മ");
        assert_eq!(SimpleMozhiParser::parse("swantham"), "സ്വന്തം");
        assert_eq!(SimpleMozhiParser::parse("namaskaaram"), "നമസ്കാരം");
        assert_eq!(SimpleMozhiParser::parse("vidya"), "വിദ്യ");
        assert_eq!(SimpleMozhiParser::parse("kshamam"), "ക്ഷമം");
        assert_eq!(SimpleMozhiParser::parse("paal"), "പാൽ");
    }

    #[test]
    fn fml_and_ml_converter_reorders_visual_signs() {
        let ml = FmlConverter::convert_to_ml("കേരളം");
        assert!(!ml.is_empty());
        // 'േ' ('t') must appear before 'ക' ('I') in visual font output
        assert!(ml.starts_with('t'));

        let fml = FmlConverter::convert_to_fml("മലയാളം");
        assert!(!fml.is_empty());
    }

    #[test]
    fn history_db_learns_and_ranks_by_frequency() {
        let db = SqliteHistoryDatabase::open_in_memory().unwrap();
        db.update_word_frequency("njan", "ഞാൻ").unwrap();
        db.update_word_frequency("njan", "ഞാൻ").unwrap();
        db.update_word_frequency("njan", "ഞാന്").unwrap();

        let hits = db.find_suggestions("njan", 5);
        assert_eq!(hits.first().map(String::as_str), Some("ഞാൻ"));

        db.clear_history().unwrap();
        assert!(db.find_suggestions("njan", 5).is_empty());
    }

#[test]
    fn offline_corpus_engine_loads_and_queries() {
        let db_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../assets/OfflineCorpus.db");
        let conn = crate::offline_engine::open_corpus_for_test(&db_path).unwrap();

        let count: i64 = conn
            .query_row("SELECT COUNT(*) FROM Words", [], |r| r.get(0))
            .unwrap();
        println!("Total rows in OfflineCorpus.db: {count}");

        let mut stmt = conn
            .prepare("SELECT manglish, malayalam, Frequency FROM Words LIMIT 10")
            .unwrap();
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, Option<String>>(0)?,
                    r.get::<_, Option<String>>(1)?,
                    r.get::<_, Option<i64>>(2)?,
                ))
            })
            .unwrap();
        for row in rows.flatten() {
            println!("  row: {:?}", row);
        }

        let mut stmt2 = conn
            .prepare("SELECT manglish, malayalam FROM Words WHERE LOWER(manglish) LIKE '%malay%' LIMIT 5")
            .unwrap();
        let rows2 = stmt2
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
            .unwrap();
        for row in rows2.flatten() {
            println!("  malay match: {:?}", row);
        }
    }
    
    #[test]
    fn google_json_parser_extracts_candidates() {
        let sample = r#"["SUCCESS",[["njan",["ഞാൻ","ഞാന്"]]]]"#;
        let parsed = parse_google_input_tools_json(sample);
        assert_eq!(parsed, vec!["ഞാൻ", "ഞാന്"]);
    }

    #[test]
    fn hybrid_engine_merges_instant_and_online() {
        let offline = Arc::new(TrieOfflineEngine::new());
        let online = Arc::new(GoogleOnlineEngine::new());
        let history = Arc::new(SqliteHistoryDatabase::open_in_memory().unwrap());
        let hybrid = HybridTransliterationEngine::new(offline, online, history);

        let instant = hybrid.get_instant_suggestions("njan");
        assert!(!instant.is_empty());

        let merged = HybridTransliterationEngine::merge_suggestions(
            &["ഞാൻ".into(), "ഞാന്".into()],
            &["ഞാൻ".into(), "ഞാൻ!".into()],
            "njan",
        );
        assert!(merged.contains(&"ഞാൻ".to_string()));
        assert!(merged.contains(&"njan".to_string()));
    }

    #[test]
    fn preferences_roundtrip_and_sanitize() {
        let tmp = std::env::temp_dir().join("winmozhi_test_prefs.json");
        let mut prefs = LocalPreferences::default();
        prefs.popup_font_size = 99;
        prefs.is_fml_font_mode_enabled = true;
        prefs.is_ml_font_mode_enabled = true;
        prefs.save_to(&tmp).unwrap();

        let loaded = LocalPreferences::load_from(&tmp);
        assert_eq!(loaded.popup_font_size, 32);
        assert!(loaded.is_fml_font_mode_enabled);
        assert!(!loaded.is_ml_font_mode_enabled);
        let _ = std::fs::remove_file(&tmp);
    }
}