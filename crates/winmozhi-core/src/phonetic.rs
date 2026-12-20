/// Normalizes Manglish spelling variations into a compact phonetic skeleton:
/// e.g. "njaan" / "njan" -> "nan", "sukhamano" / "sughamano" -> "sukamano"
pub fn phonetic_skeleton(input: &str) -> String {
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
