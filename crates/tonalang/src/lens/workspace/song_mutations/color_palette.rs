//! Canonical `Tona` clip color tag palette (`SPEC.md` §13.3) and string literal escaping.

use alloc::string::String;

struct PaletteColor {
    name: &'static str,
    hex: &'static str,
}

const CANONICAL_PALETTE: [PaletteColor; 20] = [
    PaletteColor {
        name: "teal",
        hex: "#14B8A6",
    },
    PaletteColor {
        name: "amber",
        hex: "#F59E0B",
    },
    PaletteColor {
        name: "magenta",
        hex: "#D946EF",
    },
    PaletteColor {
        name: "cyan",
        hex: "#06B6D4",
    },
    PaletteColor {
        name: "violet",
        hex: "#8B5CF6",
    },
    PaletteColor {
        name: "emerald",
        hex: "#10B981",
    },
    PaletteColor {
        name: "coral",
        hex: "#FF6B6B",
    },
    PaletteColor {
        name: "rose",
        hex: "#F43F5E",
    },
    PaletteColor {
        name: "gold",
        hex: "#EAB308",
    },
    PaletteColor {
        name: "lime",
        hex: "#84CC16",
    },
    PaletteColor {
        name: "indigo",
        hex: "#6366F1",
    },
    PaletteColor {
        name: "sky",
        hex: "#0EA5E9",
    },
    PaletteColor {
        name: "orange",
        hex: "#F97316",
    },
    PaletteColor {
        name: "red",
        hex: "#EF4444",
    },
    PaletteColor {
        name: "green",
        hex: "#22C55E",
    },
    PaletteColor {
        name: "blue",
        hex: "#3B82F6",
    },
    PaletteColor {
        name: "purple",
        hex: "#A855F7",
    },
    PaletteColor {
        name: "pink",
        hex: "#EC4899",
    },
    PaletteColor {
        name: "yellow",
        hex: "#FACC15",
    },
    PaletteColor {
        name: "slate",
        hex: "#64748B",
    },
];

const fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

const fn hex_byte(hi: u8, lo: u8) -> Option<u8> {
    let Some(h) = hex_nibble(hi) else {
        return None;
    };
    let Some(l) = hex_nibble(lo) else {
        return None;
    };
    Some((h << 4) | l)
}

fn parse_hex_rgb(raw: &str) -> Option<(u8, u8, u8)> {
    let trimmed = raw.trim();
    let hex = trimmed.strip_prefix('#').unwrap_or(trimmed).as_bytes();
    if (hex.len() == 6 || hex.len() == 8) && hex.iter().all(u8::is_ascii_hexdigit) {
        let r = hex_byte(hex[0], hex[1])?;
        let g = hex_byte(hex[2], hex[3])?;
        let b = hex_byte(hex[4], hex[5])?;
        return Some((r, g, b));
    }
    if hex.len() == 3 && hex.iter().all(u8::is_ascii_hexdigit) {
        let r = hex_nibble(hex[0])? * 17;
        let g = hex_nibble(hex[1])? * 17;
        let b = hex_nibble(hex[2])? * 17;
        return Some((r, g, b));
    }
    None
}

/// Converts any color input (`"#FF5500"`, `"#sky-blue"`, `"teal"`, `"#0EA5E9"`) into a guaranteed
/// lex-clean canonical `Tona` color tag name (without `#`, matching `[a-z0-9_]+`).
#[must_use]
pub fn canonicalize_tona_color_name(raw: &str) -> String {
    let trimmed = raw.trim();
    let without_hash = trimmed.trim_start_matches(['#', ':']);
    if let Some(exact) = CANONICAL_PALETTE
        .iter()
        .find(|p| p.name.eq_ignore_ascii_case(without_hash))
    {
        return String::from(exact.name);
    }
    if let Some((r, g, b)) = parse_hex_rgb(trimmed) {
        let upper_hex = alloc::format!("#{r:02X}{g:02X}{b:02X}");
        if let Some(exact_rgb) = CANONICAL_PALETTE
            .iter()
            .find(|p| p.hex.eq_ignore_ascii_case(&upper_hex))
        {
            return String::from(exact_rgb.name);
        }
        return alloc::format!("{r:02x}{g:02x}{b:02x}");
    }
    let mut sanitized = String::with_capacity(without_hash.len());
    let mut prev_under = false;
    for ch in without_hash.chars() {
        if ch.is_ascii_alphanumeric() {
            sanitized.push(ch.to_ascii_lowercase());
            prev_under = false;
        } else if !prev_under && !sanitized.is_empty() {
            sanitized.push('_');
            prev_under = true;
        }
    }
    while sanitized.ends_with('_') {
        sanitized.pop();
    }
    match sanitized.as_str() {
        "" | "turquoise" | "mint" => String::from("teal"),
        "sky_blue" | "light_blue" | "azure" => String::from("sky"),
        "crimson" | "scarlet" => String::from("red"),
        "lavender" | "lilac" => String::from("violet"),
        _ => {
            if sanitized.chars().next().is_some_and(|c| c.is_ascii_digit()) {
                String::from("teal")
            } else {
                sanitized
            }
        }
    }
}

/// Maps a `Tona` color tag (`"#teal"`, `"#ff5500"`, `"orange"`, etc.) to its `#RRGGBB` hex string.
#[must_use]
pub fn color_tag_to_hex(tag: &str) -> Option<String> {
    let clean = tag.trim().trim_start_matches(['#', ':']);
    if let Some(found) = CANONICAL_PALETTE
        .iter()
        .find(|p| p.name.eq_ignore_ascii_case(clean))
    {
        return Some(String::from(found.hex));
    }
    if let Some((r, g, b)) = parse_hex_rgb(clean) {
        return Some(alloc::format!("#{r:02X}{g:02X}{b:02X}"));
    }
    None
}

/// Escapes `\` and `"` and strips `\r`/`\n` so quoted `name: "..."` and `marker <pos> "..."`
/// strings in `song { }` never break `Tona` lexing or formatting.
#[must_use]
pub fn escape_tona_quoted_str(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '\r' | '\n' => out.push(' '),
            '\\' => {
                if chars.peek() == Some(&'"') {
                    out.push('\\');
                    if let Some(q) = chars.next() {
                        out.push(q);
                    }
                } else {
                    out.push_str("\\\\");
                }
            }
            '"' => out.push_str("\\\""),
            other => out.push(other),
        }
    }
    out
}
