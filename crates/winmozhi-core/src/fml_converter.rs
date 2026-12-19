/// Converts Malayalam Unicode text to legacy 8-bit ML-TT / FML-TT visual font strings.
pub struct FmlConverter;

impl FmlConverter {
    pub fn convert_to_ml(unicode: &str) -> String {
        convert_with_table(unicode, false)
    }

    pub fn convert_to_fml(unicode: &str) -> String {
        convert_with_table(unicode, true)
    }
}

/// Visual-order reordering + longest-glyph replacement for ML-TT / FML-TT fonts.
fn convert_with_table(input: &str, fml_mode: bool) -> String {
    if input.is_empty() {
        return String::new();
    }

    // Step 1: Reorder pre-base visual signs ('െ', 'േ', 'ൈ', 'ൊ', 'ോ', 'ൌ', and '്ര')
    let reordered = reorder_visual_signs(input);

    // Step 2: Longest-match replacement from Malayalam Unicode -> ML/FML glyph string
    let mut out = String::with_capacity(reordered.len());
    let mut i = 0;

    while i < reordered.len() {
        if let Some((consumed, glyph)) = match_glyph(&reordered[i..], fml_mode) {
            out.push_str(glyph);
            i += consumed;
        } else {
            let ch = reordered[i..].chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
        }
    }

    out
}

fn reorder_visual_signs(input: &str) -> String {
    let chars: Vec<char> = input.chars().collect();
    let mut out: Vec<char> = Vec::with_capacity(chars.len());
    let mut i = 0;

    while i < chars.len() {
        let ch = chars[i];

        // Handle post-base '്ര' (virama + ra) wrapping before the preceding consonant
        if ch == '്' && i + 1 < chars.len() && chars[i + 1] == 'ര' {
            if let Some(last) = out.pop() {
                out.push('\u{E001}'); // internal marker for pre-base '്ര' glyph
                out.push(last);
                i += 2;
                continue;
            }
        }

        // Handle pre-base vowel signs
        match ch {
            'െ' | 'േ' | 'ൈ' => {
                if let Some(base_start) = find_syllable_start(&out) {
                    if ch == 'ൈ' {
                        out.insert(base_start, 'െ');
                        out.insert(base_start, 'െ');
                    } else {
                        out.insert(base_start, ch);
                    }
                } else {
                    out.push(ch);
                }
            }
            'ൊ' => {
                if let Some(base_start) = find_syllable_start(&out) {
                    out.insert(base_start, 'െ');
                }
                out.push('ാ');
            }
            'ോ' => {
                if let Some(base_start) = find_syllable_start(&out) {
                    out.insert(base_start, 'േ');
                }
                out.push('ാ');
            }
            'ൌ' => {
                if let Some(base_start) = find_syllable_start(&out) {
                    out.insert(base_start, 'െ');
                }
                out.push('ൗ');
            }
            _ => out.push(ch),
        }

        i += 1;
    }

    out.into_iter().collect()
}

fn find_syllable_start(out: &[char]) -> Option<usize> {
    if out.is_empty() {
        return None;
    }
    let mut idx = out.len() - 1;
    while idx > 0 {
        if out[idx - 1] == '്' {
            idx = idx.saturating_sub(2);
        } else if out[idx - 1] == '\u{E001}' {
            idx -= 1;
        } else {
            break;
        }
    }
    Some(idx)
}

fn match_glyph(s: &str, fml_mode: bool) -> Option<(usize, &'static str)> {
    // Common conjuncts & standard ML-TT / FML-TT core glyph mappings
    const COMMON: &[(&str, &str)] = &[
        // Conjuncts (longest first)
        ("ക്ഷ", "£"),
        ("ക്ക", "¡"),
        ("ങ്ങ", "§"),
        ("ച്ച", "¨"),
        ("ജ്ജ", "Ö"),
        ("ഞ്ഞ", "ª"),
        ("ട്ട", "«"),
        ("ണ്ണ", "®"),
        ("ത്ത", "¯"),
        ("ദ്ധ", "²"),
        ("ന്ന", "¶"),
        ("പ്പ", "¸"),
        ("മ്മ", "½"),
        ("യ്യ", "¿"),
        ("ല്ല", "Ã"),
        ("ള്ള", "Å"),
        ("റ്റ", "ä"),
        ("ണ്ട", "ï"),
        ("ന്ത", "´"),
        ("മ്പ", "¼"),
        ("ങ്ക", "¦"),
        ("ഞ്ച", "©"),
        // Vowels
        ("അ", "A"),
        ("ആ", "B"),
        ("ഇ", "C"),
        ("ഈ", "Cu"),
        ("ഉ", "D"),
        ("ഊ", "Du"),
        ("ഋ", "E"),
        ("എ", "F"),
        ("ഏ", "G"),
        ("ഐ", "sF"),
        ("ഒ", "H"),
        ("ഓ", "Hm"),
        ("ഔ", "Hu"),
        // Consonants
        ("ക", "I"),
        ("ഖ", "J"),
        ("ഗ", "K"),
        ("ഘ", "L"),
        ("ങ", "M"),
        ("ച", "N"),
        ("ഛ", "O"),
        ("ജ", "P"),
        ("ഝ", "Q"),
        ("ഞ", "R"),
        ("ട", "S"),
        ("ഠ", "T"),
        ("ഡ", "U"),
        ("ഢ", "V"),
        ("ണ", "W"),
        ("ത", "X"),
        ("ഥ", "Y"),
        ("ദ", "Z"),
        ("ധ", "["),
        ("ന", "\\"),
        ("പ", "]"),
        ("ഫ", "^"),
        ("ബ", "_"),
        ("ഭ", "`"),
        ("മ", "a"),
        ("യ", "b"),
        ("ര", "c"),
        ("ല", "d"),
        ("വ", "e"),
        ("ശ", "f"),
        ("ഷ", "g"),
        ("സ", "h"),
        ("ഹ", "i"),
        ("ള", "j"),
        ("ഴ", "k"),
        ("റ", "l"),
        // Vowel signs & modifiers
        ("ാ", "m"),
        ("ി", "n"),
        ("ീ", "o"),
        ("ു", "p"),
        ("ൂ", "q"),
        ("ൃ", "r"),
        ("െ", "s"),
        ("േ", "t"),
        ("ൗ", "u"),
        ("ം", "w"),
        ("ഃ", "x"),
        ("്", "v"),
        ("\u{E001}", "{"), // pre-base '്ര'
        // Chillus
        ("ൺ", "¬"),
        ("ൻ", "³"),
        ("ർ", "À"),
        ("ൽ", "Â"),
        ("ൾ", "Ä"),
    ];

    // FML uses alternate extended slots for a few symbols/chillus when needed
    if fml_mode {
        const FML_OVERRIDES: &[(&str, &str)] = &[
            ("ർ", "À"),
            ("ൽ", "Â"),
            ("ൾ", "Ä"),
            ("ൻ", "³"),
            ("ൺ", "¬"),
        ];
        for &(pat, glyph) in FML_OVERRIDES {
            if s.starts_with(pat) {
                return Some((pat.len(), glyph));
            }
        }
    }

    for &(pat, glyph) in COMMON {
        if s.starts_with(pat) {
            return Some((pat.len(), glyph));
        }
    }

    None
}