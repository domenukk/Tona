//! Pure-Rust singing G2P phonemizer and `ZHEN_PHONE_SET` vocabulary for `TechSinger` SVS.
//!
//! Converts English, Japanese Hepburn/Kunrei romaji, German umlaut/`ß`, vowel-tag, and
//! multilingual CV-mora lyric syllables into ARPAbet/Pinyin tokens matching `TechSinger`'s
//! 126-entry embedding vocabulary (`0=<pad>`, `1=<EOS>`, `2=<UNK>`, `3..125=ZHEN_PHONE_SET`),
//! with melisma (`_`) coda deferral so slurred vowels stay open across pitch glides and
//! articulate final consonants cleanly at the end of the melisma chain.

mod english_g2p;
mod lexicon;

use alloc::{string::String, vec, vec::Vec};
use std::path::Path;

use hashbrown::HashMap;

pub use self::lexicon::ZHEN_PHONE_SET;
use self::{
    english_g2p::{
        is_ascii_vowel, orthographic_g2p, single_consonant_phone, try_phonemize_inflection,
    },
    lexicon::{lookup_bisillabic_pair, lookup_lexicon, lookup_trisyllabic},
};
use crate::dsp::vocal_synth::sung_syllables::japanese_mora::{
    JapaneseCoda, JapaneseMora, JapaneseOnset, JapaneseVowel, is_japanese_romaji_phrase,
    parse_japanese_mora,
};

/// Reserved padding token ID (`0`).
pub const PHONE_PAD_ID: usize = 0;
/// Reserved unknown token ID (`2`).
pub const PHONE_UNK_ID: usize = 2;
/// Silence / inter-phrase pause phoneme token.
pub const SILENCE_PHONE: &str = "<SP>";
/// Note-type code for silence / rest (`<SP>` / `<AP>`, `midi = 0`).
pub const NOTE_TYPE_REST: usize = 1;
/// Note-type code for a normal articulated lyric syllable.
pub const NOTE_TYPE_LYRIC: usize = 2;
/// Note-type code for a slurred melisma continuation (`_`).
pub const NOTE_TYPE_SLUR: usize = 3;

/// Phoneme-to-ID lookup table for `TechSinger`'s `s1.encoder.emb.weight` (`[126, 256]`).
#[derive(Debug, Clone)]
pub struct PhoneVocabulary {
    token_to_id: HashMap<String, usize>,
}

impl PhoneVocabulary {
    /// Parses a `phone_set.json` UTF-8 string into a [`PhoneVocabulary`].
    ///
    /// # Errors
    /// Returns an error string if the JSON is invalid or contains zero tokens.
    pub fn from_json_str(raw: &str) -> Result<Self, String> {
        let tokens = serde_json::from_str::<Vec<String>>(raw)
            .map_err(|err| alloc::format!("Invalid phone_set.json: {err}"))?;
        if tokens.is_empty() {
            return Err(String::from(
                "phone_set.json must contain at least one token",
            ));
        }
        Ok(Self::from_token_iter(tokens.iter().map(String::as_str)))
    }

    /// Parses raw UTF-8 `phone_set.json` bytes into a [`PhoneVocabulary`].
    ///
    /// # Errors
    /// Returns an error string if the bytes are not valid UTF-8, invalid JSON, or empty.
    pub fn from_json_bytes(raw: &[u8]) -> Result<Self, String> {
        let text = core::str::from_utf8(raw)
            .map_err(|err| alloc::format!("phone_set.json is not valid UTF-8: {err}"))?;
        Self::from_json_str(text)
    }

    /// Builds the vocabulary from an optional `phone_set.json` path, falling back cleanly to
    /// the compiled-in [`ZHEN_PHONE_SET`] table.
    #[must_use]
    pub fn from_json_or_builtin(json_path: Option<&Path>) -> Self {
        if let Some(path) = json_path
            && path.is_file()
        {
            match std::fs::read_to_string(path) {
                Ok(raw) => match Self::from_json_str(&raw) {
                    Ok(vocab) => return vocab,
                    Err(err) => {
                        crate::logging::debug!("{err} at {}; using builtin table", path.display());
                    }
                },
                Err(err) => {
                    crate::logging::debug!(
                        "Failed reading phone_set.json at {} ({err}); using builtin table",
                        path.display()
                    );
                }
            }
        }
        Self::builtin()
    }

    /// Returns the compiled-in 126-token `TechSinger` vocabulary.
    #[must_use]
    pub fn builtin() -> Self {
        Self::from_token_iter(ZHEN_PHONE_SET.iter().copied())
    }

    /// Computes a deterministic 64-bit FNV-1a fingerprint over every `(phone, id)` entry.
    #[must_use]
    pub fn fingerprint(&self) -> u64 {
        let mut entries: Vec<(&str, usize)> = self
            .token_to_id
            .iter()
            .map(|(k, &v)| (k.as_str(), v))
            .collect();
        entries.sort_by_key(|&(k, v)| (v, k));
        let mut h = 0xcbf2_9ce4_8422_2325_u64;
        for (tok, id) in entries {
            for &b in tok.as_bytes() {
                h ^= u64::from(b);
                h = h.wrapping_mul(0x0100_0000_01b3);
            }
            for &b in &(id as u64).to_le_bytes() {
                h ^= u64::from(b);
                h = h.wrapping_mul(0x0100_0000_01b3);
            }
        }
        h
    }

