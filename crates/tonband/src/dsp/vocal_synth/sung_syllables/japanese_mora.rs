//! Structural Hepburn and Kunrei-shiki Japanese romaji mora phonology.
//!
//! Covers pure 5-vowel phonetic respelling for neural TTS, isochronous mora
//! duration weights, and raised-cosine geminate sokuon (`っ`) stop closure.

use alloc::{string::String, vec::Vec};
use core::f32::consts::PI;

use super::parse_lyric_syllables;

/// Nominal pre-plosive stop occlusion duration (`28 ms`) for Japanese geminate sokuon (`っ`).
const SOKUON_NOMINAL_CLOSURE_SEC: f32 = 0.028;
/// Maximum share of the preceding mora note occupied by a sokuon closure.
const SOKUON_MAX_PREV_NOTE_FRAC: f32 = 0.34;
/// Minimum preceding mora duration required before carving a sokuon stop closure.
const SOKUON_MIN_PREV_NOTE_SEC: f32 = 0.055;
/// Smooth raised-cosine fall ramp into the sokuon closure (`6.5 ms`).
const SOKUON_FALL_SEC: f32 = 0.0065;
/// Crisp raised-cosine release ramp out of the sokuon closure into the plosive (`4.5 ms`).
const SOKUON_RELEASE_SEC: f32 = 0.0045;
/// Residual occlusion floor inside a geminate stop (`~-40 dB`).
const SOKUON_OCCLUSION_FLOOR: f32 = 0.01;

/// Isochronous spoken duration weights for Japanese morae.
const LIGHT_MORA_WEIGHT: f32 = 1.00;
const HEAVY_MORA_WEIGHT: f32 = 1.18;
const MORAIC_NASAL_ONLY_WEIGHT: f32 = 0.85;
const FINAL_MORA_LENGTHENING: f32 = 1.12;
const MIN_SAFE_SR_HZ: f32 = 8_000.0;

/// Cardinal 5-vowel inventory of Standard Japanese (`/a, i, ɯ, e, o/`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JapaneseVowel {
    /// Open central-back unrounded `/a/`.
    A,
    /// Close front unrounded `/i/`.
    I,
    /// Close back compressed (unrounded) `/ɯ/`.
    U,
    /// Mid front unrounded `/e/`.
    E,
    /// Mid back rounded `/o/`.
    O,
}

impl JapaneseVowel {
    /// Unambiguous monophthong vowel spelling guiding English TTS away from diphthongs.
    #[must_use]
    pub const fn tts_nucleus(self) -> &'static str {
        match self {
            Self::A => "ah",
            Self::I => "ee",
            Self::U => "oo",
            Self::E => "eh",
            Self::O => "oh",
        }
    }
}

/// Syllable-initial consonant of a Japanese mora.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JapaneseOnset {
    None,
    K,
    G,
    S,
    Z,
    Sh,
    J,
    T,
    D,
    Ch,
    Ts,
    N,
    H,
    F,
    B,
    P,
    M,
    Y,
    R,
    W,
    V,
}

impl JapaneseOnset {
    #[must_use]
    const fn tts_prefix(self, palatalized: bool) -> &'static str {
        match (self, palatalized) {
            (Self::None, _) => "",
            (Self::K, true) => "ky",
            (Self::K, false) => "k",
            (Self::G, true) => "gy",
            (Self::G, false) => "g",
            (Self::S, _) => "s",
            (Self::Z, _) => "z",
            (Self::Sh, _) => "sh",
            (Self::J, _) => "j",
            (Self::T, _) => "t",
            (Self::D, _) => "d",
            (Self::Ch, _) => "ch",
            (Self::Ts, _) => "ts",
            (Self::N, true) => "ny",
            (Self::N, false) => "n",
            (Self::H, true) => "hy",
            (Self::H, false) => "h",
            (Self::F, true) => "fy",
            (Self::F, false) => "f",
            (Self::B, true) => "by",
            (Self::B, false) => "b",
            (Self::P, true) => "py",
            (Self::P, false) => "p",
            (Self::M, true) => "my",
            (Self::M, false) => "m",
            (Self::Y, _) => "y",
            (Self::R, true) => "ry",
            (Self::R, false) => "r",
            (Self::W, _) => "w",
            (Self::V, _) => "v",
        }
    }
}

/// Moraic coda category (`CV` open, `CVN` moraic nasal `ん`, or `CVQ` geminate sokuon `っ`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JapaneseCoda {
    /// Open vowel mora (`CV`, `CjV`, `V`).
    Open,
    /// Moraic nasal `ん` (`/ɴ/`).
    MoraicNasal,
    /// Geminate obstruent sokuon `っ` (`/Q/`) assimilating to following consonant (`p, t, k, s, c`).
    GeminateStop(u8),
}

