use crate::models::app_data_dir;
use crate::phonetic::phonetic_skeleton;
use arc_swap::ArcSwap;
use redb::{Database, ReadableDatabase, ReadableTable, TableDefinition};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::sync::{Arc, Mutex};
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
    exact: BTreeMap<String, Vec<LearnedEntry>>,
    skeleton: HashMap<String, Vec<LearnedEntry>>,
}

impl LearnedIndex {
    fn insert_entry(&mut self, entry: LearnedEntry) {
        let skel = phonetic_skeleton(&entry.manglish);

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
        let mut candidates: Vec<(String, f64)> = Vec::new();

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
                candidates.push((e.malayalam.clone(), frecency(e, now_unix, match_mult)));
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
                    candidates.push((e.malayalam.clone(), frecency(e, now_unix, 1.8)));
                }
            }
        }

        candidates.sort_by(|a, b| b.1.total_cmp(&a.1));

        let mut out = Vec::with_capacity(limit);
        for (ml, _) in candidates {
            if !out.contains(&ml) {
                out.push(ml);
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
    index: ArcSwap<LearnedIndex>,
    write_lock: Mutex<()>,
    db: Option<Mutex<Database>>,
}

impl LearnedStore {
    pub fn open_default() -> Self {
        let path = app_data_dir().join("learned.redb");
        Self::open(&path)
    }

    pub fn open_in_memory() -> Self {
        Self {
            index: ArcSwap::from_pointee(LearnedIndex::default()),
            write_lock: Mutex::new(()),
            db: None,
        }
    }

    pub fn open(path: &Path) -> Self {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }

        let Ok(db) = Database::create(path) else {
            return Self::open_in_memory();
        };

        // Ensure table exists & hydrate lock-free in-memory index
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
            index: ArcSwap::from_pointee(idx),
            write_lock: Mutex::new(()),
            db: Some(Mutex::new(db)),
        }
    }

    /// Lock-free, zero-disk-I/O lookup on every keystroke.
    pub fn find_suggestions(&self, manglish: &str, limit: usize) -> Vec<String> {
        let key = manglish.trim().to_ascii_lowercase();
        if key.is_empty() {
            return Vec::new();
        }
        let now = now_unix();
        self.index.load().search(&key, now, limit)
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

        let cur = self.index.load();
        let mut next = LearnedIndex {
            exact: cur.exact.clone(),
            skeleton: cur.skeleton.clone(),
        };

        let existing = next
            .exact
            .get(&key)
            .and_then(|v| v.iter().find(|e| e.malayalam == ml))
            .cloned();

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

        next.insert_entry(entry);
        let key_entries = next.exact.get(&key).cloned().unwrap_or_default();
        self.index.store(Arc::new(next));

        if let Some(db_mtx) = &self.db {
            if let Ok(db) = db_mtx.lock() {
                if let Ok(bytes) = postcard::to_allocvec(&key_entries) {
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

        self.index.store(Arc::new(LearnedIndex::default()));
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