    fn from_token_iter<'a>(iter: impl Iterator<Item = &'a str>) -> Self {
        let mut token_to_id = HashMap::with_capacity(132);
        token_to_id.insert(String::from("<pad>"), PHONE_PAD_ID);
        token_to_id.insert(String::from("<EOS>"), 1);
        token_to_id.insert(String::from("<UNK>"), PHONE_UNK_ID);
        for (idx, tok) in iter.enumerate() {
            token_to_id.entry(String::from(tok)).or_insert(idx + 3);
        }
        Self { token_to_id }
    }

    /// Maps a phoneme symbol to its embedding row ID (`0..126`).
    #[must_use]
    pub fn id_of(&self, phone: &str) -> usize {
        self.token_to_id.get(phone).copied().unwrap_or(PHONE_UNK_ID)
    }
}

/// Returns `true` when `phone` is a sustained vocalic nucleus (`ARPAbet` vowel or Pinyin rime).
#[must_use]
pub fn is_vowel_phone(phone: &str) -> bool {
    if matches!(phone, "<SP>" | "<AP>" | "<pad>" | "<EOS>" | "<UNK>") {
        return false;
    }
    let bytes = phone.as_bytes();
    if bytes.is_empty() {
        return false;
    }
    if bytes[0].is_ascii_uppercase() {
        return matches!(bytes[0], b'A' | b'E' | b'I' | b'O' | b'U');
    }
    matches!(bytes[0], b'a' | b'e' | b'i' | b'o' | b'u' | b'v')
}

/// Returns `true` when `phone` is a strictly voiceless obstruent, fricative, or aspirate
/// that must be rendered with `f0 = 0` (`HifiGAN_NSF` unvoiced noise excitation, zero sine buzz).
#[must_use]
pub fn is_unvoiced_consonant_phone(phone: &str) -> bool {
    matches!(
        phone,
        "P" | "T"
            | "K"
            | "F"
            | "TH"
            | "S"
            | "SH"
            | "CH"
            | "HH"
            | "p"
            | "t"
            | "k"
            | "f"
            | "s"
            | "sh"
            | "ch"
            | "c"
            | "q"
            | "x"
            | "z"
            | "zh"
            | "j"
            | "h"
            | "<SP>"
            | "<AP>"
    )
}

/// Phonemized note entry with `note_type` (`NOTE_TYPE_LYRIC` or `NOTE_TYPE_SLUR`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyllablePhonemes {
    /// Sequence of `ZHEN_PHONE_SET` phoneme symbols for this note.
    pub phones: Vec<&'static str>,
    /// `NOTE_TYPE_LYRIC` (`2`) for new syllable onsets or `NOTE_TYPE_SLUR` (`3`) for `_` melismas.
    pub note_type: usize,
    /// `true` when the initial consonant is a Japanese alveolar flap (`ra/ri/ru/re/ro/ryu` -> `"L"`),
    /// bounded to `4..=MAX_TAP_ONSET_FRAMES` (`21–27 ms`).
    pub tap_onset: bool,
}

/// Converts one structurally parsed [`JapaneseMora`] into pure-5-vowel `ARPAbet` tokens matching
/// `TechSinger`'s English studio speakers (hard velar `G` before `e`/`i`, palatal glide `Y` on
/// `ryu`/`kya`/`nyo`, pure monophthong `/a, i, ɯ, e, o/`, and geminate sokuon stop closure).
#[must_use]
fn japanese_mora_to_arpabet(mora: JapaneseMora, raw_lower: &str) -> Vec<&'static str> {
    let mut out = Vec::with_capacity(4);
    let is_particle_wo = raw_lower == "wo";
    if !is_particle_wo {
        match mora.onset {
            JapaneseOnset::None => {}
            JapaneseOnset::K => out.push("K"),
            JapaneseOnset::G => out.push("G"),
            JapaneseOnset::S => out.push("S"),
            JapaneseOnset::Z => out.push("Z"),
            JapaneseOnset::Sh => out.push("SH"),
            JapaneseOnset::J => out.push("JH"),
            JapaneseOnset::T => out.push("T"),
            JapaneseOnset::D => out.push("D"),
            JapaneseOnset::Ch => out.push("CH"),
            JapaneseOnset::Ts => out.extend_from_slice(&["T", "S"]),
            JapaneseOnset::N => out.push("N"),
            JapaneseOnset::H => out.push("HH"),
            JapaneseOnset::F => out.push("F"),
            JapaneseOnset::B => out.push("B"),
            JapaneseOnset::P => out.push("P"),
            JapaneseOnset::M => out.push("M"),
            JapaneseOnset::Y => out.push("Y"),
            JapaneseOnset::R => out.push("L"),
            JapaneseOnset::W => out.push("W"),
            JapaneseOnset::V => out.push("V"),
        }
        // Only add palatal glide `Y` for non-postalveolar onsets (`SH`/`CH`/`JH` already encode it).
        if mora.palatalized
            && !matches!(
                mora.onset,
                JapaneseOnset::None | JapaneseOnset::Sh | JapaneseOnset::Ch | JapaneseOnset::J
            )
        {
            out.push("Y");
        }
    }

    if let Some(vowel) = mora.vowel {
        let v_phone = match vowel {
            JapaneseVowel::A => "AA1",
            JapaneseVowel::I => "IY1",
            JapaneseVowel::U => "UW1",
            JapaneseVowel::E => "EH1",
            JapaneseVowel::O => "OW1",
        };
        out.push(v_phone);
    }

    match mora.coda {
        JapaneseCoda::Open => {}
        JapaneseCoda::MoraicNasal => out.push("N"),
        JapaneseCoda::GeminateStop(c) => match c {
            b'p' => out.push("P"),
            b'k' => out.push("K"),
            b's' => out.push("S"),
            _ => out.push("T"),
        },
    }
    out
}

