//! OSC address pattern matching (OSC 1.0 §6).

use alloc::vec::Vec;

/// Check whether an OSC address pattern matches a concrete address.
///
/// Supported wildcards:
/// - `*` — matches any sequence of characters (including empty)
/// - `?` — matches any single character
/// - `[abc]` — matches any character in the set
/// - `[!abc]` — matches any character *not* in the set
/// - `{foo,bar}` — matches any of the comma-separated alternatives
#[must_use]
pub fn osc_pattern_match(pattern: &str, address: &str) -> bool {
    match_recursive(pattern.as_bytes(), address.as_bytes())
}

/// Recursive core of the pattern matcher operating on byte slices.
fn match_recursive(pat: &[u8], addr: &[u8]) -> bool {
    let mut pi = 0;
    let mut ai = 0;

    while pi < pat.len() {
        match pat[pi] {
            b'*' => {
                // Try matching the rest of the pattern against every possible
                // suffix of addr (including the current position).
                pi += 1;
                // Optimisation: consecutive stars are equivalent to one.
                while pi < pat.len() && pat[pi] == b'*' {
                    pi += 1;
                }
                // If `*` is the last thing in the pattern, it matches everything.
                if pi == pat.len() {
                    return true;
                }
                // Try each remaining suffix.
                for try_ai in ai..=addr.len() {
                    if match_recursive(&pat[pi..], &addr[try_ai..]) {
                        return true;
                    }
                }
                return false;
            }
            b'?' => {
                if ai >= addr.len() {
                    return false;
                }
                pi += 1;
                ai += 1;
            }
            b'[' => {
                if ai >= addr.len() {
                    return false;
                }
                pi += 1; // skip '['
                let negate = pi < pat.len() && pat[pi] == b'!';
                if negate {
                    pi += 1;
                }
                let matched = match_char_class(&pat[pi..], addr[ai]);
                let (class_matched, consumed) = matched;
                pi += consumed;
                // skip closing ']'
                if pi < pat.len() && pat[pi] == b']' {
                    pi += 1;
                }
                if class_matched == negate {
                    // negate XOR matched => fail
                    return false;
                }
                ai += 1;
            }
            b'{' => {
                return match_alternatives(&pat[pi..], &addr[ai..]);
            }
            ch => {
                if ai >= addr.len() || addr[ai] != ch {
                    return false;
                }
                pi += 1;
                ai += 1;
            }
        }
    }

    ai == addr.len()
}

/// Check if `ch` is in the character class described by `class_bytes`.
///
/// `class_bytes` starts *after* the opening `[` (and optional `!`).
/// Returns `(is_matched, bytes_consumed_up_to_but_not_including_closing_bracket)`.
const fn match_char_class(class_bytes: &[u8], ch: u8) -> (bool, usize) {
    let mut matched = false;
    let mut i = 0;

    while i < class_bytes.len() && class_bytes[i] != b']' {
        // Range: a-z
        if i + 2 < class_bytes.len() && class_bytes[i + 1] == b'-' && class_bytes[i + 2] != b']' {
            let lo = class_bytes[i];
            let hi = class_bytes[i + 2];
            if ch >= lo && ch <= hi {
                matched = true;
            }
            i += 3;
        } else {
            if class_bytes[i] == ch {
                matched = true;
            }
            i += 1;
        }
    }

    (matched, i)
}

/// Handle `{alt1,alt2,...}` alternatives starting at `pat[0] == '{'`.
fn match_alternatives(pat: &[u8], addr: &[u8]) -> bool {
    // Find the closing '}'.
    let Some(close) = pat.iter().position(|&b| b == b'}') else {
        return false;
    };
    let rest_pat = &pat[close + 1..];
    let alternatives = &pat[1..close]; // between { and }

    // Split on ',' and try each alternative.
    let mut start = 0;
    let mut i = 0;
    while i <= alternatives.len() {
        if i == alternatives.len() || alternatives[i] == b',' {
            let alt = &alternatives[start..i];
            // Build candidate: alt + rest_pat
            let mut combined = Vec::with_capacity(alt.len() + rest_pat.len());
            combined.extend_from_slice(alt);
            combined.extend_from_slice(rest_pat);
            if match_recursive(&combined, addr) {
                return true;
            }
            start = i + 1;
        }
        i += 1;
    }

    false
}
