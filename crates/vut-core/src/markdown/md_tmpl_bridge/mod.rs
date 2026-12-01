//! `#![no_std]` integration bridge between `vut-core::markdown` and `md-tmpl-core`.
//!
//! Parses `.tmpl.md` YAML frontmatter schemas (`name`, `description`, `types:`, `params:`,
//! `consts:`, and `| sanitize(...)` policies) and compiles/renders typed `md-tmpl` templates
//! using `md-tmpl-core`'s built-in type-checking and prompt-injection sanitization.

use alloc::{
    format,
    string::{String, ToString},
    vec::Vec,
};
use core::fmt;

pub use md_tmpl_core::{
    Context as MdTmplContext, Template as MdTmplTemplate, Value as MdTmplValue,
};
use serde::Serialize;

use super::{MdTmplHeader, MdTmplParamEntry, MdTmplTypeEntry};

/// Error returned when parsing or rendering an `md-tmpl` `.tmpl.md` document fails.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MdTmplRenderError {
    /// Human-readable diagnostic reported by `md-tmpl-core`.
    pub message: String,
}

impl MdTmplRenderError {
    fn from_template_error(err: &md_tmpl_core::TemplateError) -> Self {
        Self {
            message: err.to_string(),
        }
    }
}

impl fmt::Display for MdTmplRenderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl core::error::Error for MdTmplRenderError {}

fn matches_snake_to_pascal(decl_name: &str, alias_name: &str) -> bool {
    let decl_chars = decl_name
        .bytes()
        .filter(|&b| b != b'_')
        .map(|b| b.to_ascii_lowercase());
    let alias_chars = alias_name.bytes().map(|b| b.to_ascii_lowercase());
    decl_chars.eq(alias_chars)
}

fn is_implicit_param_alias(fm: &md_tmpl_core::Frontmatter, alias_name: &str) -> bool {
    let explicitly_referenced = fm
        .imported_type_params
        .values()
        .any(|(stem, ty_name)| stem.is_empty() && ty_name == alias_name);
    if explicitly_referenced {
        return false;
    }
    fm.declarations
        .iter()
        .any(|decl| matches_snake_to_pascal(&decl.name, alias_name))
}

fn header_from_frontmatter(fm: &md_tmpl_core::Frontmatter, rendered: bool) -> MdTmplHeader {
    let mut types: Vec<MdTmplTypeEntry> = fm
        .type_aliases
        .iter()
        .filter(|(name, _)| !is_implicit_param_alias(fm, name))
        .map(|(name, ty)| MdTmplTypeEntry {
            name: name.clone(),
            definition: format!("{ty}"),
        })
        .collect();
    types.sort_by(|a, b| a.name.cmp(&b.name));

    let params = fm
        .declarations
        .iter()
        .map(|decl| {
            let type_expr = match fm.imported_type_params.get(&decl.name) {
                Some((stem, alias)) if stem.is_empty() => alias.clone(),
                Some((stem, alias)) => format!("{stem}.{alias}"),
                None => format!("{}", decl.var_type),
            };
            MdTmplParamEntry {
                name: decl.name.clone(),
                type_expr,
                has_default: decl.default_value.is_some(),
                has_sanitize_policy: matches!(
                    fm.param_sanitize.get(&decl.name),
                    Some(md_tmpl_core::SanitizeSpec::Block { .. })
                ),
            }
        })
        .collect();

    MdTmplHeader {
        name: fm.name.clone(),
        description: fm.description.clone(),
        types,
        params,
        consts_count: fm.consts.len(),
        rendered,
    }
}

/// Parses `.tmpl.md` YAML frontmatter into a strongly typed [`MdTmplHeader`] and returns the
/// remaining template body slice.
///
/// # Errors
/// Returns [`MdTmplRenderError`] if the YAML frontmatter or type declarations are malformed.
pub fn parse_md_tmpl_header(source: &str) -> Result<(MdTmplHeader, &str), MdTmplRenderError> {
    let (fm, body) = md_tmpl_core::parse_frontmatter(source)
        .map_err(|err| MdTmplRenderError::from_template_error(&err))?;
    Ok((header_from_frontmatter(&fm, false), body))
}

