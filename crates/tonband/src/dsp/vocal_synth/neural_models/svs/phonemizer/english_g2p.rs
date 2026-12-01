//! English inflectional morphology (`-s/-z`, `-es`, `-ies`, `-ed`, `-ied`) and singing-aware
//! orthographic grapheme-to-phoneme (`G2P`) rules using strictly training-safe `ZHEN_PHONE_SET` tags.

use alloc::{format, vec::Vec};

use super::{is_unvoiced_consonant_phone, is_vowel_phone, lexicon::lookup_lexicon};

#[inline]
pub(super) const fn is_ascii_vowel(b: u8) -> bool {
    matches!(b, b'a' | b'e' | b'i' | b'o' | b'u' | b'y')
}

#[inline]
const fn is_velar_or_vowel_after_wa(nb: u8, next2: Option<u8>) -> bool {
    is_ascii_vowel(nb)
        || matches!(nb, b'g' | b'k' | b'x')
        || (nb == b'c' && matches!(next2, Some(b'k')))
        || (nb == b'n' && matches!(next2, Some(b'g' | b'k')))
}

#[inline]
pub(super) const fn single_consonant_phone(b: u8) -> Option<&'static str> {
    match b {
        b'b' => Some("B"),
        b'd' => Some("D"),
        b'f' => Some("F"),
        b'g' => Some("G"),
        b'h' => Some("HH"),
        b'j' => Some("JH"),
        b'k' => Some("K"),
        b'l' => Some("L"),
        b'm' => Some("M"),
        b'n' => Some("N"),
        b'p' => Some("P"),
        b'r' => Some("R"),
        b's' => Some("S"),
        b't' => Some("T"),
        b'v' => Some("V"),
        b'w' => Some("W"),
        b'z' => Some("Z"),
        _ => None,
    }
}

#[inline]
const fn is_sibilant_or_affricate_phone(phone: &str) -> bool {
    matches!(
        phone.as_bytes(),
        b"S" | b"Z" | b"SH" | b"ZH" | b"CH" | b"JH"
    )
}

#[inline]
const fn is_stressed_final_y_verb(word: &str) -> bool {
    matches!(
        word.as_bytes(),
        b"apply" | b"reply" | b"supply" | b"deny" | b"rely" | b"july" | b"defy"
    )
}

fn push_plural_s_for_stem(base: &mut Vec<&'static str>) {
    let last_ph = base.last().copied().unwrap_or("");
    if is_sibilant_or_affricate_phone(last_ph) {
        base.extend_from_slice(&["IH0", "Z"]);
    } else if is_unvoiced_consonant_phone(last_ph) {
        base.push("S");
    } else {
        base.push("Z");
    }
}

fn push_past_d_for_stem(base: &mut Vec<&'static str>) {
    let last_ph = base.last().copied().unwrap_or("");
    if matches!(last_ph, "T" | "D") {
        base.extend_from_slice(&["IH0", "D"]);
    } else if is_unvoiced_consonant_phone(last_ph) {
        base.push("T");
    } else {
        base.push("D");
    }
}

fn resolve_stem_phones(stem: &str, default_vowel: &'static str) -> Vec<&'static str> {
    lookup_lexicon(stem).map_or_else(|| orthographic_g2p(stem, default_vowel), <[&str]>::to_vec)
}

fn resolve_y_stem_for_i_suffix(
    stem: &str,
    default_vowel: &'static str,
) -> Option<Vec<&'static str>> {
    let sb = stem.as_bytes();
    if sb.is_empty() || stem.ends_with("qu") {
        return None;
    }
    let last_b = sb[sb.len() - 1];
    if is_ascii_vowel(last_b) {
        return None;
    }
    let has_prior_vowel = sb.iter().any(|&b| is_ascii_vowel(b));
    if !has_prior_vowel {
        // Monosyllabic `C(C)+ies/ied` (`cries, flies, skies, tries, lies, dies, ties` -> `AY1`).
        let ie_word = format!("{stem}ie");
        return Some(resolve_stem_phones(&ie_word, default_vowel));
    }
    // Multisyllabic `...C+ies/ied` (`ladies, cities, stories -> IY0`; `replies -> AY1`).
    let y_word = format!("{stem}y");
    Some(resolve_stem_phones(&y_word, default_vowel))
}