fn has_english_bisillabic_or_single_lexicon_match(syllables: &[&str]) -> bool {
    let active: Vec<&str> = syllables
        .iter()
        .map(|s| s.trim())
        .filter(|&s| !s.is_empty() && s != "_")
        .collect();
    if active.len() == 1 {
        let clean = fold_ascii_lower(active[0]);
        return lookup_lexicon(&clean).is_some();
    }
    active
        .windows(2)
        .any(|w| lookup_bisillabic_pair(w[0], w[1]).is_some())
        || active
            .windows(3)
            .any(|w| lookup_trisyllabic(w[0], w[1], w[2]).is_some())
}

/// Phonemizes a sequence of lyric syllables with melisma coda deferral.
///
/// Supports `-` splits, `_` melismas, `#aah` vowel tags, English orthography, Japanese
/// Hepburn/Kunrei romaji phrases, German umlauts/`ß`, and CV morae.
#[must_use]
pub fn phonemize_syllable_sequence(
    syllables: &[&str],
    vowel_hint: Option<&str>,
) -> Vec<SyllablePhonemes> {
    let default_vowel = vowel_hint_to_phone(vowel_hint.unwrap_or("aah"));
    let count = syllables.len();
    let mut raw_phones: Vec<Vec<&'static str>> = vec![Vec::new(); count];
    let mut is_melisma = vec![false; count];
    let mut is_jp_tap_onset = vec![false; count];

    if is_japanese_romaji_phrase(syllables)
        && !has_english_bisillabic_or_single_lexicon_match(syllables)
    {
        for idx in 0..count {
            let trimmed = syllables[idx].trim();
            if trimmed == "_" {
                is_melisma[idx] = true;
                continue;
            }
            if trimmed.starts_with('#') {
                raw_phones[idx] = vec![vowel_hint_to_phone(trimmed)];
                continue;
            }
            let next_non_mel = ((idx + 1)..count)
                .map(|k| syllables[k].trim())
                .find(|&s| !s.is_empty() && s != "_");
            if let Some(mora) = parse_japanese_mora(trimmed, next_non_mel) {
                let lower = fold_ascii_lower(trimmed);
                is_jp_tap_onset[idx] = lower != "wo" && matches!(mora.onset, JapaneseOnset::R);
                let mut phones = japanese_mora_to_arpabet(mora, &lower);
                if phones.is_empty() {
                    phones.push(default_vowel);
                }
                raw_phones[idx] = phones;
            } else {
                raw_phones[idx] =
                    phonemize_single_token_with_context(trimmed, default_vowel, false);
            }
        }
    } else {
        let mut idx = 0usize;
        while idx < count {
            let trimmed = syllables[idx].trim();
            if trimmed == "_" {
                is_melisma[idx] = true;
                idx += 1;
                continue;
            }
            // Check 3- and 2-part hyphenated English words across optional `_` melismas.
            if let Some(i1) = ((idx + 1)..count).find(|&k| syllables[k].trim() != "_") {
                if let Some(i2) = ((i1 + 1)..count).find(|&k| syllables[k].trim() != "_")
                    && let Some((p0, p1, p2)) =
                        lookup_trisyllabic(trimmed, syllables[i1].trim(), syllables[i2].trim())
                {
                    raw_phones[idx] = p0.to_vec();
                    is_melisma[(idx + 1)..i1].fill(true);
                    raw_phones[i1] = p1.to_vec();
                    is_melisma[(i1 + 1)..i2].fill(true);
                    raw_phones[i2] = p2.to_vec();
                    idx = i2 + 1;
                    continue;
                }
                if let Some((p0, p1)) = lookup_bisillabic_pair(trimmed, syllables[i1].trim()) {
                    raw_phones[idx] = p0.to_vec();
                    is_melisma[(idx + 1)..i1].fill(true);
                    raw_phones[i1] = p1.to_vec();
                    idx = i1 + 1;
                    continue;
                }
            }
            let prev_non_mel_was_open_stem = idx > 0
                && (0..idx)
                    .rev()
                    .find(|&k| !is_melisma[k])
                    .is_some_and(|prev_k| {
                        let prev_tok = syllables[prev_k].trim();
                        matches!(prev_tok.len(), 1..=4)
                            && prev_tok.bytes().all(|b| b.is_ascii_alphabetic())
                    });
            raw_phones[idx] = phonemize_single_token_with_context(
                trimmed,
                default_vowel,
                prev_non_mel_was_open_stem,
            );
            idx += 1;
        }
    }

    resolve_melisma_coda_deferral(&raw_phones, &is_melisma, &is_jp_tap_onset, default_vowel)
}