/// Compiles and renders an `md-tmpl` `.tmpl.md` template using a dynamic [`MdTmplContext`],
/// returning both the typed frontmatter schema header and the rendered Markdown output.
///
/// # Errors
/// Returns [`MdTmplRenderError`] if template compilation, type checking, or rendering fails.
pub fn render_md_tmpl_with_context(
    source: &str,
    ctx: &MdTmplContext,
) -> Result<(MdTmplHeader, String), MdTmplRenderError> {
    let (fm, _) = md_tmpl_core::parse_frontmatter(source)
        .map_err(|err| MdTmplRenderError::from_template_error(&err))?;
    let template = MdTmplTemplate::from_source(source)
        .map_err(|err| MdTmplRenderError::from_template_error(&err))?;
    let rendered = template
        .render_ctx(ctx)
        .map_err(|err| MdTmplRenderError::from_template_error(&err))?;
    Ok((header_from_frontmatter(&fm, true), rendered))
}

/// Compiles and renders an `md-tmpl` `.tmpl.md` template using any `#[derive(Serialize)]` Rust
/// struct, returning both the typed frontmatter schema header and the rendered Markdown output.
///
/// # Errors
/// Returns [`MdTmplRenderError`] if serialization, compilation, type checking, or rendering fails.
pub fn render_md_tmpl_typed<T: Serialize + 'static>(
    source: &str,
    params: &T,
) -> Result<(MdTmplHeader, String), MdTmplRenderError> {
    let (fm, _) = md_tmpl_core::parse_frontmatter(source)
        .map_err(|err| MdTmplRenderError::from_template_error(&err))?;
    let template = MdTmplTemplate::from_source(source)
        .map_err(|err| MdTmplRenderError::from_template_error(&err))?;
    let rendered = template
        .render(params)
        .map_err(|err| MdTmplRenderError::from_template_error(&err))?;
    Ok((header_from_frontmatter(&fm, true), rendered))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE_TMPL: &str = r"---
name: release_brief
description: Typed release readiness summary
types:
  - Status = enum(Ready, Blocked)

params:
  - version = str
  - status = Status
  - checks = list(name = str, passed = bool)
---

# Release {{ version }}

Status: **{{ kind(status) }}**

> {% for item in checks %}

> {% if item.passed %}

- [x] {{ item.name }}

> {% else %}

- [ ] {{ item.name }}

> {% /if %}

> {% /for %}
";

    #[derive(Serialize)]
    struct CheckItem<'a> {
        name: &'a str,
        passed: bool,
    }

    #[derive(Serialize)]
    struct ReleaseParams<'a> {
        version: &'a str,
        status: &'a str,
        checks: Vec<CheckItem<'a>>,
    }

    #[test]
    fn parses_header_and_renders_typed_md_tmpl() {
        let (preview_hdr, body) = match parse_md_tmpl_header(SAMPLE_TMPL) {
            Ok(v) => v,
            Err(err) => panic!("parse_md_tmpl_header failed: {err}"),
        };
        assert_eq!(preview_hdr.name.as_deref(), Some("release_brief"));
        assert!(preview_hdr.types.iter().any(|t| t.name == "Status"));
        assert_eq!(preview_hdr.params.len(), 3);
        assert!(!preview_hdr.rendered);
        assert!(body.contains("# Release {{ version }}"));

        let params = ReleaseParams {
            version: "v0.2.0",
            status: "Ready",
            checks: alloc::vec![
                CheckItem {
                    name: "Zero warnings",
                    passed: true,
                },
                CheckItem {
                    name: "SSIM golden gate",
                    passed: true,
                },
            ],
        };
        let (hdr, rendered) = match render_md_tmpl_typed(SAMPLE_TMPL, &params) {
            Ok(v) => v,
            Err(err) => panic!("render_md_tmpl_typed failed: {err}"),
        };
        assert!(hdr.rendered);
        assert!(rendered.contains("# Release v0.2.0"));
        assert!(rendered.contains("Status: **Ready**"));
        assert!(rendered.contains("- [x] Zero warnings"));
    }

    #[test]
    fn renders_with_context_and_rejects_type_mismatch() {
        let mut ctx = MdTmplContext::new();
        ctx.set("version", "v0.2.0");
        ctx.set("status", "InvalidVariant");
        ctx.set("checks", Vec::<MdTmplValue>::new());
        let err = render_md_tmpl_with_context(SAMPLE_TMPL, &ctx);
        assert!(err.is_err());
    }
}
