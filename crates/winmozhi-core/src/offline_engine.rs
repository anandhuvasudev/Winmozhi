use crate::models::app_data_dir;
use arc_swap::ArcSwap;
use rusqlite::{params, Connection, OpenFlags};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

static EMBEDDED_CORPUS_DB: &[u8] = include_bytes!("../../../assets/OfflineCorpus.db");

#[derive(Default)]
struct TrieNode {
    children: HashMap<u8, usize>,
    words: Vec<(String, i32)>,
}

#[derive(Default)]
pub struct PrefixTrie {
    nodes: Vec<TrieNode>,
}

impl PrefixTrie {
    pub fn new() -> Self {
        Self {
            nodes: vec![TrieNode::default()],
        }
    }

    pub fn insert(&mut self, key: &str, malayalam: String, frequency: i32) {
        let mut cur = 0;
        for &b in key.as_bytes() {
            let next = if let Some(&idx) = self.nodes[cur].children.get(&b) {
                idx
            } else {
                let idx = self.nodes.len();
                self.nodes.push(TrieNode::default());
                self.nodes[cur].children.insert(b, idx);
                idx
            };
            cur = next;
        }
        self.nodes[cur].words.push((malayalam, frequency));
        self.nodes[cur].words.sort_by(|a, b| b.1.cmp(&a.1));
    }

    pub fn search(&self, prefix: &str, limit: usize) -> Vec<String> {
        let mut cur = 0;
        for &b in prefix.as_bytes() {
            let Some(&next) = self.nodes[cur].children.get(&b) else {
                return Vec::new();
            };
            cur = next;
        }

        let mut results: Vec<(String, i32, bool)> = Vec::new();
        // Exact matches at current node get priority
        for (w, freq) in &self.nodes[cur].words {
            results.push((w.clone(), *freq, true));
        }
        self.collect_descendants(cur, &mut results, 40);

        results.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| b.1.cmp(&a.1)));

        let mut deduped = Vec::with_capacity(limit);
        for (w, _, _) in results {
            if !deduped.contains(&w) {
                deduped.push(w);
                if deduped.len() >= limit {
                    break;
                }
            }
        }
        deduped
    }

    fn collect_descendants(
        &self,
        node_idx: usize,
        out: &mut Vec<(String, i32, bool)>,
        cap: usize,
    ) {
        if out.len() >= cap {
            return;
        }
        for &child in self.nodes[node_idx].children.values() {
            for (w, freq) in &self.nodes[child].words {
                out.push((w.clone(), *freq, false));
                if out.len() >= cap {
                    return;
                }
            }
            self.collect_descendants(child, out, cap);
            if out.len() >= cap {
                return;
            }
        }
    }
}

pub struct TrieOfflineEngine {
    trie: ArcSwap<PrefixTrie>,
    corpus_conn: Mutex<Option<Connection>>,
}

impl TrieOfflineEngine {
    pub fn new() -> Self {
        let db_path = Self::ensure_corpus_extracted();
        let conn = db_path
            .as_deref()
            .and_then(|p| Connection::open_with_flags(p, OpenFlags::SQLITE_OPEN_READ_ONLY).ok());

        Self {
            trie: ArcSwap::from_pointee(PrefixTrie::new()),
            corpus_conn: Mutex::new(conn),
        }
    }

    fn ensure_corpus_extracted() -> Option<PathBuf> {
        let target = app_data_dir().join("OfflineCorpus.db");
        let needs_write = match fs::metadata(&target) {
            Ok(meta) => meta.len() != EMBEDDED_CORPUS_DB.len() as u64,
            Err(_) => true,
        };
        if needs_write {
            fs::write(&target, EMBEDDED_CORPUS_DB).ok()?;
        }
        Some(target)
    }

    /// Mirrors Phase 3 starter word loading: top 2,000 words into fast in-memory Trie.
    pub fn load_starter_dictionary(&self) {
        let Ok(guard) = self.corpus_conn.lock() else {
            return;
        };
        let Some(conn) = guard.as_ref() else {
            return;
        };

        let Ok(mut stmt) = conn.prepare(
            "SELECT manglish, malayalam, COALESCE(Frequency, 0)
             FROM Words
             WHERE manglish IS NOT NULL AND malayalam IS NOT NULL
             ORDER BY COALESCE(Frequency, 0) DESC
             LIMIT 2000",
        ) else {
            return;
        };

        let mut trie = PrefixTrie::new();
        if let Ok(rows) = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, i32>(2)?,
            ))
        }) {
            for row in rows.flatten() {
                trie.insert(&row.0.to_ascii_lowercase(), row.1, row.2);
            }
        }

        self.trie.store(Arc::new(trie));
    }

    pub fn load_words(&self, words: &[(String, String, i32)]) {
        let mut trie = PrefixTrie::new();
        for (en, ml, freq) in words {
            trie.insert(&en.to_ascii_lowercase(), ml.clone(), *freq);
        }
        self.trie.store(Arc::new(trie));
    }

    pub fn find_suggestions(&self, manglish: &str, limit: usize) -> Vec<String> {
        let key = manglish.trim().to_ascii_lowercase();
        if key.is_empty() {
            return Vec::new();
        }

        // 1. Check fast in-memory Trie first
        let mut results = self.trie.load().search(&key, limit);
        if results.len() >= limit {
            return results;
        }

        // 2. Fallback to indexed SQLite corpus for words outside the top 2,000
        if let Ok(guard) = self.corpus_conn.lock() {
            if let Some(conn) = guard.as_ref() {
                if let Some(db_hits) = query_corpus_db(conn, &key, limit) {
                    for w in db_hits {
                        if !results.contains(&w) {
                            results.push(w);
                            if results.len() >= limit {
                                break;
                            }
                        }
                    }
                }
            }
        }

        results
    }
}

impl Default for TrieOfflineEngine {
    fn default() -> Self {
        Self::new()
    }
}

fn query_corpus_db(conn: &Connection, key: &str, limit: usize) -> Option<Vec<String>> {
    let mut upper_bytes = key.as_bytes().to_vec();
    let mut upper = None;
    while let Some(last) = upper_bytes.pop() {
        if last < u8::MAX {
            upper_bytes.push(last + 1);
            upper = String::from_utf8(upper_bytes).ok();
            break;
        }
    }
    let upper = upper?;

    let mut stmt = conn
        .prepare_cached(
            "SELECT malayalam
             FROM Words
             WHERE manglish >= ?1 AND manglish < ?2
             ORDER BY (CASE WHEN manglish = ?1 THEN 0 ELSE 1 END),
                      COALESCE(Frequency, 0) DESC
             LIMIT ?3",
        )
        .ok()?;

    let rows = stmt
        .query_map(params![key, upper, limit as i64], |r| r.get::<_, String>(0))
        .ok()?;
    Some(rows.filter_map(Result::ok).collect())
}

/// Helper for tests using an explicit DB path
pub fn open_corpus_for_test(path: &Path) -> rusqlite::Result<Connection> {
    Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
}