/// Phonetic Manglish -> Malayalam parser following Mozhi rules + everyday shortcuts.
pub struct SimpleMozhiParser;

#[derive(Clone, Copy)]
enum AtomKind {
    Vowel {
        standalone: &'static str,
        sign: &'static str,
    },
    Consonant(&'static str),
}

impl SimpleMozhiParser {
    pub fn parse(input: &str) -> String {
        let trimmed = input.trim();
        if trimmed.is_empty() {
            return String::new();
        }
        if let Some(shortcut) = casual_shortcut(trimmed) {
            return shortcut.to_string();
        }
        Self::parse_phonetic(trimmed)
    }

    /// Generates primary + common alternate Malayalam spellings for offline usage.
    pub fn parse_variants(input: &str) -> Vec<String> {
        let trimmed = input.trim();
        if trimmed.is_empty() {
            return Vec::new();
        }
        let mut out = Vec::with_capacity(3);
        let primary = Self::parse(trimmed);
        if !primary.is_empty() {
            out.push(primary);
        }

        let phonetic = Self::parse_phonetic(trimmed);
        if !phonetic.is_empty() && !out.contains(&phonetic) {
            out.push(phonetic);
        }

        if let Some(stem) = trimmed.strip_suffix("llam") {
            let alt = format!("{stem}LLam");
            let parsed_alt = Self::parse_phonetic(&alt);
            if !parsed_alt.is_empty() && !out.contains(&parsed_alt) {
                out.push(parsed_alt);
            }
        } else if let Some(stem) = trimmed.strip_suffix("lam") {
            let alt = format!("{stem}Lam");
            let parsed_alt = Self::parse_phonetic(&alt);
            if !parsed_alt.is_empty() && !out.contains(&parsed_alt) {
                out.push(parsed_alt);
            }
        }
        out
    }

    pub fn parse_phonetic(input: &str) -> String {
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
                            flush_before_consonant(prev, cons, &mut out);
                        }
                        pending_consonant = Some(cons);
                    }
                }
                i += token_len;
            } else {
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

fn casual_shortcut(word: &str) -> Option<&'static str> {
    match word.to_ascii_lowercase().as_str() {
        "njan" | "njaan" => Some("ഞാൻ"),
        "nammal" => Some("നമ്മൾ"),
        "ningal" => Some("നിങ്ങൾ"),
        "malayalam" => Some("മലയാളം"),
        "keralam" => Some("കേരളം"),
        "namaskaram" | "namaskaaram" => Some("നമസ്കാരം"),
        "sukham" | "sugham" => Some("സുഖം"),
        "sukhamano" | "sukhamaano" | "sughamano" => Some("സുഖമാണോ"),
        "sukhamaanu" | "sukhamanu" => Some("സുഖമാണ്"),
        "evide" | "evde" => Some("എവിടെ"),
        "entha" | "enthaa" => Some("എന്താ"),
        "enthu" => Some("എന്ത്"),
        "enthina" | "enthinaa" => Some("എന്തിനാ"),
        "engane" => Some("എങ്ങനെ"),
        "eppol" | "eppo" => Some("എപ്പോൾ"),
        "ippol" | "ippo" => Some("ഇപ്പോൾ"),
        "nanni" => Some("നന്ദി"),
        "shari" | "sari" => Some("ശരി"),
        "pakshe" => Some("പക്ഷേ"),
        "pinne" => Some("പിന്നെ"),
        "kaanam" | "kanam" => Some("കാണാം"),
        "pokaam" | "pokam" => Some("പോകാം"),
        "varaam" | "varam" => Some("വരാം"),
        "cheyyam" | "cheyam" => Some("ചെയ്യാം"),
        "ariyilla" | "ariyathilla" => Some("അറിയില്ല"),
        "ariyaam" | "ariyam" => Some("അറിയാം"),
        "manasilayo" | "manasilaayo" => Some("മനസ്സിലായോ"),
        "ishtam" => Some("ഇഷ്ടം"),
        "sneham" => Some("സ്നേഹം"),
        "veedu" => Some("വീട്"),
        "vellam" => Some("വെള്ളം"),
        "aanu" | "anu" => Some("ആണ്"),
        "undo" => Some("ഉണ്ടോ"),
        "undu" => Some("ഉണ്ട്"),
        "illa" => Some("ഇല്ല"),
        "mathi" => Some("മതി"),
        "venam" => Some("വേണം"),
        "venda" => Some("വേണ്ട"),
        "achan" => Some("അച്ഛൻ"),
        "chettan" | "chetan" => Some("ചേട്ടൻ"),
        "chechi" => Some("ചേച്ചി"),
        "kutti" => Some("കുട്ടി"),
        _ => None,
    }
}

