use crate::phonetic::phonetic_skeleton;
use fst::automaton::Levenshtein;
use fst::{IntoStreamer, Map, Streamer};

static EXACT_FST_BYTES: &[u8] = include_bytes!("../../../assets/corpus_exact.fst");
static SKEL_FST_BYTES: &[u8] = include_bytes!("../../../assets/corpus_skel.fst");
static CORPUS_DATA_BYTES: &[u8] = include_bytes!("../../../assets/corpus_data.bin");

// Offset tables are built from the existing postcard corpus at compile time.
// Embed read-only bytes directly: no dictionary scan or heap allocation at startup.
static EXACT_OFFSETS: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/corpus_exact_offsets.bin"));
static SKEL_OFFSETS: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/corpus_skel_offsets.bin"));

struct CorpusData<'a> {
    exact_groups: GroupIndex<'a>,
    skel_groups: GroupIndex<'a>,
}

struct GroupIndex<'a> {
    bytes: &'a [u8],
    offsets: &'a [u8],
}

impl<'a> GroupIndex<'a> {
    fn offset(&self, idx: usize) -> Option<usize> {
        let start = idx.checked_mul(4)?;
        let end = start.checked_add(4)?;
        let raw: [u8; 4] = self.offsets.get(start..end)?.try_into().ok()?;
        Some(u32::from_le_bytes(raw) as usize)
    }

    fn get(&self, idx: usize) -> Option<GroupWords<'a>> {
        let start = self.offset(idx)?;
        let end = self.offset(idx.checked_add(1)?)?;
        let group = self.bytes.get(start..end)?;
        let (remaining, bytes) = postcard::take_from_bytes::<usize>(group).ok()?;
        Some(GroupWords { bytes, remaining })
    }
}

struct GroupWords<'a> {
    bytes: &'a [u8],
    remaining: usize,
}
impl<'a> Iterator for GroupWords<'a> {
    type Item = (&'a str, u32);
    fn next(&mut self) -> Option<Self::Item> {
        if self.remaining == 0 { return None; }
        let (word, tail) = postcard::take_from_bytes::<(&str, u32)>(self.bytes).ok()?;
        self.remaining -= 1;
        self.bytes = tail;
        Some(word)
    }
}

pub struct FstOfflineEngine {
    exact_fst: Map<&'static [u8]>,
    skel_fst: Map<&'static [u8]>,
    data: CorpusData<'static>,
}

impl FstOfflineEngine {
    pub fn new() -> Self {
        let exact_fst = Map::new(EXACT_FST_BYTES).expect("Invalid corpus_exact.fst");
        let skel_fst = Map::new(SKEL_FST_BYTES).expect("Invalid corpus_skel.fst");
        let data = CorpusData {
            exact_groups: GroupIndex { bytes: CORPUS_DATA_BYTES, offsets: EXACT_OFFSETS },
            skel_groups: GroupIndex { bytes: CORPUS_DATA_BYTES, offsets: SKEL_OFFSETS },
        };

        Self {
            exact_fst,
            skel_fst,
            data,
        }
    }