/// Resolves `_` melisma runs: keeps syllable onset + nucleus on the first note, holds the nucleus
/// vowel across intermediate `_` notes, and defers coda consonants onto the final `_` note.
fn resolve_melisma_coda_deferral(
    raw_phones: &[Vec<&'static str>],
    is_melisma: &[bool],
    is_jp_tap_onset: &[bool],
    default_vowel: &'static str,
) -> Vec<SyllablePhonemes> {
    let count = raw_phones.len();
    let mut out = Vec::with_capacity(count);
    let mut i = 0usize;
    let mut last_vowel = default_vowel;
    while i < count {
        if is_melisma[i] {
            out.push(SyllablePhonemes {
                phones: vec![last_vowel],
                note_type: NOTE_TYPE_SLUR,
                tap_onset: false,
            });
            i += 1;
            continue;
        }
        let mut mel_end = i + 1;
        while mel_end < count && is_melisma[mel_end] {
            mel_end += 1;
        }
        let phones = &raw_phones[i];
        let tap_onset = is_jp_tap_onset[i];
        if let Some(&v) = phones.iter().rev().find(|&&p| is_vowel_phone(p)) {
            last_vowel = v;
        }
        if mel_end == i + 1 {
            out.push(SyllablePhonemes {
                phones: phones.clone(),
                note_type: NOTE_TYPE_LYRIC,
                tap_onset,
            });
            i += 1;
        } else {
            let last_v_pos = phones.iter().rposition(|&p| is_vowel_phone(p));
            let (head_phones, coda_phones): (Vec<&'static str>, Vec<&'static str>) =
                match last_v_pos {
                    Some(vp) if vp + 1 < phones.len() => {
                        (phones[..=vp].to_vec(), phones[vp + 1..].to_vec())
                    }
                    _ => (phones.clone(), Vec::new()),
                };
            out.push(SyllablePhonemes {
                phones: head_phones,
                note_type: NOTE_TYPE_LYRIC,
                tap_onset,
            });
            for m_idx in (i + 1)..mel_end {
                let is_last_mel = m_idx + 1 == mel_end;
                let mut mp = vec![last_vowel];
                if is_last_mel && !coda_phones.is_empty() {
                    mp.extend_from_slice(&coda_phones);
                }
                out.push(SyllablePhonemes {
                    phones: mp,
                    note_type: NOTE_TYPE_SLUR,
                    tap_onset: false,
                });
            }
            i = mel_end;
        }
    }
    out
}

#[must_use]
pub fn vowel_hint_to_phone(hint: &str) -> &'static str {
    let bytes = hint.trim().trim_start_matches('#').as_bytes();
    match bytes {
        b"ooh" | b"oo" | b"u" | b"uw" | b"OOH" | b"OO" => "UW1",
        b"eh" | b"e" | b"EH" | b"E" => "EH1",
        b"ee" | b"iy" | b"i" | b"EE" | b"IY" => "IY1",
        b"oh" | b"ow" | b"o" | b"oa" | b"OH" | b"OW" => "OW1",
        _ => "AA1",
    }
}

pub(super) fn fold_ascii_lower(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            'A'..='Z' => out.push(ch.to_ascii_lowercase()),
            'a'..='z' => out.push(ch),
            'ß' | 'ẞ' => out.push_str("ss"),
            'á' | 'à' | 'â' | 'ä' | 'ã' | 'å' | 'Á' | 'À' | 'Â' | 'Ä' => out.push('a'),
            'é' | 'è' | 'ê' | 'ë' | 'É' | 'È' | 'Ê' | 'Ë' => out.push('e'),
            'í' | 'ì' | 'î' | 'ï' | 'Í' | 'Ì' | 'Î' | 'Ï' => out.push('i'),
            'ó' | 'ò' | 'ô' | 'ö' | 'õ' | 'Ó' | 'Ò' | 'Ô' | 'Ö' => out.push('o'),
            'ú' | 'ù' | 'û' | 'ü' | 'Ú' | 'Ù' | 'Û' | 'Ü' => out.push('u'),
            'ñ' | 'Ñ' => out.push('n'),
            'ç' | 'Ç' => out.push('s'),
            _ => {}
        }
    }
    out
}

fn has_german_diacritic(raw: &str) -> bool {
    raw.chars()
        .any(|c| matches!(c, 'ä' | 'ö' | 'ü' | 'Ä' | 'Ö' | 'Ü' | 'ß' | 'ẞ'))
}