fn flush_before_consonant(prev: &str, next: &str, out: &mut String) {
    match prev {
        "മ" if !matches!(next, "മ" | "പ" | "ഫ" | "ബ" | "ഭ" | "യ" | "വ") => {
            out.push('ം');
        }
        "ന" if !matches!(next, "ത" | "ഥ" | "ദ" | "ധ" | "ന" | "റ" | "ട") => {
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
    const RULES: &[(&str, AtomKind)] = &[
        ("ksh", AtomKind::Consonant("ക്ഷ")),
        ("chh", AtomKind::Consonant("ഛ")),
        ("thh", AtomKind::Consonant("ഥ")),
        ("shh", AtomKind::Consonant("ഷ")),
        (
            "aa",
            AtomKind::Vowel {
                standalone: "ആ",
                sign: "ാ",
            },
        ),
        (
            "ee",
            AtomKind::Vowel {
                standalone: "ഈ",
                sign: "ീ",
            },
        ),
        (
            "ii",
            AtomKind::Vowel {
                standalone: "ഈ",
                sign: "ീ",
            },
        ),
        (
            "oo",
            AtomKind::Vowel {
                standalone: "ഊ",
                sign: "ൂ",
            },
        ),
        (
            "uu",
            AtomKind::Vowel {
                standalone: "ഊ",
                sign: "ൂ",
            },
        ),
        (
            "ae",
            AtomKind::Vowel {
                standalone: "ഏ",
                sign: "േ",
            },
        ),
        (
            "ai",
            AtomKind::Vowel {
                standalone: "ഐ",
                sign: "ൈ",
            },
        ),
        (
            "au",
            AtomKind::Vowel {
                standalone: "ഔ",
                sign: "ൗ",
            },
        ),
        (
            "ou",
            AtomKind::Vowel {
                standalone: "ഔ",
                sign: "ൗ",
            },
        ),
        (
            "ow",
            AtomKind::Vowel {
                standalone: "ഔ",
                sign: "ൗ",
            },
        ),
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
        (
            "A",
            AtomKind::Vowel {
                standalone: "ആ",
                sign: "ാ",
            },
        ),
        (
            "I",
            AtomKind::Vowel {
                standalone: "ഈ",
                sign: "ീ",
            },
        ),
        (
            "U",
            AtomKind::Vowel {
                standalone: "ഊ",
                sign: "ൂ",
            },
        ),
        (
            "E",
            AtomKind::Vowel {
                standalone: "ഏ",
                sign: "േ",
            },
        ),
        (
            "O",
            AtomKind::Vowel {
                standalone: "ഓ",
                sign: "ോ",
            },
        ),
        (
            "R",
            AtomKind::Vowel {
                standalone: "ഋ",
                sign: "ൃ",
            },
        ),
        ("T", AtomKind::Consonant("ട")),
        ("D", AtomKind::Consonant("ഡ")),
        ("N", AtomKind::Consonant("ണ")),
        ("L", AtomKind::Consonant("ള")),
        ("S", AtomKind::Consonant("ഷ")),
        ("C", AtomKind::Consonant("ഛ")),
        (
            "a",
            AtomKind::Vowel {
                standalone: "അ",
                sign: "",
            },
        ),
        (
            "i",
            AtomKind::Vowel {
                standalone: "ഇ",
                sign: "ി",
            },
        ),
        (
            "u",
            AtomKind::Vowel {
                standalone: "ഉ",
                sign: "ു",
            },
        ),
        (
            "e",
            AtomKind::Vowel {
                standalone: "എ",
                sign: "െ",
            },
        ),
        (
            "o",
            AtomKind::Vowel {
                standalone: "ഒ",
                sign: "ൊ",
            },
        ),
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
