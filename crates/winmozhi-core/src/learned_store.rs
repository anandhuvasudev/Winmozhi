use crate::models::app_data_dir;
use crate::phonetic::phonetic_skeleton;
use redb::{Database, ReadableDatabase, ReadableTable, TableDefinition};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::time::{SystemTime, UNIX_EPOCH};

const LEARNED_TABLE: TableDefinition<&str, &[u8]> = TableDefinition::new("learned_words");

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LearnedEntry {
    pub manglish: String,
    pub malayalam: String,
    pub frequency: u32,
    pub manual_picks: u32,
    pub last_used_unix: u64,
}

#[derive(Default)]
struct LearnedIndex {
    exact: BTreeMap<String, Vec<Arc<LearnedEntry>>>,
    skeleton: HashMap<String, Vec<Arc<LearnedEntry>>>,
}

impl LearnedIndex {
    fn insert_entry(&mut self, entry: LearnedEntry) {
        let skel = phonetic_skeleton(&entry.manglish);
        // Share the same vocabulary entry between the two indexes.
        let entry = Arc::new(entry);

        let list = self.exact.entry(entry.manglish.clone()).or_default();
        if let Some(existing) = list.iter_mut().find(|e| e.malayalam == entry.malayalam) {
            *existing = entry.clone();
        } else {
            list.push(entry.clone());
        }

        if !skel.is_empty() {
            let slist = self.skeleton.entry(skel).or_default();
            if let Some(existing) = slist
                .iter_mut()
                .find(|e| e.manglish == entry.manglish && e.malayalam == entry.malayalam)
            {
                *existing = entry;
            } else {
                slist.push(entry);
            }
        }
    }

    fn search(&self, query: &str, now_unix: u64, limit: usize) -> Vec<String> {
        if limit == 0 { return Vec::new(); }
        let mut candidates: Vec<(&str, f64)> = Vec::new();

        // 1. Exact + Prefix matches in BTreeMap (O(log N) in RAM)
        let range = match next_prefix_bound(query) {
            Some(upper) => self.exact.range(query.to_string()..upper),
            None => self.exact.range(query.to_string()..),
        };

        let mut scanned = 0usize;
        for (key, entries) in range {
            if !key.starts_with(query) {
                break;
            }
            let is_exact = key == query;
            let match_mult = if is_exact { 10.0 } else { 3.0 };
            for e in entries {
                candidates.push((e.malayalam.as_str(), frecency(e, now_unix, match_mult)));
            }
            scanned += 1;
            if scanned >= 30 {
                break;
            }
        }

        // 2. Phonetic skeleton lookup (catches spelling variants of learned words)
        let skel = phonetic_skeleton(query);
        if !skel.is_empty() {
            if let Some(entries) = self.skeleton.get(&skel) {
                for e in entries {
                    candidates.push((e.malayalam.as_str(), frecency(e, now_unix, 1.8)));
                }
            }
        }

        candidates.sort_by(|a, b| b.1.total_cmp(&a.1));

        let mut out = Vec::with_capacity(limit);
        for (ml, _) in candidates {
            if !out.iter().any(|word: &String| word.as_str() == ml) {
                out.push(ml.to_owned());
                if out.len() >= limit {
                    break;
                }
            }
        }
        out
    }
}

fn frecency(e: &LearnedEntry, now: u64, match_mult: f64) -> f64 {
    let age_days = (now.saturating_sub(e.last_used_unix) as f64) / 86_400.0;
    let recency = 1.0 / (1.0 + age_days * 0.1);
    let base = (e.frequency as f64) + (e.manual_picks as f64 * 4.0);
    base * recency * match_mult
}

pub struct LearnedStore {
    path: Option<PathBuf>,
    inner: OnceLock<LearnedStoreData>,
}

struct LearnedStoreData {
    index: RwLock<LearnedIndex>,
    write_lock: Mutex<()>,
    db: Option<Mutex<Database>>,
}

impl LearnedStore {
    pub fn open_default() -> Self {
        let path = app_data_dir().join("learned.redb");
        Self::open_lazy(&path)
    }

    /// The tray does not need the learned index or database cache until typing.
    /// All first-use callers share the initialization; existing data stays intact.
    pub fn open_lazy(path: &Path) -> Self {
        Self { path: Some(path.to_path_buf()), inner: OnceLock::new() }
    }

    fn data(&self) -> &LearnedStoreData {
        self.inner.get_or_init(|| self.path.as_deref()
            .map(LearnedStoreData::open).unwrap_or_else(LearnedStoreData::in_memory))
    }

    pub fn open_in_memory() -> Self {
        Self { path: None, inner: OnceLock::from(LearnedStoreData::in_memory()) }
    }

    pub fn open(path: &Path) -> Self {
        Self { path: Some(path.to_path_buf()), inner: OnceLock::from(LearnedStoreData::open(path)) }
    }

    pub fn find_suggestions(&self, manglish: &str, limit: usize) -> Vec<String> {
        if manglish.trim().is_empty() || limit == 0 { return Vec::new(); }
        self.data().find_suggestions(manglish, limit)
    }

    pub fn record_selection(&self, manglish: &str, malayalam: &str, manual_pick: bool) {
        if manglish.trim().is_empty() || malayalam.trim().is_empty() { return; }
        self.data().record_selection(manglish, malayalam, manual_pick);
    }

    pub fn clear_history(&self) {
        self.data().clear_history();
    }
}

impl LearnedStoreData {
    fn in_memory() -> Self {
        Self {
            index: RwLock::new(LearnedIndex::default()),
            write_lock: Mutex::new(()),
            db: None,
        }
    }

    fn open(path: &Path) -> Self {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }

        let Ok(db) = Database::builder().set_cache_size(8 * 1024 * 1024).create(path) else {
            return Self::in_memory();
        };