fn phonemize_german_token(raw: &str, default_vowel: &'static str) -> Vec<&'static str> {
    let chars: Vec<char> = raw
        .chars()
        .filter(|c| c.is_alphabetic())
        .flat_map(char::to_lowercase)
        .collect();
    let n = chars.len();
    let mut out = Vec::with_capacity(n + 1);
    let mut i = 0usize;
    while i < n {
        if i + 2 < n && chars[i] == 's' && chars[i + 1] == 'c' && chars[i + 2] == 'h' {
            out.push("SH");
            i += 3;
            continue;
        }
        if i + 1 < n {
            match (chars[i], chars[i + 1]) {
                ('ä' | 'e', 'u') => {
                    out.push("OY1");
                    i += 2;
                    continue;
                }
                ('e' | 'a', 'i') => {
                    out.push("AY1");
                    i += 2;
                    continue;
                }
                ('i', 'e') => {
                    out.push("IY1");
                    i += 2;
                    continue;
                }
                ('a', 'u') => {
                    out.push("AW1");
                    i += 2;
                    continue;
                }
                ('c', 'h') => {
                    out.push("HH");
                    i += 2;
                    continue;
                }
                ('n', 'g') => {
                    out.push("NG");
                    i += 2;
                    continue;
                }
                ('q', 'u') => {
                    out.extend_from_slice(&["K", "V"]);
                    i += 2;
                    continue;
                }
                ('t', 'z') => {
                    out.extend_from_slice(&["T", "S"]);
                    i += 2;
                    continue;
                }
                (a, b) if a == b && a.is_ascii_alphabetic() && !is_ascii_vowel(a as u8) => {
                    if let Some(cp) = single_consonant_phone(a as u8) {
                        out.push(cp);
                    }
                    i += 2;
                    continue;
                }
                _ => {}
            }
        }
        let is_german_vowel = |c: char| matches!(c, 'a' | 'e' | 'i' | 'o' | 'u' | 'ä' | 'ö' | 'ü');
        match chars[i] {
            'ä' => out.push("EH1"),
            'ö' => out.push("ER1"),
            'ü' | 'y' => out.push("IY1"),
            'i' => {
                // Lax short German `i` before a consonant cluster or coda (e.g. `Frühling`, `mit`);
                // long `ie` is handled above and open-syllable `i` stays tense `IY1`.
                let closed_short_i =
                    i + 2 < n && !is_german_vowel(chars[i + 1]) && !is_german_vowel(chars[i + 2]);
                out.push(if closed_short_i { "IH1" } else { "IY1" });
            }
            'h' if i > 0 && is_german_vowel(chars[i - 1]) => {
                // German post-vocalic `Dehnungs-h` (e.g. `Frühling`, `sehen`) is silent.
            }
            'ß' | 'ẞ' => out.push("S"),
            'a' => out.push("AA1"),
            'e' => {
                let is_unstressed_ending = (i + 1 == n && i > 0)
                    || (i > 1 && i + 2 == n && matches!(chars[i + 1], 'n' | 'l' | 'r'));
                out.push(if is_unstressed_ending { "AH0" } else { "EH1" });
            }
            'o' => out.push("OW1"),
            'u' => out.push("UW1"),
            'c' => out.push("K"),
            'x' => out.extend_from_slice(&["K", "S"]),
            'j' => out.push("Y"),
            'w' => out.push("V"),
            'v' => out.push("F"),
            'z' => out.extend_from_slice(&["T", "S"]),
            's' if i == 0 && i + 1 < n && matches!(chars[i + 1], 't' | 'p') => out.push("SH"),
            c if c.is_ascii_alphabetic() => {
                if let Some(cp) = single_consonant_phone(c as u8) {
                    out.push(cp);
                }
            }
            _ => {}
        }
        i += 1;
    }
    if !out.iter().any(|&p| is_vowel_phone(p)) {
        out.push(default_vowel);
    }
    out
}

fn phonemize_single_token_with_context(
    raw: &str,
    default_vowel: &'static str,
    follows_short_syllable: bool,
) -> Vec<&'static str> {
    let trimmed = raw.trim();
    if trimmed.starts_with('#') {
        return vec![vowel_hint_to_phone(trimmed)];
    }
    if has_german_diacritic(trimmed) {
        return phonemize_german_token(trimmed, default_vowel);
    }
    let clean = fold_ascii_lower(trimmed);
    if clean.is_empty() {
        return vec![default_vowel];
    }
    if follows_short_syllable {
        match clean.as_str() {
            "ty" => return vec!["T", "IY0"],
            "dy" => return vec!["D", "IY0"],
            "ny" => return vec!["N", "IY0"],
            "ly" => return vec!["L", "IY0"],
            "ry" => return vec!["R", "IY0"],
            "py" => return vec!["P", "IY0"],
            "gy" => return vec!["JH", "IY0"],
            "cy" | "sy" => return vec!["S", "IY0"],
            "dow" => return vec!["D", "OW0"],
            _ => {}
        }
    }
    if let Some(lex) = lookup_lexicon(&clean) {
        return lex.to_vec();
    }
    if let Some(inflected) = try_phonemize_inflection(&clean, default_vowel) {
        return inflected;
    }
    orthographic_g2p(&clean, default_vowel)
}

#[cfg(test)]
mod tests {
    use alloc::vec;

    use super::{is_unvoiced_consonant_phone, phonemize_syllable_sequence};

    #[test]
    fn bisillabic_singing_preserves_morphological_codas_and_tense_ear_vowels() {
        let seq = phonemize_syllable_sequence(
            &[
                "Call", "ing", "Shin", "ing", "Hold", "ing", "Hear", "mid", "night",
            ],
            None,
        );
        assert_eq!(seq[0].phones, vec!["K", "AO1", "L"]);
        assert_eq!(seq[1].phones, vec!["IH0", "NG"]);
        assert_eq!(seq[2].phones, vec!["SH", "AY1", "N"]);
        assert_eq!(seq[3].phones, vec!["IH0", "NG"]);
        assert_eq!(seq[4].phones, vec!["HH", "OW1", "L", "D"]);
        assert_eq!(seq[5].phones, vec!["IH0", "NG"]);
        assert_eq!(seq[6].phones, vec!["HH", "IY1", "R"]);
        assert_eq!(seq[7].phones, vec!["M", "IH1", "D"]);
        assert_eq!(seq[8].phones, vec!["N", "AY2", "T"]);

        let shad = phonemize_syllable_sequence(&["burn", "ing", "shad", "ows"], None);
        assert_eq!(shad[0].phones, vec!["B", "ER1", "N"]);
        assert_eq!(shad[1].phones, vec!["IH0", "NG"]);
        assert_eq!(shad[2].phones, vec!["SH", "AE1", "D"]);
        assert_eq!(shad[3].phones, vec!["OW0", "Z"]);
    }