/// Parsed Japanese mora (or standalone moraic nasal `ん`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct JapaneseMora {
    pub onset: JapaneseOnset,
    pub palatalized: bool,
    pub vowel: Option<JapaneseVowel>,
    pub long_vowel: bool,
    pub coda: JapaneseCoda,
}

impl JapaneseMora {
    /// Renders this mora as an unambiguous pure-5-vowel syllable for neural TTS.
    #[must_use]
    pub fn to_tts_syllable(self) -> String {
        let Some(vowel) = self.vowel else {
            return String::from("nn");
        };
        let mut out = String::from(self.onset.tts_prefix(self.palatalized));
        out.push_str(vowel.tts_nucleus());
        match self.coda {
            JapaneseCoda::Open => {}
            JapaneseCoda::MoraicNasal => out.push('n'),
            JapaneseCoda::GeminateStop(c) => {
                let stop_ch = match c {
                    b'p' => 'p',
                    b'k' => 'k',
                    b's' => 's',
                    _ => 't',
                };
                out.push(stop_ch);
            }
        }
        out
    }

    /// Returns `true` when this mora contains a heavy rhyme (`CVN`, `CVQ`, or long `CVV`).
    #[must_use]
    pub const fn is_heavy(self) -> bool {
        self.long_vowel || !matches!(self.coda, JapaneseCoda::Open)
    }
}

#[must_use]
const fn fold_romaji_macron(ch: char) -> Option<&'static str> {
    match ch {
        'ā' | 'Ā' => Some("aa"),
        'ī' | 'Ī' => Some("ii"),
        'ū' | 'Ū' => Some("uu"),
        'ē' | 'Ē' => Some("ee"),
        'ō' | 'Ō' => Some("oo"),
        _ => None,
    }
}

#[must_use]
fn clean_romaji_alpha(raw: &str) -> Option<(String, bool)> {
    let mut out = String::new();
    let mut has_macron = false;
    for ch in raw.chars() {
        if ch.is_ascii_alphabetic() {
            out.push(ch.to_ascii_lowercase());
        } else if let Some(long_vowel) = fold_romaji_macron(ch) {
            out.push_str(long_vowel);
            has_macron = true;
        } else if ch.is_alphabetic() || ch == '\'' {
            // Non-macron Unicode letters or English contractions (`don't`, `I'm`) are not romaji morae.
            return None;
        }
    }
    (!out.is_empty()).then_some((out, has_macron))
}

#[must_use]
fn clean_ascii_alpha(raw: &str) -> Option<String> {
    clean_romaji_alpha(raw).map(|(s, _)| s)
}

#[must_use]
pub(super) fn has_romaji_macron(raw: &str) -> bool {
    raw.chars().any(|ch| fold_romaji_macron(ch).is_some())
}

#[must_use]
fn geminate_class_of_next_onset(next_clean: &str) -> Option<u8> {
    if next_clean.starts_with("ch") || next_clean.starts_with("ts") || next_clean.starts_with('t') {
        Some(b't')
    } else if next_clean.starts_with('p') {
        Some(b'p')
    } else if next_clean.starts_with('k') {
        Some(b'k')
    } else if next_clean.starts_with('s') {
        Some(b's')
    } else {
        None
    }
}

#[must_use]
fn parse_vowel_nucleus(v: &str) -> Option<(JapaneseVowel, bool)> {
    match v {
        "a" => Some((JapaneseVowel::A, false)),
        "aa" => Some((JapaneseVowel::A, true)),
        "i" => Some((JapaneseVowel::I, false)),
        "ii" => Some((JapaneseVowel::I, true)),
        "u" => Some((JapaneseVowel::U, false)),
        "uu" => Some((JapaneseVowel::U, true)),
        "e" => Some((JapaneseVowel::E, false)),
        "ee" | "ei" => Some((JapaneseVowel::E, true)),
        "o" => Some((JapaneseVowel::O, false)),
        "oo" | "ou" => Some((JapaneseVowel::O, true)),
        _ => None,
    }
}