        // Ensure table exists & hydrate in-memory index
        if let Ok(w) = db.begin_write() {
            let _ = w.open_table(LEARNED_TABLE);
            let _ = w.commit();
        }

        let mut idx = LearnedIndex::default();
        if let Ok(r) = db.begin_read() {
            if let Ok(table) = r.open_table(LEARNED_TABLE) {
                if let Ok(iter) = table.iter() {
                    for item in iter.flatten() {
                        if let Ok(entries) =
                            postcard::from_bytes::<Vec<LearnedEntry>>(item.1.value())
                        {
                            for e in entries {
                                idx.insert_entry(e);
                            }
                        }
                    }
                }
            }
        }

        Self {
            index: RwLock::new(idx),
            write_lock: Mutex::new(()),
            db: Some(Mutex::new(db)),
        }
    }

    /// Short read lock; no database I/O during suggestions.
    pub fn find_suggestions(&self, manglish: &str, limit: usize) -> Vec<String> {
        let key = manglish.trim().to_ascii_lowercase();
        if key.is_empty() {
            return Vec::new();
        }
        let now = now_unix();
        self.index.read().map(|index| index.search(&key, now, limit)).unwrap_or_default()
    }

    /// Updates both in-memory index and durable `redb` store.
    pub fn record_selection(&self, manglish: &str, malayalam: &str, manual_pick: bool) {
        let _write_guard = self.write_lock.lock().unwrap();

        let key = manglish.trim().to_ascii_lowercase();
        let ml = malayalam.trim().to_string();
        if key.is_empty() || ml.is_empty() {
            return;
        }

        let now = now_unix();

        // Update only the affected entries instead of cloning the full dictionary.
        let mut index = match self.index.write() {
            Ok(index) => index,
            Err(_) => return,
        };
        let existing = index
            .exact
            .get(&key)
            .and_then(|v| v.iter().find(|e| e.malayalam == ml))
            .map(|entry| entry.as_ref().clone());

        let entry = match existing {
            Some(mut e) => {
                e.frequency = e.frequency.saturating_add(1);
                if manual_pick {
                    e.manual_picks = e.manual_picks.saturating_add(1);
                }
                e.last_used_unix = now;
                e
            }
            None => LearnedEntry {
                manglish: key.clone(),
                malayalam: ml,
                frequency: 1,
                manual_picks: u32::from(manual_pick),
                last_used_unix: now,
            },
        };

        index.insert_entry(entry);
        let key_entries = index.exact.get(&key).cloned().unwrap_or_default();
        // Release the writer lock before serialization/database operations.
        drop(index);

        if let Some(db_mtx) = &self.db {
            if let Ok(db) = db_mtx.lock() {
                let entries: Vec<&LearnedEntry> = key_entries.iter().map(Arc::as_ref).collect();
                if let Ok(bytes) = postcard::to_allocvec(&entries) {
                    if let Ok(w) = db.begin_write() {
                        if let Ok(mut table) = w.open_table(LEARNED_TABLE) {
                            let _ = table.insert(key.as_str(), bytes.as_slice());
                        }
                        let _ = w.commit();
                    }
                }
            }
        }
    }

    pub fn clear_history(&self) {
        let _write_guard = self.write_lock.lock().unwrap();

        if let Ok(mut index) = self.index.write() {
            *index = LearnedIndex::default();
        }
        if let Some(db_mtx) = &self.db {
            if let Ok(db) = db_mtx.lock() {
                if let Ok(w) = db.begin_write() {
                    let _ = w.delete_table(LEARNED_TABLE);
                    let _ = w.open_table(LEARNED_TABLE);
                    let _ = w.commit();
                }
            }
        }
    }
}

fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn next_prefix_bound(prefix: &str) -> Option<String> {
    let mut bytes = prefix.as_bytes().to_vec();
    while let Some(last) = bytes.pop() {
        if last < u8::MAX {
            bytes.push(last + 1);
            return String::from_utf8(bytes).ok();
        }
    }
    None
}


#[cfg(test)]
mod compact_index_tests {
    use super::*;
    #[test]
    fn lazy_history_does_not_open_until_first_use_and_preserves_words() {
        let path = std::env::temp_dir().join(format!("winmozhi-lazy-{}-{}.redb",
            std::process::id(), SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()));
        {
            let eager = LearnedStore::open(&path);
            eager.record_selection("njan", "ഞാൻ", true);
        }
        {
            let lazy = LearnedStore::open_lazy(&path);
            assert!(lazy.inner.get().is_none());
            assert!(lazy.find_suggestions("", 4).is_empty());
            assert!(lazy.inner.get().is_none());
            assert_eq!(lazy.find_suggestions("njan", 4), vec!["ഞാൻ"]);
            assert!(lazy.inner.get().is_some());
            lazy.clear_history();
        }
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn exact_and_phonetic_indices_share_entries_and_learning_still_updates() {
        let store = LearnedStore::open_in_memory();
        store.record_selection("sughamano", "സുഖമാണോ", true);
        store.record_selection("sughamano", "സുഖമാണോ", false);
        {
            let index = store.data().index.read().unwrap();
            let exact = &index.exact["sughamano"][0];
            let skeleton = phonetic_skeleton("sughamano");
            let same = index.skeleton.get(&skeleton).unwrap().iter()
                .find(|entry| entry.manglish == "sughamano").unwrap();
            assert!(Arc::ptr_eq(exact, same));
            assert_eq!(exact.frequency, 2);
        }
        assert_eq!(store.find_suggestions("sughamano", 1), vec!["സുഖമാണോ"]);
        store.clear_history();
        assert!(store.find_suggestions("sughamano", 1).is_empty());
    }
}