fn is_silent_e_stem(stem_vce: &str) -> bool {
    let stem_b = stem_vce.as_bytes();
    let sn = stem_b.len();
    if sn < 3 || stem_b[sn - 1] != b'e' {
        return false;
    }
    if lookup_lexicon(stem_vce).is_some() {
        return true;
    }
    if stem_b.ends_with(b"are")
        || stem_b.ends_with(b"ire")
        || stem_b.ends_with(b"ture")
        || stem_b.ends_with(b"ange")
        || stem_b.ends_with(b"aste")
        || stem_b.ends_with(b"dge")
        || stem_b.ends_with(b"nge")
    {
        return true;
    }
    if sn >= 5
        && stem_b[..sn - 3].iter().any(|&b| is_ascii_vowel(b))
        && matches!(
            &stem_b[sn - 3..],
            b"ene" | b"ele" | b"ere" | b"ore" | b"ite" | b"use"
        )
    {
        return false;
    }
    let pre_e = stem_b[sn - 2];
    (sn == 3 && is_ascii_vowel(stem_b[0]) && matches!(pre_e, b'c' | b'g'))
        || (sn >= 4
            && is_ascii_vowel(stem_b[sn - 3])
            && (sn < 5 || !is_ascii_vowel(stem_b[sn - 4]))
            && !is_ascii_vowel(pre_e)
            && !matches!(pre_e, b'x' | b'w' | b'y' | b'h'))
        || (sn >= 5 && matches!(&stem_b[sn - 3..sn - 1], b"nc" | b"dg" | b"ng" | b"rg"))
}

