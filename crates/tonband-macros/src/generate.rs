//! Shared identifier, crate-path resolution, and `DataType` token helpers.

use proc_macro_crate::{FoundCrate, crate_name};
use quote::{format_ident, quote};

use crate::ast::DataTypeKind;

/// Resolved `tonband` crate path tokens and compact path string (for `#[serde(crate = "...")]`).
pub struct CratePath {
    pub tokens: proc_macro2::TokenStream,
    pub serde_crate_attr: String,
}

fn path_to_compact_string(path: &syn::Path) -> String {
    let mut out = String::new();
    if path.leading_colon.is_some() {
        out.push_str("::");
    }
    for (idx, seg) in path.segments.iter().enumerate() {
        if idx > 0 {
            out.push_str("::");
        }
        out.push_str(&seg.ident.to_string());
    }
    out
}

/// Resolves the caller's dependency path to `tonband` (supporting direct `tonband`,
/// aliased `audio_engine = { package = "tonband" }`, internal `FoundCrate::Itself`, and
/// explicit `crate = ...` attribute overrides).
pub fn resolve_tonband_crate(override_path: Option<&syn::Path>) -> CratePath {
    if let Some(custom) = override_path {
        let base = path_to_compact_string(custom);
        return CratePath {
            tokens: quote! { #custom },
            serde_crate_attr: format!("{base}::serde"),
        };
    }

    let resolved_ident = match crate_name("tonband") {
        Ok(FoundCrate::Itself) => Some(format_ident!("tonband")),
        Ok(FoundCrate::Name(name)) => Some(format_ident!("{name}")),
        Err(_primary_missing) => match crate_name("audio_engine") {
            Ok(FoundCrate::Itself) => Some(format_ident!("audio_engine")),
            Ok(FoundCrate::Name(name)) => Some(format_ident!("{name}")),
            Err(_alias_missing) => None,
        },
    };

    let ident = resolved_ident.unwrap_or_else(|| format_ident!("tonband"));
    let serde_crate_attr = format!("::{ident}::serde");
    CratePath {
        tokens: quote! { ::#ident },
        serde_crate_attr,
    }
}

pub fn to_screaming_snake(s: &str) -> String {
    let mut result = String::new();
    for (i, c) in s.chars().enumerate() {
        if c.is_uppercase() && i > 0 {
            result.push('_');
        }
        result.push(c.to_ascii_uppercase());
    }
    result
}

pub fn safe_field_ident(name: &str) -> proc_macro2::Ident {
    const KEYWORDS: &[&str] = &[
        "as", "break", "const", "continue", "crate", "else", "enum", "extern", "false", "fn",
        "for", "if", "impl", "in", "let", "loop", "match", "mod", "move", "mut", "pub", "ref",
        "return", "self", "Self", "static", "struct", "super", "trait", "true", "type", "unsafe",
        "use", "where", "while", "async", "await", "dyn", "abstract", "become", "box", "do",
        "final", "macro", "override", "priv", "typeof", "unsized", "virtual", "yield", "try",
    ];
    let stripped = name.strip_prefix("r#").unwrap_or(name);
    if KEYWORDS.contains(&stripped) {
        format_ident!("r#{stripped}")
    } else {
        format_ident!("{stripped}")
    }
}

pub fn data_type_tokens(
    krate: &proc_macro2::TokenStream,
    kind: DataTypeKind,
) -> proc_macro2::TokenStream {
    match kind {
        DataTypeKind::Audio => quote! { #krate::graph::DataType::Audio },
        DataTypeKind::Midi => quote! { #krate::graph::DataType::Midi },
        DataTypeKind::Control => quote! { #krate::graph::DataType::Control },
        DataTypeKind::Any => quote! { #krate::graph::DataType::Any },
        DataTypeKind::Asset => quote! { #krate::graph::DataType::Asset },
        DataTypeKind::MemoryBuffer => quote! { #krate::graph::DataType::MemoryBuffer },
        DataTypeKind::Automation => quote! { #krate::graph::DataType::Automation },
    }
}
