use fst::MapBuilder;
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::Path;

#[derive(Serialize, Deserialize)]
struct CorpusData {
    exact_groups: Vec<Vec<(String, u32)>>,
    skel_groups: Vec<Vec<(String, u32)>>,
}

fn phonetic_skeleton(input: &str) -> String {
    let s: String = input
        .chars()
        .filter(|c| c.is_ascii_alphabetic())
        .map(|c| c.to_ascii_lowercase())
        .collect();
    if s.is_empty() {
        return s;
    }

    let mut norm = String::with_capacity(s.len());
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() {
        let rest = &s[i..];
        let (step, rep) = if rest.starts_with("ksh") {
            (3, "ks")
        } else if rest.starts_with("aa") {
            (2, "a")
        } else if rest.starts_with("ee") || rest.starts_with("ii") {
            (2, "i")
        } else if rest.starts_with("oo") || rest.starts_with("uu") {
            (2, "u")
        } else if rest.starts_with("ae")
            || rest.starts_with("ea")
            || rest.starts_with("ai")
            || rest.starts_with("ei")
        {
            (2, "e")
        } else if rest.starts_with("ou") || rest.starts_with("au") || rest.starts_with("ow") {
            (2, "o")
        } else if rest.starts_with("kh") || rest.starts_with("gh") {
            (2, "k")
        } else if rest.starts_with("gh") {
            (2, "g")
        } else if rest.starts_with("bh") {
            (2, "b")
        } else if rest.starts_with("ph") {
            (2, "p")
        } else if rest.starts_with("dh") {
            (2, "d")
        } else if rest.starts_with("th") {
            (2, "t")
        } else if rest.starts_with("sh") {
            (2, "s")
        } else if rest.starts_with("zh") {
            (2, "z")
        } else if rest.starts_with("ch") {
            (2, "c")
        } else if rest.starts_with("nj") || rest.starts_with("ng") {
            (2, "n")
        } else {
            let ch = match b[i] {
                b'f' => "p",
                b'w' => "v",
                b'q' => "k",
                b'x' => "ks",
                _ => &s[i..i + 1],
            };
            (1, ch)
        };
        norm.push_str(rep);
        i += step;
    }

    let mut collapsed = String::with_capacity(norm.len());
    let mut prev: Option<char> = None;
    for ch in norm.chars() {
        if prev != Some(ch) {
            collapsed.push(ch);
            prev = Some(ch);
        }
    }
    collapsed
}

fn main() {
    let assets_dir = Path::new("assets");
    let db_path = assets_dir.join("OfflineCorpus.db");
    let conn = Connection::open(&db_path).expect("Failed to open assets/OfflineCorpus.db");

    let mut stmt = conn
        .prepare(
            "SELECT manglish, malayalam, COALESCE(Frequency, 0)
             FROM Words
             WHERE manglish IS NOT NULL AND malayalam IS NOT NULL",
        )
        .unwrap();

    let mut exact_map: BTreeMap<String, HashMap<String, u32>> = BTreeMap::new();
    let mut skel_map: BTreeMap<String, HashMap<String, u32>> = BTreeMap::new();

    let rows = stmt
        .query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, i64>(2)?.max(0) as u32,
            ))
        })
        .unwrap();

    let mut total = 0usize;
    for row in rows.flatten() {
        let en = row.0.trim().to_ascii_lowercase();
        let ml = row.1.trim().to_string();
        if en.is_empty() || ml.is_empty() {
            continue;
        }
        total += 1;

        let entry = exact_map.entry(en.clone()).or_default();
        entry
            .entry(ml.clone())
            .and_modify(|f| *f = (*f).max(row.2))
            .or_insert(row.2);

        let skel = phonetic_skeleton(&en);
        if !skel.is_empty() {
            let s_entry = skel_map.entry(skel).or_default();
            s_entry
                .entry(ml)
                .and_modify(|f| *f = (*f).max(row.2))
                .or_insert(row.2);
        }
    }

    let mut exact_groups = Vec::with_capacity(exact_map.len());
    let mut exact_builder = MapBuilder::memory();
    for (k, v) in exact_map {
        let mut items: Vec<(String, u32)> = v.into_iter().collect();
        items.sort_by(|a, b| b.1.cmp(&a.1));
        items.truncate(10);
        let idx = exact_groups.len() as u64;
        exact_groups.push(items);
        exact_builder.insert(k.as_bytes(), idx).unwrap();
    }
    let exact_fst_bytes = exact_builder.into_inner().unwrap();

    let mut skel_groups = Vec::with_capacity(skel_map.len());
    let mut skel_builder = MapBuilder::memory();
    for (k, v) in skel_map {
        let mut items: Vec<(String, u32)> = v.into_iter().collect();
        items.sort_by(|a, b| b.1.cmp(&a.1));
        items.truncate(10);
        let idx = skel_groups.len() as u64;
        skel_groups.push(items);
        skel_builder.insert(k.as_bytes(), idx).unwrap();
    }
    let skel_fst_bytes = skel_builder.into_inner().unwrap();

    let data = CorpusData {
        exact_groups,
        skel_groups,
    };
    let data_bytes = postcard::to_allocvec(&data).unwrap();

    fs::write(assets_dir.join("corpus_exact.fst"), &exact_fst_bytes).unwrap();
    fs::write(assets_dir.join("corpus_skel.fst"), &skel_fst_bytes).unwrap();
    fs::write(assets_dir.join("corpus_data.bin"), &data_bytes).unwrap();

    println!(
        "Packed {total} corpus rows -> exact.fst ({:.1} KB), skel.fst ({:.1} KB), data.bin ({:.1} KB)",
        exact_fst_bytes.len() as f64 / 1024.0,
        skel_fst_bytes.len() as f64 / 1024.0,
        data_bytes.len() as f64 / 1024.0,
    );
}