fn try_phonemize_past_ed(word: &str, default_vowel: &'static str) -> Option<Vec<&'static str>> {
    let n = word.len();
    let wb = word.as_bytes();
    if n < 4 || !wb.ends_with(b"ed") || wb.ends_with(b"eed") {
        return None;
    }
    let stem_vce = &word[..n - 1];
    if let Some(lex) = lookup_lexicon(stem_vce) {
        let mut base = lex.to_vec();
        push_past_d_for_stem(&mut base);
        return Some(base);
    }
    let raw_stem = &word[..n - 2];
    if let Some(lex) = lookup_lexicon(raw_stem) {
        let mut base = lex.to_vec();
        push_past_d_for_stem(&mut base);
        return Some(base);
    }
    if is_silent_e_stem(stem_vce) {
        let mut base = resolve_stem_phones(stem_vce, default_vowel);
        push_past_d_for_stem(&mut base);
        return Some(base);
    }
    let rb = raw_stem.as_bytes();
    let rn = rb.len();
    if !rb.iter().any(|&b| is_ascii_vowel(b)) {
        return None;
    }
    let dedup_stem = if rn >= 3
        && rb[rn - 1] == rb[rn - 2]
        && !is_ascii_vowel(rb[rn - 1])
        && !matches!(rb[rn - 1], b'l' | b's' | b'f' | b'z')
    {
        &raw_stem[..rn - 1]
    } else {
        raw_stem
    };
    let mut base = lookup_lexicon(raw_stem)
        .or_else(|| lookup_lexicon(dedup_stem))
        .map_or_else(
            || orthographic_g2p(dedup_stem, default_vowel),
            <[&str]>::to_vec,
        );
    push_past_d_for_stem(&mut base);
    Some(base)
}

/// Resolves regular English plural/verb `-s/-es/-ies` and past `-ed/-ied` inflections while
/// preserving voiced coda assimilation (`bends -> Z`, `beats -> S`, `ladies -> IY0 Z`, `skies -> AY1 Z`).
pub(super) fn try_phonemize_inflection(
    word: &str,
    default_vowel: &'static str,
) -> Option<Vec<&'static str>> {
    let bytes = word.as_bytes();
    let n = bytes.len();

    if n >= 4
        && bytes.ends_with(b"ies")
        && let Some(mut base) = resolve_y_stem_for_i_suffix(&word[..n - 3], default_vowel)
    {
        base.push("Z");
        return Some(base);
    }
    if n >= 4
        && bytes.ends_with(b"ied")
        && let Some(mut base) = resolve_y_stem_for_i_suffix(&word[..n - 3], default_vowel)
    {
        base.push("D");
        return Some(base);
    }
    if n >= 4
        && bytes.ends_with(b"ows")
        && !matches!(word, "cows" | "brows" | "vows" | "plows" | "allows")
    {
        let mut base = resolve_stem_phones(&word[..n - 1], default_vowel);
        base.push("Z");
        return Some(base);
    }
    if n >= 4 && bytes.ends_with(b"oes") && !matches!(word, "shoes" | "foes" | "toes" | "woes") {
        let mut base = resolve_stem_phones(&word[..n - 2], default_vowel);
        base.push("Z");
        return Some(base);
    }
    if n >= 4 && bytes.ends_with(b"es") {
        let stem_vce = &word[..n - 1];
        if let Some(lex) = lookup_lexicon(stem_vce) {
            let mut base = lex.to_vec();
            push_plural_s_for_stem(&mut base);
            return Some(base);
        }
        let is_short_sibilant_es = matches!(word, "buses" | "pluses" | "gases" | "yeses")
            || (n >= 7 && bytes.ends_with(b"uses") && lookup_lexicon(&word[..n - 2]).is_some())
            || (n >= 7 && bytes.ends_with(b"uses") && !is_silent_e_stem(stem_vce));
        if is_short_sibilant_es {
            let mut base = resolve_stem_phones(&word[..n - 2], default_vowel);
            base.extend_from_slice(&["IH0", "Z"]);
            return Some(base);
        }
        if is_silent_e_stem(stem_vce) {
            let mut base = resolve_stem_phones(stem_vce, default_vowel);
            push_plural_s_for_stem(&mut base);
            return Some(base);
        }
        if bytes.ends_with(b"shes")
            || bytes.ends_with(b"ches")
            || bytes.ends_with(b"xes")
            || bytes.ends_with(b"sses")
            || bytes.ends_with(b"zes")
        {
            let mut base = resolve_stem_phones(&word[..n - 2], default_vowel);
            base.extend_from_slice(&["IH0", "Z"]);
            return Some(base);
        }
    }
    if let Some(past) = try_phonemize_past_ed(word, default_vowel) {
        return Some(past);
    }
    if n >= 3
        && bytes[n - 1] == b's'
        && !bytes.ends_with(b"ss")
        && !bytes.ends_with(b"us")
        && !bytes.ends_with(b"is")
        && !bytes.ends_with(b"os")
        && !matches!(
            word,
            "yes" | "gas" | "atlas" | "canvas" | "texas" | "christmas" | "chaos" | "lens" | "mars"
        )
    {
        let stem = &word[..n - 1];
        if stem.bytes().any(is_ascii_vowel) {
            let mut base = resolve_stem_phones(stem, default_vowel);
            push_plural_s_for_stem(&mut base);
            return Some(base);
        }
    }
    None
}