#[must_use]
fn parse_onset_and_rest(body: &str) -> Option<(JapaneseOnset, bool, &str)> {
    // 3-letter palatalized / affricate Hepburn & Kunrei onsets.
    for &(prefix, onset, pal) in &[
        ("sha", JapaneseOnset::Sh, true),
        ("shu", JapaneseOnset::Sh, true),
        ("sho", JapaneseOnset::Sh, true),
        ("she", JapaneseOnset::Sh, false),
        ("shi", JapaneseOnset::Sh, false),
        ("sya", JapaneseOnset::Sh, true),
        ("syu", JapaneseOnset::Sh, true),
        ("syo", JapaneseOnset::Sh, true),
        ("cha", JapaneseOnset::Ch, true),
        ("chu", JapaneseOnset::Ch, true),
        ("cho", JapaneseOnset::Ch, true),
        ("che", JapaneseOnset::Ch, false),
        ("chi", JapaneseOnset::Ch, false),
        ("tya", JapaneseOnset::Ch, true),
        ("tyu", JapaneseOnset::Ch, true),
        ("tyo", JapaneseOnset::Ch, true),
        ("zya", JapaneseOnset::J, true),
        ("zyu", JapaneseOnset::J, true),
        ("zyo", JapaneseOnset::J, true),
        ("jya", JapaneseOnset::J, true),
        ("jyu", JapaneseOnset::J, true),
        ("jyo", JapaneseOnset::J, true),
        ("dya", JapaneseOnset::J, true),
        ("dyu", JapaneseOnset::J, true),
        ("dyo", JapaneseOnset::J, true),
        ("dzu", JapaneseOnset::Z, false),
        ("dzi", JapaneseOnset::J, false),
        ("tsu", JapaneseOnset::Ts, false),
        ("tsa", JapaneseOnset::Ts, false),
        ("tse", JapaneseOnset::Ts, false),
        ("tso", JapaneseOnset::Ts, false),
        ("kya", JapaneseOnset::K, true),
        ("kyu", JapaneseOnset::K, true),
        ("kyo", JapaneseOnset::K, true),
        ("gya", JapaneseOnset::G, true),
        ("gyu", JapaneseOnset::G, true),
        ("gyo", JapaneseOnset::G, true),
        ("nya", JapaneseOnset::N, true),
        ("nyu", JapaneseOnset::N, true),
        ("nyo", JapaneseOnset::N, true),
        ("hya", JapaneseOnset::H, true),
        ("hyu", JapaneseOnset::H, true),
        ("hyo", JapaneseOnset::H, true),
        ("fya", JapaneseOnset::F, true),
        ("fyu", JapaneseOnset::F, true),
        ("fyo", JapaneseOnset::F, true),
        ("bya", JapaneseOnset::B, true),
        ("byu", JapaneseOnset::B, true),
        ("byo", JapaneseOnset::B, true),
        ("pya", JapaneseOnset::P, true),
        ("pyu", JapaneseOnset::P, true),
        ("pyo", JapaneseOnset::P, true),
        ("mya", JapaneseOnset::M, true),
        ("myu", JapaneseOnset::M, true),
        ("myo", JapaneseOnset::M, true),
        ("rya", JapaneseOnset::R, true),
        ("ryu", JapaneseOnset::R, true),
        ("ryo", JapaneseOnset::R, true),
    ] {
        if body.starts_with(prefix) {
            return Some((onset, pal, &body[2..]));
        }
    }

    let bytes = body.as_bytes();
    let first = *bytes.first()?;
    if matches!(first, b'a' | b'i' | b'u' | b'e' | b'o') {
        return Some((JapaneseOnset::None, false, body));
    }
    let rest = &body[1..];
    let second = *rest.as_bytes().first()?;
    if !matches!(second, b'a' | b'i' | b'u' | b'e' | b'o') {
        return None;
    }
    let (onset, pal) = match (first, second) {
        (b'k', _) => (JapaneseOnset::K, false),
        (b'g', _) => (JapaneseOnset::G, false),
        (b's', b'i') => (JapaneseOnset::Sh, false),
        (b's', _) => (JapaneseOnset::S, false),
        (b'z', b'i') => (JapaneseOnset::J, false),
        (b'z', _) => (JapaneseOnset::Z, false),
        (b'j', b'a' | b'u' | b'o') => (JapaneseOnset::J, true),
        (b'j', _) => (JapaneseOnset::J, false),
        (b't', _) => (JapaneseOnset::T, false),
        (b'd', _) => (JapaneseOnset::D, false),
        (b'n', _) => (JapaneseOnset::N, false),
        (b'h', b'u') | (b'f', _) => (JapaneseOnset::F, false),
        (b'h', _) => (JapaneseOnset::H, false),
        (b'b', _) => (JapaneseOnset::B, false),
        (b'p', _) => (JapaneseOnset::P, false),
        (b'm', _) => (JapaneseOnset::M, false),
        (b'y', b'a' | b'u' | b'o') => (JapaneseOnset::Y, false),
        (b'r', _) => (JapaneseOnset::R, false),
        (b'w', b'a' | b'o' | b'i' | b'e') => (JapaneseOnset::W, false),
        (b'v', _) => (JapaneseOnset::V, false),
        _ => return None,
    };
    Some((onset, pal, rest))
}