    pub fn find_suggestions(&self, manglish: &str, limit: usize) -> Vec<String> {
        let key = manglish.trim().to_ascii_lowercase();
        if key.is_empty() || limit == 0 {
            return Vec::new();
        }

        let mut scored: Vec<(&str, u32)> = Vec::with_capacity(16);

        // 1. Exact FST match (highest weight)
        if let Some(idx) = self.exact_fst.get(key.as_bytes()) {
            if let Some(group) = self.data.exact_groups.get(idx as usize) {
                for (ml, freq) in group {
                    scored.push((ml, freq.saturating_add(1_000_000)));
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
                    for (ml, freq) in group.take(2) {
                        scored.push((ml, freq.saturating_add(10_000)));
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
                    for (ml, freq) in group.take(4) {
                        scored.push((ml, freq.saturating_add(5_000)));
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
                        if let Some((ml, freq)) = group.into_iter().next() {
                            scored.push((ml, freq));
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
                        if let Some((ml, freq)) = group.into_iter().next() {
                            scored.push((ml, (freq / 2).max(1)));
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
                            if let Some((ml, freq)) = group.into_iter().next() {
                                scored.push((ml, (freq / 4).max(1)));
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
                            .any(|l| within_one_edit(kb, &fst_key[..l]));

                            if is_fuzzy_prefix {
                                if let Some(group) = self.data.exact_groups.get(idx as usize) {
                                    if let Some((ml, freq)) = group.into_iter().next() {
                                        scored.push((ml, (freq / 4).max(1)));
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

/// Exact threshold-one Levenshtein test for byte prefixes. The fallback only
/// calls this for ASCII Manglish keys. Linear work, no DP rows or allocations.
fn within_one_edit(a: &[u8], b: &[u8]) -> bool {
    if a.len().abs_diff(b.len()) > 1 { return false; }
    if a.len() == b.len() {
        return a.iter().zip(b).filter(|(x, y)| x != y).take(2).count() <= 1;
    }
    let (short, long) = if a.len() < b.len() { (a, b) } else { (b, a) };
    let prefix = short.iter().zip(long).take_while(|(x, y)| x == y).count();
    short[prefix..] == long[prefix + 1..]
}

#[cfg(test)]
mod compact_corpus_tests {
    use super::{CorpusData, GroupIndex};
    use crate::corpus_index::build_offsets;
    use serde::Serialize;
    #[derive(Serialize, serde::Deserialize)]
    struct OwnedCorpus {
        exact_groups: Vec<Vec<(String, u32)>>,
        skel_groups: Vec<Vec<(String, u32)>>,
    }
    #[test]
    fn linear_prefix_edit_test_matches_reference_distance() {
        fn distance(a: &[u8], b: &[u8]) -> usize {
            let mut prev: Vec<usize> = (0..=b.len()).collect();
            for (i, x) in a.iter().enumerate() {
                let mut row = vec![i + 1; b.len() + 1];
                for (j, y) in b.iter().enumerate() {
                    row[j+1] = (prev[j+1] + 1).min(row[j] + 1)
                        .min(prev[j] + usize::from(x != y));
                }
                prev = row;
            }
            prev[b.len()]
        }
        let mut words = vec![Vec::<u8>::new()];
        for _ in 0..5 {
            let additions: Vec<_> = words.iter().flat_map(|w| {
                [b'a', b'b'].into_iter().map(move |c| {
                    let mut next = w.clone(); next.push(c); next
                })
            }).collect();
            words.extend(additions);
            words.sort();
            words.dedup();
        }
        for a in &words {
            for b in &words {
                assert_eq!(super::within_one_edit(a,b), distance(a,b) <= 1);
            }
        }
    }

    #[test]
    fn indexed_corpus_is_wire_compatible_and_points_into_input() {
        let original = OwnedCorpus {
            exact_groups: vec![vec![], vec![("മലയാളം".to_owned(), 5), ("മല".to_owned(), 9000)]],
            skel_groups: vec![vec![("മലയാളം".to_owned(), 3)]],
        };
        let bytes = postcard::to_allocvec(&original).unwrap();
        let (exact, skeleton) = build_offsets(&bytes).unwrap();
        let decoded = CorpusData {
            exact_groups: GroupIndex { bytes: &bytes, offsets: &exact },
            skel_groups: GroupIndex { bytes: &bytes, offsets: &skeleton },
        };
        assert_eq!(decoded.exact_groups.get(0).unwrap().count(), 0);
        let words: Vec<_> = decoded.exact_groups.get(1).unwrap().collect();
        assert_eq!(words, vec![("മലയാളം", 5), ("മല", 9000)]);
        assert!(decoded.exact_groups.get(2).is_none());
        assert_eq!(decoded.skel_groups.get(0).unwrap().next(), Some(("മലയാളം", 3)));
        let start = bytes.as_ptr() as usize;
        assert!((start..start + bytes.len()).contains(&(words[0].0.as_ptr() as usize)));
        assert!(build_offsets(&bytes[..bytes.len() - 1]).is_err());
        assert_eq!(decoded.exact_groups.offsets.len(), 3 * 4);
    }

    #[test]
    fn embedded_offset_tables_preserve_every_group_and_word_frequency() {
        use super::{CORPUS_DATA_BYTES, EXACT_OFFSETS, SKEL_OFFSETS};
        let original: OwnedCorpus = postcard::from_bytes(CORPUS_DATA_BYTES).unwrap();
        for (groups, offsets) in [
            (&original.exact_groups, EXACT_OFFSETS),
            (&original.skel_groups, SKEL_OFFSETS),
        ] {
            let index = GroupIndex { bytes: CORPUS_DATA_BYTES, offsets };
            assert_eq!(offsets.len(), (groups.len() + 1) * 4);
            for (id, expected) in groups.iter().enumerate() {
                let iter = index.get(id).unwrap();
                assert!(iter.eq(expected.iter().map(|(word, freq)| (word.as_str(), *freq))),
                    "corpus group {id} differs");
            }
            assert!(index.get(groups.len()).is_none());
        }
    }

}
