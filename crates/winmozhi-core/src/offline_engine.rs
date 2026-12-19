use crate::phonetic::phonetic_skeleton;
use fst::automaton::Levenshtein;
use fst::{IntoStreamer, Map, Streamer};
use serde::{Deserialize, Serialize};

static EXACT_FST_BYTES: &[u8] = include_bytes!("../../../assets/corpus_exact.fst");
static SKEL_FST_BYTES: &[u8] = include_bytes!("../../../assets/corpus_skel.fst");
static CORPUS_DATA_BYTES: &[u8] = include_bytes!("../../../assets/corpus_data.bin");

#[derive(Serialize, Deserialize)]
struct CorpusData {
    exact_groups: Vec<Vec<(String, u32)>>,
    skel_groups: Vec<Vec<(String, u32)>>,
}

pub struct FstOfflineEngine {
    exact_fst: Map<&'static [u8]>,
    skel_fst: Map<&'static [u8]>,
    data: CorpusData,
}

impl FstOfflineEngine {
    pub fn new() -> Self {
        let exact_fst = Map::new(EXACT_FST_BYTES).expect("Invalid corpus_exact.fst");
        let skel_fst = Map::new(SKEL_FST_BYTES).expect("Invalid corpus_skel.fst");
        let data: CorpusData =
            postcard::from_bytes(CORPUS_DATA_BYTES).expect("Invalid corpus_data.bin");

        Self {
            exact_fst,
            skel_fst,
            data,
        }
    }