    #[test]
    fn inflections_soft_velars_medial_y_and_pinyin_affricates_are_exact() {
        for aff in ["z", "zh", "j", "c", "ch", "q"] {
            assert!(is_unvoiced_consonant_phone(aff), "{aff} must be unvoiced");
        }
        let words = phonemize_syllable_sequence(
            &[
                "stopped", "trapped", "kissed", "called", "filled", "jumped", "boxes", "tested",
                "blessed", "faces", "pages", "dances", "danced", "wishes", "watches", "crashed",
                "flows", "happy", "re", "al", "i", "ty", "hol", "low",
            ],
            None,
        );
        assert_eq!(words[0].phones, vec!["S", "T", "AA1", "P", "T"]);
        assert_eq!(words[1].phones, vec!["T", "R", "AE1", "P", "T"]);
        assert_eq!(words[2].phones, vec!["K", "IH1", "S", "T"]);
        assert_eq!(words[3].phones, vec!["K", "AO1", "L", "D"]);
        assert_eq!(words[4].phones, vec!["F", "IH1", "L", "D"]);
        assert_eq!(words[5].phones, vec!["JH", "AH1", "M", "P", "T"]);
        assert_eq!(words[6].phones, vec!["B", "AA1", "K", "S", "IH0", "Z"]);
        assert_eq!(words[7].phones, vec!["T", "EH1", "S", "T", "IH0", "D"]);
        assert_eq!(words[8].phones, vec!["B", "L", "EH1", "S", "T"]);
        assert_eq!(words[9].phones, vec!["F", "EY1", "S", "IH0", "Z"]);
        assert_eq!(words[10].phones, vec!["P", "EY1", "JH", "IH0", "Z"]);
        assert_eq!(words[11].phones, vec!["D", "AE1", "N", "S", "IH0", "Z"]);
        assert_eq!(words[12].phones, vec!["D", "AE1", "N", "S", "T"]);
        assert_eq!(words[13].phones, vec!["W", "IH1", "SH", "IH0", "Z"]);
        assert_eq!(words[14].phones, vec!["W", "AA1", "CH", "IH0", "Z"]);
        assert_eq!(words[15].phones, vec!["K", "R", "AE1", "SH", "T"]);
        assert_eq!(words[16].phones, vec!["F", "L", "OW1", "Z"]);
        assert_eq!(words[17].phones, vec!["HH", "AE1", "P", "IY0"]);
        assert_eq!(words[21].phones, vec!["T", "IY0"]);
        assert_eq!(words[23].phones, vec!["L", "OW1"]);
    }

    #[test]
    fn w_vowel_velar_digraphs_aste_and_war_rules_are_exact() {
        let words = phonemize_syllable_sequence(
            &[
                "swam", "twang", "swank", "wack", "wacky", "waste", "wasted", "wastes", "warm",
                "warn", "what", "watch", "swamp", "swan", "wand",
            ],
            None,
        );
        assert_eq!(words[0].phones, vec!["S", "W", "AE1", "M"]);
        assert_eq!(words[1].phones, vec!["T", "W", "AE1", "NG"]);
        assert_eq!(words[2].phones, vec!["S", "W", "AE1", "NG", "K"]);
        assert_eq!(words[3].phones, vec!["W", "AE1", "K"]);
        assert_eq!(words[4].phones, vec!["W", "AE1", "K", "IY0"]);
        assert_eq!(words[5].phones, vec!["W", "EY1", "S", "T"]);
        assert_eq!(words[6].phones, vec!["W", "EY1", "S", "T", "IH0", "D"]);
        assert_eq!(words[7].phones, vec!["W", "EY1", "S", "T", "S"]);
        assert_eq!(words[8].phones, vec!["W", "AO1", "R", "M"]);
        assert_eq!(words[9].phones, vec!["W", "AO1", "R", "N"]);
        assert_eq!(words[10].phones, vec!["W", "AH1", "T"]);
        assert_eq!(words[11].phones, vec!["W", "AA1", "CH"]);
        assert_eq!(words[12].phones, vec!["S", "W", "AA1", "M", "P"]);
        assert_eq!(words[13].phones, vec!["S", "W", "AA1", "N"]);
        assert_eq!(words[14].phones, vec!["W", "AA1", "N", "D"]);
    }

    #[test]
    fn japanese_romaji_phrases_preserve_hard_velars_pure_vowels_palatals_and_sokuon() {
        let chorus = phonemize_syllable_sequence(
            &[
                "Don", "ki", "ho", "_", "te!", "Bo", "ryu", "_", "mu", "man", "ten", "ge", "ki",
                "ya", "su", "jan", "gu", "ru",
            ],
            None,
        );
        assert_eq!(chorus[0].phones, vec!["D", "OW1", "N"]);
        assert_eq!(chorus[1].phones, vec!["K", "IY1"]);
        assert_eq!(chorus[2].phones, vec!["HH", "OW1"]);
        assert_eq!(chorus[3].phones, vec!["OW1"]);
        assert_eq!(chorus[4].phones, vec!["T", "EH1"]);
        assert_eq!(chorus[5].phones, vec!["B", "OW1"]);
        assert_eq!(chorus[6].phones, vec!["L", "Y", "UW1"]);
        assert_eq!(chorus[7].phones, vec!["UW1"]);
        assert_eq!(chorus[9].phones, vec!["M", "AA1", "N"]);
        assert_eq!(chorus[10].phones, vec!["T", "EH1", "N"]);
        assert_eq!(chorus[11].phones, vec!["G", "EH1"]);
        assert_eq!(chorus[15].phones, vec!["JH", "AA1", "N"]);
        assert_eq!(chorus[17].phones, vec!["L", "UW1"]);

        let on_nasals =
            phonemize_syllable_sequence(&["kon", "hon", "mon", "ton", "ko", "no"], None);
        assert_eq!(on_nasals[0].phones, vec!["K", "OW1", "N"]);
        assert_eq!(on_nasals[1].phones, vec!["HH", "OW1", "N"]);
        assert_eq!(on_nasals[2].phones, vec!["M", "OW1", "N"]);
        assert_eq!(on_nasals[3].phones, vec!["T", "OW1", "N"]);
        assert_eq!(on_nasals[4].phones, vec!["K", "OW1"]);
        assert_eq!(on_nasals[5].phones, vec!["N", "OW1"]);

        let verse = phonemize_syllable_sequence(
            &[
                "O", "mo", "i", "tat", "ta", "i", "tsu", "dat", "te", "su", "gi", "te", "shop",
                "pin", "gu", "yu", "me", "wo",
            ],
            None,
        );
        assert_eq!(verse[3].phones, vec!["T", "AA1", "T"]);
        assert_eq!(verse[6].phones, vec!["T", "S", "UW1"]);
        assert_eq!(verse[7].phones, vec!["D", "AA1", "T"]);
        assert_eq!(verse[10].phones, vec!["G", "IY1"]);
        assert_eq!(verse[12].phones, vec!["SH", "OW1", "P"]);
        assert_eq!(verse[13].phones, vec!["P", "IY1", "N"]);
        assert_eq!(verse[17].phones, vec!["OW1"]);
        assert_eq!(
            phonemize_syllable_sequence(&["Don"], None)[0].phones,
            vec!["D", "OW1", "N"]
        );
    }

