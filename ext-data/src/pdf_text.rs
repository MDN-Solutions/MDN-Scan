//! Text preparation for the PDF reports: what reaches the page is exactly
//! what the embedded fonts can draw, and nothing is lost silently.
//!
//! In order, for each character:
//!
//! 1. Control characters become a space (line breaks are kept).
//! 2. Emoji and pictographs, and the invisible characters that build emoji
//!    sequences (variation selectors, zero-width joiner, keycap, tags), are
//!    removed: reports are technical documents and the fonts have no colour
//!    glyphs. Spaces left doubled by a removal are collapsed.
//! 3. A letter followed by a combining accent (decomposed text, as typed on
//!    some systems) becomes the precomposed letter (`a` + U+0303 → `ã`), so
//!    accents are drawn in place.
//! 4. Invisible format characters (soft hyphen, zero-width space, direction
//!    marks, BOM) are removed; they carry no visible information.
//! 5. Characters with an exact textual equivalent that the font has are
//!    written with it (`℃` → `°C`, `℉` → `°F`, unusual spaces → space).
//! 6. Characters the font draws are kept as they are.
//! 7. Anything else is written as its code point, `[U+6F22]`: visible,
//!    unambiguous and searchable, instead of a `?` that could be mistaken for
//!    part of the data. U+FFFD, which the diagnostic core uses for bytes that
//!    were not valid UTF-8, appears as `[U+FFFD]`.

/// Prepares `text` for a font that draws the characters for which
/// `has_glyph` returns true. Idempotent.
pub(crate) fn prepare(text: &str, has_glyph: impl Fn(char) -> bool) -> String {
    let mut out = String::with_capacity(text.len());
    // Set after a removal: the next space is dropped if one is already there.
    let mut removed = false;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\n' {
            out.push('\n');
            removed = false;
            continue;
        }
        if c.is_control() {
            push_space(&mut out, removed);
            continue;
        }
        if is_emoji(c) || is_invisible_format(c) {
            removed = true;
            continue;
        }
        if let Some(&mark) = chars.peek()
            && let Some(composed) = compose(c, mark).filter(|&p| has_glyph(p))
        {
            chars.next();
            out.push(composed);
            removed = false;
            continue;
        }
        if c.is_whitespace() {
            push_space(&mut out, removed);
            continue;
        }
        if has_glyph(c) {
            out.push(c);
        } else if let Some(text) = equivalent(c).filter(|t| t.chars().all(&has_glyph)) {
            out.push_str(text);
        } else {
            out.push_str(&format!("[U+{:04X}]", u32::from(c)));
        }
        removed = false;
    }
    out
}

fn push_space(out: &mut String, after_removal: bool) {
    if after_removal && (out.is_empty() || out.ends_with([' ', '\n'])) {
        return;
    }
    out.push(' ');
}

/// Emoji, pictographs and the characters that only build emoji sequences.
/// Plain text symbols that also have an emoji form (©, ®, ™, ↔, digits...)
/// are not listed: without the variation selector they are ordinary text.
fn is_emoji(c: char) -> bool {
    matches!(
        u32::from(c),
        0x1_F000..=0x1_FAFF // pictographs, emoticons, transport, flags, symbols
            | 0x2600..=0x27BF // miscellaneous symbols and dingbats (☀ ✓ ❌ ★ ⚠)
            | 0x2B05..=0x2B07
            | 0x2B1B
            | 0x2B1C
            | 0x2B50
            | 0x2B55
            | 0x231A
            | 0x231B
            | 0x23E9..=0x23F3
            | 0x23F8..=0x23FA
            | 0x3030
            | 0x303D
            | 0x3297
            | 0x3299
            | 0xFE0E // text / emoji variation selectors
            | 0xFE0F
            | 0x200D // zero-width joiner
            | 0x20E3 // combining enclosing keycap
            | 0xE_0020..=0xE_007F // tag characters (subdivision flags)
    )
}

/// Format characters with no visible form.
fn is_invisible_format(c: char) -> bool {
    matches!(
        u32::from(c),
        0x00AD | 0x200B | 0x200C | 0x200E | 0x200F | 0x202A..=0x202E | 0x2060..=0x2064 | 0xFEFF
    )
}

/// Exact textual equivalents (Unicode compatibility mappings) of characters
/// that may be missing from the font.
fn equivalent(c: char) -> Option<&'static str> {
    Some(match c {
        '\u{2103}' => "°C",
        '\u{2109}' => "°F",
        '\u{2027}' => "·",
        '\u{212A}' => "K",
        '\u{212B}' => "Å",
        _ => return None,
    })
}

