//! `#[derive(ParamEnum)]` procedural macro implementation.
//!
//! Generates `tonband::graph::ParamEnum` implementations for discrete
//! unit-variant parameter enums so canonical `#tag` names, aliases, index
//! bounds, and `f32` parameter conversions share a single source of truth.

use proc_macro::TokenStream;
use quote::quote;
use syn::{Data, DeriveInput, Fields, LitStr, parse_macro_input};

use crate::{
    generate::resolve_tonband_crate,
    parse::{parse_crate_path, parse_enum_labels_value},
};

/// Converts a `PascalCase` or `CamelCase` variant identifier into `snake_case`.
fn variant_to_snake_case(ident: &str) -> String {
    let chars: Vec<char> = ident.chars().collect();
    let mut out = String::with_capacity(chars.len() + 4);
    for (i, &ch) in chars.iter().enumerate() {
        if ch.is_uppercase() {
            if i > 0 {
                let prev = chars[i - 1];
                let next_is_lower = chars.get(i + 1).is_some_and(|c| c.is_lowercase());
                if prev.is_lowercase()
                    || prev.is_ascii_digit()
                    || (prev.is_uppercase() && next_is_lower)
                {
                    out.push('_');
                }
            }
            out.push(ch.to_ascii_lowercase());
        } else {
            out.push(ch);
        }
    }
    out
}

/// Expands `#[derive(ParamEnum)]` on a unit-variant enum.
pub fn derive_param_enum_impl(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    let enum_ident = &input.ident;

    let mut crate_override: Option<syn::Path> = None;
    for attr in &input.attrs {
        if !attr.path().is_ident("param_enum") {
            continue;
        }
        if let Err(err) = attr.parse_nested_meta(|meta| {
            if meta.path.is_ident("crate") {
                crate_override = Some(parse_crate_path(meta.value()?)?);
                Ok(())
            } else {
                Err(meta.error(
                    "unknown enum-level #[param_enum] attribute; expected `crate = \"...\"`",
                ))
            }
        }) {
            return err.to_compile_error().into();
        }
    }

    let krate_info = resolve_tonband_crate(crate_override.as_ref());
    let krate = &krate_info.tokens;

    let Data::Enum(data_enum) = &input.data else {
        return syn::Error::new_spanned(
            &input,
            "#[derive(ParamEnum)] can only be applied to enums",
        )
        .to_compile_error()
        .into();
    };

    if data_enum.variants.is_empty() {
        return syn::Error::new_spanned(
            &input,
            "#[derive(ParamEnum)] requires at least one variant",
        )
        .to_compile_error()
        .into();
    }

    let mut canonical_tags: Vec<String> = Vec::with_capacity(data_enum.variants.len());
    let mut alias_entries: Vec<(String, usize)> = Vec::new();
    let mut from_index_arms: Vec<proc_macro2::TokenStream> =
        Vec::with_capacity(data_enum.variants.len());
    let mut to_index_arms: Vec<proc_macro2::TokenStream> =
        Vec::with_capacity(data_enum.variants.len());

    for (idx, variant) in data_enum.variants.iter().enumerate() {
        if !matches!(variant.fields, Fields::Unit) {
            return syn::Error::new_spanned(
                variant,
                "#[derive(ParamEnum)] only supports unit variants",
            )
            .to_compile_error()
            .into();
        }

        let variant_ident = &variant.ident;
        let mut custom_tag: Option<String> = None;
        let mut variant_aliases: Vec<String> = Vec::new();

        for attr in &variant.attrs {
            if !attr.path().is_ident("param_enum") {
                continue;
            }
            if let Err(err) = attr.parse_nested_meta(|meta| {
                if meta.path.is_ident("tag") || meta.path.is_ident("label") {
                    let lit: LitStr = meta.value()?.parse()?;
                    custom_tag = Some(lit.value());
                } else if meta.path.is_ident("aliases") || meta.path.is_ident("alias") {
                    parse_enum_labels_value(meta.value()?, &mut variant_aliases)?;
                } else {
                    return Err(meta.error(
                        "unknown #[param_enum] attribute; expected `tag = \"...\"` or `aliases = [\"...\"]`",
                    ));
                }
                Ok(())
            }) {
                return err.to_compile_error().into();
            }
        }

        let tag = custom_tag.unwrap_or_else(|| variant_to_snake_case(&variant_ident.to_string()));
        canonical_tags.push(tag);
        for alias in variant_aliases {
            alias_entries.push((alias, idx));
        }

        from_index_arms.push(quote! {
            #idx => ::core::option::Option::Some(Self::#variant_ident),
        });
        to_index_arms.push(quote! {
            Self::#variant_ident => #idx,
        });
    }

    let first_variant_ident = &data_enum.variants[0].ident;
    let count = data_enum.variants.len();
    let alias_tokens: Vec<proc_macro2::TokenStream> = alias_entries
        .iter()
        .map(|(alias, idx)| quote! { (#alias, #idx) })
        .collect();

    let expanded = quote! {
        impl #krate::graph::ParamEnum for #enum_ident {
            const DEFAULT: Self = Self::#first_variant_ident;
            const COUNT: usize = #count;
            const CANONICAL_TAGS: &'static [&'static str] = &[#(#canonical_tags),*];
            const ALIASES: &'static [(&'static str, usize)] = &[#(#alias_tokens),*];

            #[inline]
            #[must_use]
            fn from_index(idx: usize) -> ::core::option::Option<Self> {
                match idx {
                    #(#from_index_arms)*
                    _ => ::core::option::Option::None,
                }
            }

            #[inline]
            #[must_use]
            fn to_index(self) -> usize {
                match self {
                    #(#to_index_arms)*
                }
            }
        }

        impl #enum_ident {
            /// Clamps and rounds a floating-point parameter value to a valid [`Self`] variant.
            #[inline]
            #[must_use]
            pub fn from_param(val: f32) -> Self {
                <Self as #krate::graph::ParamEnum>::from_param(val)
            }
        }
    };

    TokenStream::from(expanded)
}