/// Parses a single romaji mora token, using `next_token` to validate geminate sokuon (`っ`) codas.
#[must_use]
pub fn parse_japanese_mora(token: &str, next_token: Option<&str>) -> Option<JapaneseMora> {
    let clean = clean_ascii_alpha(token)?;
    if clean == "n" || clean == "nn" {
        return Some(JapaneseMora {
            onset: JapaneseOnset::None,
            palatalized: false,
            vowel: None,
            long_vowel: false,
            coda: JapaneseCoda::MoraicNasal,
        });
    }
    let next_clean = next_token.and_then(clean_ascii_alpha);

    // Determine optional coda (`n`, bilabial-assimilated `m`, or geminate stop `t/p/k/s`).
    let last = *clean.as_bytes().last()?;
    let (body, coda) = if matches!(last, b'a' | b'i' | b'u' | b'e' | b'o') {
        (clean.as_str(), JapaneseCoda::Open)
    } else if clean.len() >= 2
        && (last == b'n'
            || (last == b'm'
                && next_clean
                    .as_deref()
                    .is_some_and(|nx| nx.starts_with(['b', 'p', 'm']))))
    {
        (&clean[..clean.len() - 1], JapaneseCoda::MoraicNasal)
    } else if matches!(last, b't' | b'p' | b'k' | b's' | b'c') && clean.len() >= 2 {
        let next_str = next_clean.as_deref()?;
        let next_cls = geminate_class_of_next_onset(next_str)?;
        let matches_geminate = last == next_cls || (last == b'c' && next_str.starts_with("ch"));
        if !matches_geminate {
            return None;
        }
        (&clean[..clean.len() - 1], JapaneseCoda::GeminateStop(last))
    } else {
        return None;
    };

    let (onset, palatalized, vowel_str) = parse_onset_and_rest(body)?;
    let (vowel, long_vowel) = parse_vowel_nucleus(vowel_str)?;
    if long_vowel && (last == b'm' || matches!(coda, JapaneseCoda::GeminateStop(_))) {
        return None;
    }
    Some(JapaneseMora {
        onset,
        palatalized,
        vowel: Some(vowel),
        long_vowel,
        coda,
    })
}

/// Returns `true` when `(current, next)` forms a Japanese geminate sokuon (`っ`) pair
/// (such as `("tat", "ta")`, `("rot", "te")`, `("yap", "pa")`, `("shop", "pin")`).
#[must_use]
pub fn is_geminate_sokuon_pair(current: &str, next: &str) -> bool {
    parse_japanese_mora(current, Some(next))
        .is_some_and(|m| matches!(m.coda, JapaneseCoda::GeminateStop(_)))
        && parse_japanese_mora(next, None).is_some()
}

/// English/solfege words whose spelling accidentally matches a single Japanese mora.
#[must_use]
fn is_english_or_solfege_homograph(clean: &str) -> bool {
    matches!(
        clean,
        "a" | "i"
            | "o"
            | "an"
            | "in"
            | "on"
            | "at"
            | "it"
            | "up"
            | "us"
            | "to"
            | "do"
            | "no"
            | "so"
            | "go"
            | "me"
            | "we"
            | "he"
            | "she"
            | "be"
            | "hi"
            | "ha"
            | "ho"
            | "oh"
            | "ma"
            | "pa"
            | "la"
            | "ti"
            | "re"
            | "mi"
            | "fa"
            | "man"
            | "men"
            | "sun"
            | "run"
            | "fun"
            | "gun"
            | "bun"
            | "nun"
            | "can"
            | "pan"
            | "fan"
            | "van"
            | "tan"
            | "ran"
            | "ban"
            | "dan"
            | "ten"
            | "pen"
            | "hen"
            | "den"
            | "pin"
            | "win"
            | "sin"
            | "tin"
            | "kin"
            | "bin"
            | "fin"
            | "ton"
            | "son"
            | "won"
            | "see"
            | "bee"
            | "fee"
            | "tee"
            | "wee"
            | "too"
            | "zoo"
            | "boo"
            | "woo"
            | "you"
            | "moon"
            | "soon"
            | "noon"
            | "seen"
            | "keen"
            | "teen"
            | "vein"
            | "rein"
            | "chin"
            | "shin"
            | "shun"
            | "shoo"
            | "choo"
            | "got"
            | "not"
            | "get"
            | "set"
            | "put"
            | "hit"
            | "sit"
            | "out"
            | "has"
            | "was"
            | "his"
            | "gas"
            | "bus"
            | "yes"
            | "yet"
            | "let"
            | "met"
            | "net"
            | "pet"
            | "wet"
            | "bet"
            | "hot"
            | "lot"
            | "pot"
            | "dot"
            | "bit"
            | "fit"
            | "kit"
            | "lit"
            | "pit"
            | "wit"
            | "but"
            | "cut"
            | "gut"
            | "hut"
            | "nut"
            | "rut"
            | "top"
            | "pop"
            | "hop"
            | "mop"
            | "map"
            | "tap"
            | "lap"
            | "gap"
            | "nap"
            | "rap"
            | "tip"
            | "lip"
            | "dip"
            | "hip"
            | "rip"
            | "sip"
            | "zip"
            | "pup"
            | "been"
            | "boon"
            | "goon"
            | "loon"
            | "noun"
            | "sat"
            | "hat"
            | "bat"
            | "mat"
            | "fat"
            | "rat"
            | "pat"
            | "vat"
            | "cat"
            | "chat"
            | "shot"
            | "shut"
            | "ship"
            | "chip"
            | "chop"
            | "shop"
            | "miss"
            | "kiss"
            | "pass"
            | "mass"
            | "bass"
            | "mess"
            | "less"
            | "loss"
            | "boss"
            | "moss"
            | "toss"
            | "fuss"
            | "sis"
            | "pus"
            | "tis"
            | "gin"
            | "pun"
            | "wan"
            | "ken"
            | "ben"
            | "yen"
            | "mein"
            | "dein"
            | "sein"
            | "kein"
            | "nein"
            | "cup"
            | "sup"
            | "cop"
            | "sop"
            | "jot"
            | "rot"
            | "cot"
            | "tot"
            | "jut"
            | "tut"
            | "am"
            | "him"
            | "hum"
            | "sum"
            | "gum"
            | "rum"
            | "mum"
            | "bum"
            | "ham"
            | "jam"
            | "ram"
            | "dam"
            | "gem"
            | "hem"
            | "dim"
            | "rim"
            | "mom"
            | "tom"
    )
}