const fn match_multi_char_cluster(
    word: &str,
    bytes: &[u8],
    i: usize,
    eff_len: usize,
) -> Option<(&'static [&'static str], usize)> {
    let (_, tail) = bytes.split_at(i);
    let wb = word.as_bytes();
    match tail {
        [b'w', b'h', b'o', ..] if i == 0 => return Some((&["HH"], i + 2)),
        [b'o' | b'a', b'u', b'g', b'h', b't', ..] => return Some((&["AO1", "T"], i + 5)),
        b"tion" => return Some((&["SH", "AH0", "N"], eff_len)),
        b"ture" => return Some((&["CH", "ER0"], eff_len)),
        b"ange" => return Some((&["EY1", "N", "JH"], eff_len)),
        b"angel" => return Some((&["EY1", "N", "JH", "AH0", "L"], eff_len)),
        b"anger" if !matches!(wb, b"anger" | b"hanger") => {
            return Some((&["EY1", "N", "JH", "ER0"], eff_len));
        }
        b"dge" => return Some((&["JH"], eff_len)),
        b"nge" => return Some((&["N", "JH"], eff_len)),
        b"ire" => return Some((&["AY1", "ER0"], eff_len)),
        b"are" if i > 0 => return Some((&["EH1", "R"], eff_len)),
        [b'a', b'i', b'r', ..] => return Some((&["EH1", "R"], i + 3)),
        b"all" => return Some((&["AO1", "L"], eff_len)),
        b"old" => return Some((&["OW1", "L", "D"], eff_len)),
        b"oll" => return Some((&["OW1", "L"], eff_len)),
        [b'w', b'o', b'r', b'r', ..] => return Some((&["W", "ER1"], i + 4)),
        [b'w', b'o', b'r', c, ..] if !is_ascii_vowel(*c) && !matches!(wb, b"worn" | b"sworn") => {
            return Some((&["W", "ER1"], i + 3));
        }
        _ => {}
    }
    if i + 3 <= eff_len {
        match (bytes[i], bytes[i + 1], bytes[i + 2]) {
            (b'i', b'g', b'h') => return Some((&["AY1"], i + 3)),
            (b't', b'c', b'h') => return Some((&["CH"], i + 3)),
            (b't', b's', b'u') => return Some((&["T", "S", "UW1"], i + 3)),
            _ => {}
        }
    }
    None
}

const fn match_digraph(
    word: &str,
    bytes: &[u8],
    i: usize,
    eff_len: usize,
    pair: [u8; 2],
) -> Option<&'static [&'static str]> {
    let n = bytes.len();
    let (_, tail) = bytes.split_at(i);
    match &pair {
        b"sh" => Some(&["SH"]),
        b"ch" => Some(&["CH"]),
        b"th" => Some(&["TH"]),
        b"ph" => Some(&["F"]),
        b"wh" => Some(&["W"]),
        b"kn" if i == 0 => Some(&["N"]),
        b"wr" if i == 0 => Some(&["R"]),
        b"mb" if i + 2 == eff_len => Some(&["M"]),
        b"ng" => Some(if matches!(tail, [b'n', b'g', b'e', b'l', ..]) {
            &["N", "JH"]
        } else {
            &["NG"]
        }),
        b"nk" => Some(&["NG", "K"]),
        b"ck" => Some(&["K"]),
        b"qu" => Some(&["K", "W"]),
        b"ee" | b"ea" => Some(&["IY1"]),
        b"ie" => Some(if i + 2 == n && n <= 4 {
            &["AY1"]
        } else {
            &["IY1"]
        }),
        b"ue" => {
            if i + 2 == n && (i == 0 || !matches!(bytes[i - 1], b'g' | b'q')) {
                Some(&["UW1"])
            } else {
                None
            }
        }
        b"oo" | b"ew" => Some(&["UW1"]),
        b"ai" | b"ay" | b"ei" | b"ey" => Some(&["EY1"]),
        b"oa" | b"oe" => Some(&["OW1"]),
        b"ou" => Some(&["AW1"]),
        b"ow" => Some(
            if i + 2 == eff_len
                && !matches!(
                    word.as_bytes(),
                    b"now" | b"how" | b"cow" | b"brow" | b"vow" | b"plow" | b"wow" | b"allow"
                )
            {
                &["OW1"]
            } else {
                &["AW1"]
            },
        ),
        b"oi" | b"oy" => Some(&["OY1"]),
        b"au" | b"aw" => Some(&["AO1"]),
        b"ar" => Some(if i > 0 && bytes[i - 1] == b'w' {
            &["AO1", "R"]
        } else {
            &["AA1", "R"]
        }),
        b"er" | b"ir" | b"ur" => Some(&["ER1"]),
        b"or" => Some(&["AO1", "R"]),
        _ => None,
    }
}