/// Precomposed form of a Latin letter followed by a combining grave, acute,
/// circumflex, tilde, diaeresis or cedilla: every letter of Portuguese, plus
/// the other Latin-1 letters built from the same marks.
fn compose(base: char, mark: char) -> Option<char> {
    let table: &[(char, char)] = match mark {
        '\u{0300}' => &[
            ('a', 'à'),
            ('e', 'è'),
            ('i', 'ì'),
            ('o', 'ò'),
            ('u', 'ù'),
            ('A', 'À'),
            ('E', 'È'),
            ('I', 'Ì'),
            ('O', 'Ò'),
            ('U', 'Ù'),
        ],
        '\u{0301}' => &[
            ('a', 'á'),
            ('e', 'é'),
            ('i', 'í'),
            ('o', 'ó'),
            ('u', 'ú'),
            ('y', 'ý'),
            ('A', 'Á'),
            ('E', 'É'),
            ('I', 'Í'),
            ('O', 'Ó'),
            ('U', 'Ú'),
            ('Y', 'Ý'),
        ],
        '\u{0302}' => &[
            ('a', 'â'),
            ('e', 'ê'),
            ('i', 'î'),
            ('o', 'ô'),
            ('u', 'û'),
            ('A', 'Â'),
            ('E', 'Ê'),
            ('I', 'Î'),
            ('O', 'Ô'),
            ('U', 'Û'),
        ],
        '\u{0303}' => &[
            ('a', 'ã'),
            ('o', 'õ'),
            ('n', 'ñ'),
            ('A', 'Ã'),
            ('O', 'Õ'),
            ('N', 'Ñ'),
        ],
        '\u{0308}' => &[
            ('a', 'ä'),
            ('e', 'ë'),
            ('i', 'ï'),
            ('o', 'ö'),
            ('u', 'ü'),
            ('y', 'ÿ'),
            ('A', 'Ä'),
            ('E', 'Ë'),
            ('I', 'Ï'),
            ('O', 'Ö'),
            ('U', 'Ü'),
        ],
        '\u{0327}' => &[('c', 'ç'), ('C', 'Ç')],
        _ => return None,
    };
    table.iter().find(|(b, _)| *b == base).map(|(_, p)| *p)
}

#[cfg(test)]
mod tests {
    use super::prepare;

    /// Latin-1, general punctuation and a few symbols, like the embedded
    /// Liberation Sans (the real font is checked in `report.rs`).
    fn latin(c: char) -> bool {
        matches!(u32::from(c), 0x20..=0x7E | 0xA0..=0x17F | 0x2013..=0x2026 | 0x20AC | 0x2264 | 0x2265)
            || c == 'Ω'
            || c == '™'
            || c == '\u{0301}'
    }

    #[test]
    fn portuguese_and_technical_text_is_unchanged() {
        let text =
            "Ação, coração, pôr, avô, VOCÊ, Conceição — 12,5 °C ± 0,1; ≤ 3 Ω; 50 µs; nº 7, 1ª";
        assert_eq!(prepare(text, latin), text);
    }

    #[test]
    fn decomposed_accents_are_composed() {
        // "Conceição", "Você", "À", "pé" in NFD.
        let nfd = "Concei\u{0063}\u{0327}a\u{0303}o, Voc\u{0065}\u{0302}, A\u{0300}, pe\u{0301}";
        assert_eq!(prepare(nfd, latin), "Conceição, Você, À, pé");
        // A mark with no precomposed form is kept when the font draws it.
        assert_eq!(prepare("x\u{0301}", latin), "x\u{0301}");
        // ...and shown by code point when it does not.
        assert_eq!(prepare("x\u{0303}", latin), "x[U+0303]");
    }

    #[test]
    fn emoji_and_sequences_are_removed_without_double_spaces() {
        assert_eq!(prepare("Carro 🚗 ok", latin), "Carro ok");
        assert_eq!(prepare("👍 Revisado", latin), "Revisado");
        assert_eq!(prepare("Feito ✅", latin), "Feito ");
        // Family (ZWJ sequence), flag, keycap, skin tone, variation selector.
        assert_eq!(
            prepare(
                "a 👨\u{200D}👩\u{200D}👧 b 🇧🇷 c 1\u{FE0F}\u{20E3} d 👍🏽 e ⚠\u{FE0F} f",
                latin
            ),
            "a b c 1 d e f"
        );
        // Text symbols with an emoji form stay as text.
        assert_eq!(prepare("© ® ™", latin), "© ® ™");
    }

    #[test]
    fn missing_characters_are_shown_by_code_point() {
        assert_eq!(prepare("ECU 漢字", latin), "ECU [U+6F22][U+5B57]");
        assert_eq!(prepare("bytes \u{FFFD}", latin), "bytes [U+FFFD]");
    }

    #[test]
    fn exact_equivalents_replace_missing_unit_symbols() {
        assert_eq!(prepare("90 ℃ e 194 ℉", latin), "90 °C e 194 °F");
    }

    #[test]
    fn control_and_invisible_characters() {
        assert_eq!(prepare("a\tb\u{7}c\nd", latin), "a b c\nd");
        assert_eq!(prepare("pa\u{00AD}la\u{200B}vra\u{FEFF}", latin), "palavra");
        assert_eq!(prepare("a\u{2003}b", latin), "a b");
    }

    #[test]
    fn preparing_twice_changes_nothing() {
        for text in [
            "Carro 🚗 ok",
            "ECU 漢",
            "90 ℃",
            "Conce\u{0327}a\u{0303}o",
            "a\u{7}b",
        ] {
            let once = prepare(text, latin);
            assert_eq!(prepare(&once, latin), once, "{text:?}");
        }
    }
}