/// English/German words whose non-macron orthography never occurs as native Hepburn/Kunrei romaji
/// and blocks a single stray sokuon/palatal syllable from hijacking an English lyric phrase.
#[must_use]
fn is_english_only_orthography(clean: &str) -> bool {
    matches!(
        clean,
        "you"
            | "see"
            | "bee"
            | "fee"
            | "tee"
            | "wee"
            | "too"
            | "zoo"
            | "boo"
            | "woo"
            | "we"
            | "she"
            | "he"
            | "been"
            | "seen"
            | "keen"
            | "teen"
            | "moon"
            | "soon"
            | "noon"
            | "out"
            | "noun"
            | "mein"
            | "dein"
            | "sein"
            | "kein"
            | "nein"
    )
}

/// Hyphenated English syllable pairs whose halves individually parse as Japanese morae.
#[must_use]
fn is_english_syllable_pair(a: &str, b: &str) -> bool {
    matches!(
        (a, b),
        ("ne", "on")
            | ("fi" | "si" | "fo", "re")
            | ("si", "ren" | "lent")
            | ("o", "pen")
            | ("he" | "ze", "ro")
            | ("hu" | "wo", "man")
            | ("wo", "men")
            | ("be", "gin" | "gun")
            | ("ta" | "sha" | "wa" | "to" | "spo" | "bro", "ken")
            | ("e" | "se" | "gi" | "ra" | "ha" | "o", "ven")
            | ("ri" | "cho", "sen")
            | ("de" | "le", "mon")
            | ("me", "lon")
            | ("ra", "di")
            | ("vi", "de")
            | ("de", "si")
            | ("mo", "ment")
            | ("pa" | "su", "per")
            | ("fe" | "ri" | "ne" | "e" | "o", "ver")
            | ("fu" | "na", "tu")
            | ("mu", "sic")
            | ("ma", "gic")
    )
}

#[must_use]
fn is_solfege_token(clean: &str) -> bool {
    matches!(clean, "do" | "re" | "mi" | "fa" | "so" | "la" | "ti")
}

/// Structural phrase-level Japanese romaji detector with zero English or solfege false positives.
#[must_use]
pub fn is_japanese_romaji_phrase(tokens: &[&str]) -> bool {
    let active: Vec<&str> = tokens
        .iter()
        .map(|s| s.trim())
        .filter(|&s| !s.is_empty() && s != "_")
        .collect();
    if active.is_empty() {
        return false;
    }

    let mut distinct_jp = 0_usize;
    let mut has_sokuon_or_palatal = false;
    let mut has_internal_sokuon = false;
    let mut has_english_only = false;
    let mut all_solfege = true;
    let mut prev_non_macron: Option<String> = None;

    for (idx, &tok) in active.iter().enumerate() {
        let next = active.get(idx + 1).copied();
        let Some(mora) = parse_japanese_mora(tok, next) else {
            return false;
        };
        let Some((clean, has_macron)) = clean_romaji_alpha(tok) else {
            return false;
        };
        if !has_macron {
            if let Some(ref prev) = prev_non_macron
                && is_english_syllable_pair(prev, &clean)
            {
                return false;
            }
            if is_english_only_orthography(&clean) {
                has_english_only = true;
            }
        }
        if has_macron || !is_solfege_token(&clean) {
            all_solfege = false;
        }
        if matches!(mora.coda, JapaneseCoda::GeminateStop(_))
            && next
                .and_then(clean_ascii_alpha)
                .is_some_and(|nx| !matches!(nx.as_str(), "to" | "so"))
        {
            has_internal_sokuon = true;
        }
        if has_macron || !is_english_or_solfege_homograph(&clean) {
            if has_macron
                || matches!(mora.coda, JapaneseCoda::GeminateStop(_))
                || mora.palatalized
                || matches!(mora.onset, JapaneseOnset::Ts)
            {
                has_sokuon_or_palatal = true;
            }
            distinct_jp += 1;
        }
        prev_non_macron = (!has_macron).then_some(clean);
    }

    if all_solfege {
        return false;
    }
    if active.len() == 1 {
        // Single-mora Japanese lines (e.g. `"te!"`, `"se!"`, `"de"`, `"ne"`, `"yo"`, `"tsu"`,
        // `"kyo"`, `"Tō"`) must be unambiguously non-English and non-pure-vowel.
        let Some((clean, has_macron)) = clean_romaji_alpha(active[0]) else {
            return false;
        };
        if !has_macron
            && matches!(
                clean.as_str(),
                "a" | "i" | "u" | "e" | "o" | "aa" | "ee" | "oo" | "uh" | "ah" | "eh" | "oh" | "n"
            )
        {
            return false;
        }
        return distinct_jp == 1;
    }

    let strong_jp_cue = !has_english_only
        && (has_sokuon_or_palatal || (has_internal_sokuon && distinct_jp * 3 >= active.len()));
    strong_jp_cue || distinct_jp * 2 >= active.len()
}

