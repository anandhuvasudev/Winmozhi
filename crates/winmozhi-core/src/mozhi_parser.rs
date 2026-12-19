/// Phonetic Manglish -> Malayalam parser following Mozhi rules.
pub struct SimpleMozhiParser;

#[derive(Clone, Copy)]
enum AtomKind {
    Vowel { standalone: &'static str, sign: &'static str },
    Consonant(&'static str),
}

impl SimpleMozhiParser {
    pub fn parse(input: &str) -> String {
        if input.is_empty() {
            return String::new();
        }

        let bytes = input.as_bytes();
        let len = bytes.len();
        let mut i = 0;
        let mut out = String::with_capacity(input.len() * 3);
        let mut pending_consonant: Option<&'static str> = None;

        while i < len {
            if let Some((token_len, atom)) = match_token(&input[i..]) {
                match atom {
                    AtomKind::Vowel { standalone, sign } => {
                        if let Some(cons) = pending_consonant.take() {
                            out.push_str(cons);
                            out.push_str(sign);
                        } else {
                            out.push_str(standalone);
                        }
                    }
                    AtomKind::Consonant(cons) => {
                        if let Some(prev) = pending_consonant.take() {
                            // Flush previous consonant with virama or anuswara before next consonant
                            flush_before_consonant(prev, cons, &mut out);
                        }
                        pending_consonant = Some(cons);
                    }
                }
                i += token_len;
            } else {
                // Non-transliterated char (digit, punctuation, space, etc.)
                if let Some(prev) = pending_consonant.take() {
                    flush_at_boundary(prev, &mut out);
                }
                let ch = input[i..].chars().next().unwrap();
                out.push(ch);
                i += ch.len_utf8();
            }
        }

        if let Some(prev) = pending_consonant {
            flush_at_boundary(prev, &mut out);
        }

        out
    }
}

fn flush_before_consonant(prev: &str, next: &str, out: &mut String) {
    match prev {
        // 'm' becomes anuswara before non-labial/non-nasal consonants (e.g., samsaram -> സംസാരം)
        "മ" if !matches!(next, "മ" | "പ" | "ഫ" | "ബ" | "ഭ" | "യ" | "വ") => {
            out.push('ം');
        }
        // 'n' stays ന+് before dentals (swantham -> സ്വന്തം, sandhya -> സന്ധ്യ) or geminated ന (nanni -> നന്നി)
        "ന" if !matches!(next, "ത" | "ഥ" | "ദ" | "ധ" | "ന" | "റ") => {
            out.push('ൻ');
        }
        _ => {
            out.push_str(prev);
            out.push('്');
        }
    }
}

fn flush_at_boundary(prev: &str, out: &mut String) {
    match prev {
        "മ" => out.push('ം'),
        "ന" => out.push('ൻ'),
        "ണ" => out.push('ൺ'),
        "ര" => out.push('ർ'),
        "ല" => out.push('ൽ'),
        "ള" => out.push('ൾ'),
        other => {
            out.push_str(other);
            out.push('്');
        }
    }
}

fn match_token(s: &str) -> Option<(usize, AtomKind)> {
    // Longest-match phonetic rules (case-sensitive where Mozhi distinguishes retroflex/aspirated)
    const RULES: &[(&str, AtomKind)] = &[
        // 3-char clusters & vowels
        ("ksh", AtomKind::Consonant("ക്ഷ")),
        ("chh", AtomKind::Consonant("ഛ")),
        ("thh", AtomKind::Consonant("ഥ")),
        ("shh", AtomKind::Consonant("ഷ")),
        // 2-char vowels
        ("aa", AtomKind::Vowel { standalone: "ആ", sign: "ാ" }),
        ("ee", AtomKind::Vowel { standalone: "ഈ", sign: "ീ" }),
        ("ii", AtomKind::Vowel { standalone: "ഈ", sign: "ീ" }),
        ("oo", AtomKind::Vowel { standalone: "ഊ", sign: "ൂ" }),
        ("uu", AtomKind::Vowel { standalone: "ഊ", sign: "ൂ" }),
        ("ae", AtomKind::Vowel { standalone: "ഏ", sign: "േ" }),
        ("ai", AtomKind::Vowel { standalone: "ഐ", sign: "ൈ" }),
        ("au", AtomKind::Vowel { standalone: "ഔ", sign: "ൗ" }),
        ("ou", AtomKind::Vowel { standalone: "ഔ", sign: "ൗ" }),
        ("ow", AtomKind::Vowel { standalone: "ഔ", sign: "ൗ" }),
        // 2-char consonants
        ("kh", AtomKind::Consonant("ഖ")),
        ("gh", AtomKind::Consonant("ഘ")),
        ("ng", AtomKind::Consonant("ങ്ങ")),
        ("ch", AtomKind::Consonant("ച")),
        ("jh", AtomKind::Consonant("ഝ")),
        ("nj", AtomKind::Consonant("ഞ")),
        ("Th", AtomKind::Consonant("ഠ")),
        ("Dh", AtomKind::Consonant("ഢ")),
        ("th", AtomKind::Consonant("ത")),
        ("dh", AtomKind::Consonant("ധ")),
        ("ph", AtomKind::Consonant("ഫ")),
        ("bh", AtomKind::Consonant("ഭ")),
        ("sh", AtomKind::Consonant("ശ")),
        ("Sh", AtomKind::Consonant("ഷ")),
        ("zh", AtomKind::Consonant("ഴ")),
        ("rr", AtomKind::Consonant("റ്റ")),
        // 1-char uppercase (retroflex / long vowels / special)
        ("A", AtomKind::Vowel { standalone: "ആ", sign: "ാ" }),
        ("I", AtomKind::Vowel { standalone: "ഈ", sign: "ീ" }),
        ("U", AtomKind::Vowel { standalone: "ഊ", sign: "ൂ" }),
        ("E", AtomKind::Vowel { standalone: "ഏ", sign: "േ" }),
        ("O", AtomKind::Vowel { standalone: "ഓ", sign: "ോ" }),
        ("R", AtomKind::Vowel { standalone: "ഋ", sign: "ൃ" }),
        ("T", AtomKind::Consonant("ട")),
        ("D", AtomKind::Consonant("ഡ")),
        ("N", AtomKind::Consonant("ണ")),
        ("L", AtomKind::Consonant("ള")),
        ("S", AtomKind::Consonant("ഷ")),
        ("C", AtomKind::Consonant("ഛ")),
        // 1-char lowercase vowels
        ("a", AtomKind::Vowel { standalone: "അ", sign: "" }),
        ("i", AtomKind::Vowel { standalone: "ഇ", sign: "ി" }),
        ("u", AtomKind::Vowel { standalone: "ഉ", sign: "ു" }),
        ("e", AtomKind::Vowel { standalone: "എ", sign: "െ" }),
        ("o", AtomKind::Vowel { standalone: "ഒ", sign: "ൊ" }),
        // 1-char lowercase consonants
        ("k", AtomKind::Consonant("ക")),
        ("g", AtomKind::Consonant("ഗ")),
        ("c", AtomKind::Consonant("ച")),
        ("j", AtomKind::Consonant("ജ")),
        ("t", AtomKind::Consonant("ട")),
        ("d", AtomKind::Consonant("ദ")),
        ("n", AtomKind::Consonant("ന")),
        ("p", AtomKind::Consonant("പ")),
        ("f", AtomKind::Consonant("ഫ")),
        ("b", AtomKind::Consonant("ബ")),
        ("m", AtomKind::Consonant("മ")),
        ("y", AtomKind::Consonant("യ")),
        ("r", AtomKind::Consonant("ര")),
        ("l", AtomKind::Consonant("ല")),
        ("v", AtomKind::Consonant("വ")),
        ("w", AtomKind::Consonant("വ")),
        ("s", AtomKind::Consonant("സ")),
        ("h", AtomKind::Consonant("ഹ")),
        ("z", AtomKind::Consonant("ഴ")),
        ("q", AtomKind::Consonant("ക")),
        ("x", AtomKind::Consonant("ക്ഷ")),
    ];

    for &(pat, kind) in RULES {
        if s.starts_with(pat) {
            return Some((pat.len(), kind));
        }
    }

    // Fallback for uppercase letters not specially mapped above (e.g., "Njan", "MALAYALAM")
    let first = s.chars().next()?;
    if first.is_ascii_uppercase() {
        let lower = first.to_ascii_lowercase();
        let mut buf = [0u8; 4];
        let lower_str = lower.encode_utf8(&mut buf);
        for &(pat, kind) in RULES {
            if pat == lower_str {
                return Some((1, kind));
            }
        }
    }

    None
}