    #[test]
    fn english_ie_silent_digraphs_compounds_and_german_umlauts_are_exact() {
        let eng = phonemize_syllable_sequence(
            &[
                "friend", "piece", "shield", "die", "knee", "write", "climb", "clue", "sha", "dow",
                "a", "wake", "run", "ning",
            ],
            None,
        );
        assert_eq!(eng[0].phones, vec!["F", "R", "EH1", "N", "D"]);
        assert_eq!(eng[1].phones, vec!["P", "IY1", "S"]);
        assert_eq!(eng[2].phones, vec!["SH", "IY1", "L", "D"]);
        assert_eq!(eng[3].phones, vec!["D", "AY1"]);
        assert_eq!(eng[4].phones, vec!["N", "IY1"]);
        assert_eq!(eng[5].phones, vec!["R", "AY1", "T"]);
        assert_eq!(eng[6].phones, vec!["K", "L", "AY1", "M"]);
        assert_eq!(eng[7].phones, vec!["K", "L", "UW1"]);
        assert_eq!(eng[8].phones, vec!["SH", "AE1"]);
        assert_eq!(eng[9].phones, vec!["D", "OW0"]);
        assert_eq!(eng[10].phones, vec!["AH0"]);
        assert_eq!(eng[11].phones, vec!["W", "EY1", "K"]);
        assert_eq!(eng[12].phones, vec!["R", "AH1"]);
        assert_eq!(eng[13].phones, vec!["N", "IH0", "NG"]);

        let de = phonemize_syllable_sequence(
            &[
                "schön",
                "Straße",
                "STRAẞE",
                "Frühling",
                "quälen",
                "für",
                "Träume",
            ],
            None,
        );
        assert_eq!(de[0].phones, vec!["SH", "ER1", "N"]);
        assert_eq!(de[1].phones, vec!["SH", "T", "R", "AA1", "S", "AH0"]);
        assert_eq!(de[2].phones, vec!["SH", "T", "R", "AA1", "S", "AH0"]);
        assert_eq!(de[3].phones, vec!["F", "R", "IY1", "L", "IH1", "NG"]);
        assert_eq!(de[4].phones, vec!["K", "V", "EH1", "L", "AH0", "N"]);
        assert_eq!(de[5].phones, vec!["F", "IY1", "R"]);
        assert_eq!(de[6].phones, vec!["T", "R", "OY1", "M", "AH0"]);
    }

    #[test]
    fn english_homographs_and_hyphenated_words_are_never_hijacked_as_japanese() {
        let neon = phonemize_syllable_sequence(&["ne", "on"], None);
        assert_eq!(neon[0].phones, vec!["N", "IY1"]);
        assert_eq!(neon[1].phones, vec!["AA1", "N"]);

        let fire = phonemize_syllable_sequence(&["fi", "re"], None);
        assert_eq!(fire[0].phones, vec!["F", "AY1"]);
        assert_eq!(fire[1].phones, vec!["ER0"]);

        let siren = phonemize_syllable_sequence(&["si", "ren"], None);
        assert_eq!(siren[0].phones, vec!["S", "AY1"]);
        assert_eq!(siren[1].phones, vec!["R", "AH0", "N"]);

        let open = phonemize_syllable_sequence(&["o", "pen"], None);
        assert_eq!(open[0].phones, vec!["OW1"]);
        assert_eq!(open[1].phones, vec!["P", "AH0", "N"]);

        let moon = phonemize_syllable_sequence(&["moon"], None);
        assert_eq!(moon[0].phones, vec!["M", "UW1", "N"]);

        let phrase =
            phonemize_syllable_sequence(&["I", "got", "to", "go", "to", "see", "you"], None);
        assert_eq!(phrase[0].phones, vec!["AY1"]);
        assert_eq!(phrase[1].phones, vec!["G", "AA1", "T"]);
        assert_eq!(phrase[5].phones, vec!["S", "IY1"]);
    }