/// Computes isochronous Japanese mora spoken duration weights when `syllables` is Japanese romaji.
#[must_use]
pub fn try_japanese_mora_weights(syllables: &[&str]) -> Option<Vec<f32>> {
    if !is_japanese_romaji_phrase(syllables) {
        return None;
    }
    let count = syllables.len();
    let mut weights = Vec::with_capacity(count);
    for (idx, &syl) in syllables.iter().enumerate() {
        let next = syllables.get(idx + 1).copied();
        let base = match parse_japanese_mora(syl, next) {
            Some(m) if m.vowel.is_none() => MORAIC_NASAL_ONLY_WEIGHT,
            Some(m) if m.is_heavy() => HEAVY_MORA_WEIGHT,
            Some(_) | None => LIGHT_MORA_WEIGHT,
        };
        let w = if idx + 1 == count && count > 1 {
            base * FINAL_MORA_LENGTHENING
        } else {
            base
        };
        weights.push(w);
    }
    Some(weights)
}

/// Strips `_` melisma placeholders and intra-word `-` syllable hyphens, and converts Japanese
/// Hepburn/Kunrei romaji lines into pure 5-vowel space-separated morae for `PocketTTS`.
#[must_use]
pub fn normalize_lyric_line_for_tts(raw_line: &str) -> String {
    let parsed = parse_lyric_syllables(raw_line);
    let non_mel: Vec<&str> = parsed
        .iter()
        .map(String::as_str)
        .filter(|&s| !s.is_empty() && s != "_")
        .collect();
    if non_mel.is_empty() {
        return String::new();
    }
    if is_japanese_romaji_phrase(&non_mel) {
        let mut out = String::new();
        for (idx, &tok) in non_mel.iter().enumerate() {
            let next = non_mel.get(idx + 1).copied();
            if let Some(mora) = parse_japanese_mora(tok, next) {
                if !out.is_empty() {
                    out.push(' ');
                }
                out.push_str(&mora.to_tts_syllable());
            }
        }
        if !out.is_empty() {
            return out;
        }
    }

    // Non-Japanese (English / general) lyric line: strip `_` melisma markers and `-` syllable
    // hyphens while preserving original word spacing, capitalization, and punctuation.
    let mut words_out = String::new();
    for raw_word in raw_line.split_whitespace() {
        let mut built = String::new();
        for part in raw_word.split('-') {
            let core = part.trim_matches(|c: char| !c.is_alphanumeric() && c != '_');
            if core == "_" {
                continue;
            }
            for ch in part.chars() {
                if ch != '_' {
                    built.push(ch);
                }
            }
        }
        let cleaned = built.trim();
        if cleaned.is_empty() || cleaned.chars().all(|c| !c.is_alphanumeric()) {
            continue;
        }
        if !words_out.is_empty() {
            words_out.push(' ');
        }
        words_out.push_str(cleaned);
    }
    words_out
}