/// Converts a lowercase ASCII English word or syllable into training-safe `ARPAbet` tokens.
pub(super) fn orthographic_g2p(word: &str, default_vowel: &'static str) -> Vec<&'static str> {
    let bytes = word.as_bytes();
    let n = bytes.len();
    let silent_final_e = n >= 3
        && bytes[n - 1] == b'e'
        && !is_ascii_vowel(bytes[n - 2])
        && bytes[..n - 2].iter().any(|&b| is_ascii_vowel(b));
    let vce_single_cons = silent_final_e && is_ascii_vowel(bytes[n - 3]);
    let eff_len = if silent_final_e { n - 1 } else { n };

    let mut out = Vec::with_capacity(n);
    let mut i = 0usize;
    while i < eff_len {
        if let Some((phones, next_i)) = match_multi_char_cluster(word, bytes, i, eff_len) {
            out.extend_from_slice(phones);
            i = next_i;
            continue;
        }
        let b = bytes[i];
        let eff_bytes = &bytes[..eff_len];
        let next = eff_bytes.get(i + 1).copied();
        let next2 = eff_bytes.get(i + 2).copied();
        let raw_next = bytes.get(i + 1).copied();

        if let Some(n1) = next {
            let pair = [b, n1];
            if let Some(ps) = match_digraph(word, bytes, i, eff_len, pair) {
                out.extend_from_slice(ps);
                i += 2;
                continue;
            }
            if pair[0] == pair[1] && !is_ascii_vowel(b) {
                if let Some(cp) = single_consonant_phone(b) {
                    out.push(cp);
                }
                i += 2;
                continue;
            }
        }

        let after_raw = &bytes[i + 1..n];
        let before_tion_or_ture = after_raw == b"tion" || after_raw == b"ture";
        let is_last_vowel = !bytes[i + 1..eff_len].iter().any(|&c| is_ascii_vowel(c));
        let aste_long = silent_final_e
            && eff_len >= 3
            && &bytes[eff_len - 3..eff_len] == b"ast"
            && i + 3 == eff_len;
        let long = vce_single_cons && is_last_vowel;
        let prev = i.checked_sub(1).map(|pi| bytes[pi]);

        match b {
            b'a' => out.push(if long || aste_long || before_tion_or_ture {
                "EY1"
            } else if i + 1 == n
                || (prev == Some(b'w')
                    && next.is_some_and(|nb| !is_velar_or_vowel_after_wa(nb, next2)))
            {
                "AA1"
            } else {
                "AE1"
            }),
            b'e' => out.push(if long { "IY1" } else { "EH1" }),
            b'i' => out.push(if long {
                "AY1"
            } else if i + 1 == n {
                "IY1"
            } else {
                "IH1"
            }),
            b'o' => out.push(if long || i + 1 == n || after_raw == b"tion" {
                "OW1"
            } else {
                "AA1"
            }),
            b'u' => {
                if after_raw == b"ture" && matches!(prev, Some(b'f' | b'c' | b'm')) {
                    out.extend_from_slice(&["Y", "UW1"]);
                } else {
                    out.push(if long || i + 1 == n || after_raw == b"ture" {
                        "UW1"
                    } else {
                        "AH1"
                    });
                }
            }
            b'y' => {
                if i == 0 && next.is_some_and(is_ascii_vowel) {
                    out.push("Y");
                } else if long {
                    out.push("AY1");
                } else if i + 1 == eff_len {
                    let has_prior_vowel = bytes[..i].iter().any(|&c| is_ascii_vowel(c));
                    out.push(if has_prior_vowel && !is_stressed_final_y_verb(word) {
                        "IY0"
                    } else {
                        "AY1"
                    });
                } else {
                    out.push("IH1");
                }
            }
            b'x' => out.extend_from_slice(&["K", "S"]),
            b'c' => out.push(if matches!(raw_next, Some(b'e' | b'i' | b'y')) {
                "S"
            } else {
                "K"
            }),
            b'g' => out.push(if matches!(raw_next, Some(b'e' | b'i' | b'y')) {
                "JH"
            } else {
                "G"
            }),
            other => {
                if let Some(cp) = single_consonant_phone(other) {
                    out.push(cp);
                }
            }
        }
        i += 1;
    }

    if !out.iter().any(|&p| is_vowel_phone(p)) {
        out.push(default_vowel);
    }
    out
}