    pub fn find_suggestions(&self, manglish: &str, limit: usize) -> Vec<String> {
        let key = manglish.trim().to_ascii_lowercase();
        if key.is_empty() {
            return Vec::new();
        }

        let mut scored: Vec<(String, u32)> = Vec::with_capacity(16);

        // 1. Exact FST match (highest weight)
        if let Some(idx) = self.exact_fst.get(key.as_bytes()) {
            if let Some(group) = self.data.exact_groups.get(idx as usize) {
                for (ml, freq) in group {
                    scored.push((ml.clone(), freq.saturating_add(1_000_000)));
                }
            }
        }

        // 2. Prefix FST range stream
        if scored.len() < limit {
            let mut stream = match next_prefix_bound(&key) {
                Some(upper) => self
                    .exact_fst
                    .range()
                    .ge(key.as_bytes())
                    .lt(upper.as_bytes())
                    .into_stream(),
                None => self.exact_fst.range().ge(key.as_bytes()).into_stream(),
            };

            let mut scanned = 0usize;
            while let Some((fst_key, idx)) = stream.next() {
                if !fst_key.starts_with(key.as_bytes()) {
                    break;
                }
                if let Some(group) = self.data.exact_groups.get(idx as usize) {
                    for (ml, freq) in group.iter().take(2) {
                        scored.push((ml.clone(), freq.saturating_add(10_000)));
                    }
                }
                scanned += 1;
                if scanned >= 25 {
                    break;
                }
            }
        }

        // 3. Phonetic skeleton FST match (handles spelling variants like sugham/sukham)
        let skel = phonetic_skeleton(&key);
        if !skel.is_empty() {
            if let Some(idx) = self.skel_fst.get(skel.as_bytes()) {
                if let Some(group) = self.data.skel_groups.get(idx as usize) {
                    for (ml, freq) in group.iter().take(4) {
                        scored.push((ml.clone(), freq.saturating_add(5_000)));
                    }
                }
            }
        }

        // 4. Levenshtein distance-1 fuzzy search on exact FST
        if key.len() >= 4 && scored.len() < limit {
            if let Ok(lev) = Levenshtein::new(&key, 1) {
                let mut stream = self.exact_fst.search(lev).into_stream();
                let mut fuzzy_scanned = 0usize;
                while let Some((_, idx)) = stream.next() {
                    if let Some(group) = self.data.exact_groups.get(idx as usize) {
                        if let Some((ml, freq)) = group.first() {
                            scored.push((ml.clone(), *freq));
                        }
                    }
                    fuzzy_scanned += 1;
                    if fuzzy_scanned >= 15 {
                        break;
                    }
                }
            }
        }

        // 4b. Levenshtein distance-1 fuzzy search on phonetic skeleton FST
        // (catches dropped vowels against long-vowel corpus keys like "malaylam" -> "malayaalam")
        if skel.len() >= 4 && scored.len() < limit {
            if let Ok(lev) = Levenshtein::new(&skel, 1) {
                let mut stream = self.skel_fst.search(lev).into_stream();
                let mut fuzzy_scanned = 0usize;
                while let Some((_, idx)) = stream.next() {
                    if let Some(group) = self.data.skel_groups.get(idx as usize) {
                        if let Some((ml, freq)) = group.first() {
                            scored.push((ml.clone(), (*freq / 2).max(1)));
                        }
                    }
                    fuzzy_scanned += 1;
                    if fuzzy_scanned >= 15 {
                        break;
                    }
                }
            }
        }

        // 5. Fallback for typos in prefixes of longer inflected corpus words (only when 1-4b found nothing)
        if scored.is_empty() && key.is_ascii() && key.len() >= 5 {
            if skel.len() >= 6 {
                if let Ok(lev) = Levenshtein::new(&skel, 2) {
                    let mut stream = self.skel_fst.search(lev).into_stream();
                    let mut fuzzy_scanned = 0usize;
                    while let Some((_, idx)) = stream.next() {
                        if let Some(group) = self.data.skel_groups.get(idx as usize) {
                            if let Some((ml, freq)) = group.first() {
                                scored.push((ml.clone(), (*freq / 4).max(1)));
                            }
                        }
                        fuzzy_scanned += 1;
                        if fuzzy_scanned >= 10 {
                            break;
                        }
                    }
                }
            }

            if scored.is_empty() {
                let kb = key.as_bytes();
                for anchor_len in [5usize, 4] {
                    if key.len() < anchor_len {
                        continue;
                    }
                    let anchor = &key[..anchor_len];
                    let mut stream = match next_prefix_bound(anchor) {
                        Some(upper) => self
                            .exact_fst
                            .range()
                            .ge(anchor.as_bytes())
                            .lt(upper.as_bytes())
                            .into_stream(),
                        None => self.exact_fst.range().ge(anchor.as_bytes()).into_stream(),
                    };

                    let mut scanned = 0usize;
                    while let Some((fst_key, idx)) = stream.next() {
                        if !fst_key.starts_with(anchor.as_bytes()) {
                            break;
                        }
                        if fst_key.len() >= kb.len().saturating_sub(1) {
                            let is_fuzzy_prefix = [
                                kb.len().saturating_sub(1),
                                kb.len(),
                                kb.len() + 1,
                            ]
                            .into_iter()
                            .filter(|&l| l <= fst_key.len())
                            .any(|l| levenshtein_bytes(kb, &fst_key[..l]) <= 1);

                            if is_fuzzy_prefix {
                                if let Some(group) = self.data.exact_groups.get(idx as usize) {
                                    if let Some((ml, freq)) = group.first() {
                                        scored.push((ml.clone(), (*freq / 4).max(1)));
                                    }
                                }
                            }
                        }
                        scanned += 1;
                        if scanned >= 400 || scored.len() >= limit {
                            break;
                        }
                    }

                    if !scored.is_empty() {
                        break;
                    }
                }
            }
        }

        scored.sort_by(|a, b| b.1.cmp(&a.1));

        let mut out = Vec::with_capacity(limit);
        for (ml, _) in scored {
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

impl Default for FstOfflineEngine {
    fn default() -> Self {
        Self::new()
    }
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

fn levenshtein_bytes(a: &[u8], b: &[u8]) -> usize {
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut curr = vec![0usize; b.len() + 1];
    for (i, &ca) in a.iter().enumerate() {
        curr[0] = i + 1;
        for (j, &cb) in b.iter().enumerate() {
            let cost = usize::from(ca != cb);
            curr[j + 1] = (prev[j + 1] + 1)
                .min(curr[j] + 1)
                .min(prev[j] + cost);
        }
        std::mem::swap(&mut prev, &mut curr);
    }
    prev[b.len()]
}