/// Applies a smooth raised-cosine `~28 ms` pre-plosive sokuon (`っ`) occlusion right before
/// `boundary_frame` with zero sample-to-sample click discontinuity.
pub fn apply_sokuon_closure_envelope(
    samples: &mut [f32],
    boundary_frame: usize,
    prev_note_frames: usize,
    sr: f32,
) {
    let sr_safe = sr.max(MIN_SAFE_SR_HZ);
    let min_prev = (libm::roundf(SOKUON_MIN_PREV_NOTE_SEC * sr_safe) as usize).max(16);
    if samples.is_empty() || boundary_frame == 0 || prev_note_frames < min_prev {
        return;
    }
    let b = boundary_frame.min(samples.len());
    let max_closure = (prev_note_frames as f32 * SOKUON_MAX_PREV_NOTE_FRAC) as usize;
    let nominal = libm::roundf(SOKUON_NOMINAL_CLOSURE_SEC * sr_safe) as usize;
    let closure_len = nominal.min(max_closure).min(b);
    let fall_len = (libm::roundf(SOKUON_FALL_SEC * sr_safe) as usize)
        .min(closure_len / 2)
        .max(4);
    let rel_len =
        (libm::roundf(SOKUON_RELEASE_SEC * sr_safe) as usize).min(samples.len().saturating_sub(b));
    if closure_len <= fall_len {
        return;
    }

    let c_start = b - closure_len;
    let hold_start = c_start + fall_len;
    for (k, slot) in samples[c_start..hold_start].iter_mut().enumerate() {
        let u = (k as f32) / (fall_len as f32);
        let gain = SOKUON_OCCLUSION_FLOOR
            + (1.0 - SOKUON_OCCLUSION_FLOOR) * 0.5 * (1.0 + libm::cosf(u * PI));
        *slot *= gain;
    }
    for slot in &mut samples[hold_start..b] {
        *slot *= SOKUON_OCCLUSION_FLOOR;
    }
    if rel_len > 0 {
        for (k, slot) in samples[b..b + rel_len].iter_mut().enumerate() {
            let u = ((k + 1) as f32) / (rel_len as f32);
            let gain = SOKUON_OCCLUSION_FLOOR
                + (1.0 - SOKUON_OCCLUSION_FLOOR) * 0.5 * (1.0 - libm::cosf(u * PI));
            *slot *= gain;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        JapaneseVowel, is_geminate_sokuon_pair, is_japanese_romaji_phrase,
        normalize_lyric_line_for_tts, parse_japanese_mora,
    };

    #[test]
    fn detects_japanese_romaji_with_zero_english_or_solfege_false_positives() {
        assert!(is_japanese_romaji_phrase(&[
            "Don", "don", "don", "ki", "Don", "ki", "ho", "te"
        ]));
        assert!(is_japanese_romaji_phrase(&[
            "nan", "de", "mo", "so", "rot", "te"
        ]));
        assert!(is_japanese_romaji_phrase(&["yap", "pa", "ri"]));
        assert!(is_japanese_romaji_phrase(&[
            "mi", "ra", "ku", "ru", "shop", "pin", "gu"
        ]));
        assert!(is_japanese_romaji_phrase(&["To", "kyo", "no", "yo", "ru"]));
        assert!(is_japanese_romaji_phrase(&["te"]));
        assert!(is_japanese_romaji_phrase(&["se"]));
        assert!(is_japanese_romaji_phrase(&["de", "_"]));

        // English lyrics, test tokens, and solfege must never misclassify as Japanese.
        assert!(!is_japanese_romaji_phrase(&[
            "Walk", "ing", "through", "the", "ne", "on", "rain", "_"
        ]));
        assert!(!is_japanese_romaji_phrase(&["la", "ti"]));
        assert!(!is_japanese_romaji_phrase(&[
            "do", "re", "mi", "fa", "so", "la", "ti"
        ]));
        assert!(!is_japanese_romaji_phrase(&["go", "to", "me", "no", "so"]));
        assert!(!is_japanese_romaji_phrase(&["probe"]));
        assert!(!is_japanese_romaji_phrase(&["one", "two"]));
        assert!(!is_japanese_romaji_phrase(&["over", "lap"]));
        assert!(!is_japanese_romaji_phrase(&["Uh"]));
        assert!(!is_japanese_romaji_phrase(&["ha"]));
        assert!(!is_japanese_romaji_phrase(&["aah"]));
    }

    #[test]
    fn normalizes_melisma_and_respells_japanese_five_vowels_and_sokuon() {
        assert_eq!(
            normalize_lyric_line_for_tts("Walk-ing _ rain _"),
            "Walking rain"
        );
        assert_eq!(normalize_lyric_line_for_tts("probe"), "probe");
        assert_eq!(normalize_lyric_line_for_tts("Don-ki-ho-_"), "dohn kee hoh");
        assert_eq!(normalize_lyric_line_for_tts("te!"), "teh");
        assert_eq!(normalize_lyric_line_for_tts("de _"), "deh");
        assert_eq!(normalize_lyric_line_for_tts("yap-pa-ri"), "yahp pah ree");
        assert_eq!(
            normalize_lyric_line_for_tts("nan-de-mo so-rot-te"),
            "nahn deh moh soh roht teh"
        );
        assert!(is_geminate_sokuon_pair("yap", "pa"));
        assert!(is_geminate_sokuon_pair("tat", "ta"));
        assert!(is_geminate_sokuon_pair("rot", "te"));
        assert!(is_geminate_sokuon_pair("shop", "pin"));
        assert!(!is_geminate_sokuon_pair("don", "ki"));
        let kyo = parse_japanese_mora("kyo", None).expect("parse kyo");
        assert!(kyo.palatalized && kyo.vowel == Some(JapaneseVowel::O));

        // Hepburn macrons, fya/fyu/fyo, dzu/dzi/dya/dyu/dyo, and c-sokuon.
        assert!(is_japanese_romaji_phrase(&[
            "Tō", "kyō", "shū", "ē", "ā", "ī"
        ]));
        let too = parse_japanese_mora("Tō", None).expect("parse Tō");
        assert!(too.long_vowel && too.vowel == Some(JapaneseVowel::O));
        for (tok, expected_vowel, pal) in [
            ("fya", JapaneseVowel::A, true),
            ("fyu", JapaneseVowel::U, true),
            ("fyo", JapaneseVowel::O, true),
            ("dzu", JapaneseVowel::U, false),
            ("dzi", JapaneseVowel::I, false),
            ("dya", JapaneseVowel::A, true),
            ("dyu", JapaneseVowel::U, true),
            ("dyo", JapaneseVowel::O, true),
        ] {
            let m = parse_japanese_mora(tok, None).expect("parse extended mora");
            assert_eq!((m.vowel, m.palatalized), (Some(expected_vowel), pal));
        }
        assert!(is_geminate_sokuon_pair("mac", "cha"));
        assert!(is_geminate_sokuon_pair("koc", "chi"));
        assert!(!is_geminate_sokuon_pair("mac", "ta"));
        assert!(!is_japanese_romaji_phrase(&["tú", "für"]));
    }

    #[test]
    fn rejects_english_cvvc_sokuon_homographs_and_syllable_pairs_while_preserving_japanese() {
        for blocked_stop in [
            "meet", "feet", "boot", "root", "shoot", "shout", "keep", "deep", "book", "took",
            "loop", "hoop",
        ] {
            for next in ["to", "pa", "ki"] {
                assert!(
                    parse_japanese_mora(blocked_stop, Some(next)).is_none(),
                    "`{blocked_stop}` before `{next}` must not parse as sokuon"
                );
            }
        }
        for blocked_m in ["boom", "room", "zoom", "seem", "deem", "loom"] {
            assert!(
                parse_japanese_mora(blocked_m, Some("me")).is_none(),
                "`{blocked_m}` must not parse as bilabial moraic nasal"
            );
        }
        for (a, b) in [
            ("tat", "ta"),
            ("yap", "pa"),
            ("rot", "te"),
            ("shop", "pin"),
            ("mac", "cha"),
            ("koc", "chi"),
            ("ip", "pai"),
            ("kit", "to"),
            ("zut", "to"),
            ("sam", "po"),
            ("kam", "pai"),
            ("shim", "bun"),
        ] {
            assert!(
                parse_japanese_mora(a, Some(b)).is_some(),
                "genuine Japanese `{a}-{b}` must parse"
            );
        }

        let english_phrases: &[&[&str]] = &[
            &["I", "sat", "to", "see", "you"],
            &["I", "meet", "to", "see", "you"],
            &["we", "chat", "to", "you"],
            &["we", "miss", "so"],
            &["we", "tat", "to", "you"],
            &["been"],
            &["she", "been"],
            &["boom", "me"],
            &["mein"],
            &["ne", "on"],
            &["fi", "re"],
            &["si", "ren"],
            &["o", "pen"],
            &["he", "ro"],
            &["ze", "ro"],
            &["hu", "man"],
            &["wo", "man"],
            &["wo", "men"],
            &["ta", "ken"],
            &["be", "gin"],
            &["e", "ven"],
            &["se", "ven"],
            &["ra", "di", "o"],
            &["vi", "de", "o"],
            &["de", "si", "re"],
        ];
        for phrase in english_phrases {
            assert!(
                !is_japanese_romaji_phrase(phrase),
                "English/German phrase {phrase:?} must not classify as Japanese"
            );
        }

        let japanese_phrases: &[&[&str]] = &[
            &["Nee", "do", "ko", "i", "ku", "no?"],
            &["Don", "Don", "Don", "ki"],
            &["mi", "ra", "ku", "ru", "shop", "pin", "gu"],
            &["shop", "pin", "gu"],
            &["bo", "ryu", "mu", "man", "ten"],
            &["ki", "ho", "te"],
            &["mac", "cha"],
            &["koc", "chi"],
            &["tat", "ta"],
            &["yap", "pa"],
            &["rot", "te"],
            &["zut", "to"],
            &["sam", "po"],
            &["shim", "bun"],
            &["Tō", "kyō"],
            &["te!"],
            &["se!"],
            &["de"],
            &["ne"],
            &["yo"],
            &["tsu"],
            &["kyo"],
            &["Tō"],
        ];
        for phrase in japanese_phrases {
            assert!(
                is_japanese_romaji_phrase(phrase),
                "Japanese phrase {phrase:?} must classify as Japanese"
            );
        }
    }
}