    #[test]
    fn english_irregular_lyrics_voiced_plurals_and_orthographic_clusters_are_exact() {
        let cases: &[(&str, &[&str])] = &[
            ("give", &["G", "IH1", "V"]),
            ("yeah", &["Y", "AE1"]),
            ("ladies", &["L", "EY1", "D", "IY0", "Z"]),
            (
                "gentlemen",
                &["JH", "EH1", "N", "T", "AH0", "L", "M", "AH0", "N"],
            ),
            ("stamina", &["S", "T", "AE1", "M", "IH0", "N", "AH0"]),
            ("bends", &["B", "EH1", "N", "D", "Z"]),
            ("ends", &["EH1", "N", "D", "Z"]),
            ("hands", &["HH", "AE1", "N", "D", "Z"]),
            ("sings", &["S", "IH1", "NG", "Z"]),
            ("wings", &["W", "IH1", "NG", "Z"]),
            ("burns", &["B", "ER1", "N", "Z"]),
            ("days", &["D", "EY1", "Z"]),
            ("words", &["W", "ER1", "D", "Z"]),
            ("girls", &["G", "ER1", "L", "Z"]),
            ("beats", &["B", "IY1", "T", "S"]),
            ("this", &["DH", "IH1", "S"]),
            ("yes", &["Y", "EH1", "S"]),
            ("gas", &["G", "AE1", "S"]),
            ("bus", &["B", "AH1", "S"]),
            ("plus", &["P", "L", "AH1", "S"]),
            ("us", &["AH1", "S"]),
            ("cities", &["S", "IH1", "T", "IY0", "Z"]),
            ("stories", &["S", "T", "AO1", "R", "IY0", "Z"]),
            ("cries", &["K", "R", "AY1", "Z"]),
            ("flies", &["F", "L", "AY1", "Z"]),
            ("skies", &["S", "K", "AY1", "Z"]),
            ("tries", &["T", "R", "AY1", "Z"]),
            ("lies", &["L", "AY1", "Z"]),
            ("dies", &["D", "AY1", "Z"]),
            ("ties", &["T", "AY1", "Z"]),
            ("change", &["CH", "EY1", "N", "JH"]),
            ("strange", &["S", "T", "R", "EY1", "N", "JH"]),
            ("range", &["R", "EY1", "N", "JH"]),
            ("angel", &["EY1", "N", "JH", "AH0", "L"]),
            ("danger", &["D", "EY1", "N", "JH", "ER0"]),
            ("stranger", &["S", "T", "R", "EY1", "N", "JH", "ER0"]),
            ("thought", &["TH", "AO1", "T"]),
            ("caught", &["K", "AO1", "T"]),
            ("motion", &["M", "OW1", "SH", "AH0", "N"]),
            ("nation", &["N", "EY1", "SH", "AH0", "N"]),
            ("nature", &["N", "EY1", "CH", "ER0"]),
            ("future", &["F", "Y", "UW1", "CH", "ER0"]),
            ("care", &["K", "EH1", "R"]),
            ("fair", &["F", "EH1", "R"]),
            ("tire", &["T", "AY1", "ER0"]),
            ("tall", &["T", "AO1", "L"]),
            ("bold", &["B", "OW1", "L", "D"]),
            ("roll", &["R", "OW1", "L"]),
            ("flew", &["F", "L", "UW1"]),
            ("knew", &["N", "UW1"]),
            ("threw", &["TH", "R", "UW1"]),
            ("work", &["W", "ER1", "K"]),
            ("worth", &["W", "ER1", "TH"]),
            ("worse", &["W", "ER1", "S"]),
            ("worst", &["W", "ER1", "S", "T"]),
            ("who", &["HH", "UW1"]),
            ("whole", &["HH", "OW1", "L"]),
            ("heaven", &["HH", "EH1", "V", "AH0", "N"]),
            ("forever", &["F", "ER0", "EH1", "V", "ER0"]),
            ("choir", &["K", "W", "AY1", "ER0"]),
            ("rhythm", &["R", "IH1", "DH", "AH0", "M"]),
            ("castle", &["K", "AE1", "S", "AH0", "L"]),
            ("island", &["AY1", "L", "AH0", "N", "D"]),
            ("honest", &["AA1", "N", "AH0", "S", "T"]),
            ("strong", &["S", "T", "R", "AO1", "NG"]),
            ("behind", &["B", "IH0", "HH", "AY1", "N", "D"]),
            ("need", &["N", "IY1", "D"]),
            ("bleed", &["B", "L", "IY1", "D"]),
            ("speed", &["S", "P", "IY1", "D"]),
            ("listened", &["L", "IH1", "S", "AH0", "N", "D"]),
            ("honored", &["AA1", "N", "ER0", "D"]),
            ("tasted", &["T", "EY1", "S", "T", "IH0", "D"]),
            ("buses", &["B", "AH1", "S", "IH0", "Z"]),
            ("gases", &["G", "AE1", "S", "IH0", "Z"]),
        ];
        let vocab = super::PhoneVocabulary::builtin();
        for &(word, exp) in cases {
            let got = phonemize_syllable_sequence(&[word], None);
            assert_eq!(got[0].phones.as_slice(), exp, "G2P mismatch on `{word}`");
            for &ph in &got[0].phones {
                assert_ne!(vocab.id_of(ph), super::PHONE_UNK_ID, "unknown phone `{ph}`");
                assert!(
                    !matches!(ph, "AE0" | "EY0" | "UW2" | "AE2" | "UH0" | "AY0"),
                    "rare stress tag `{ph}` emitted on `{word}`"
                );
            }
        }
    }
}
