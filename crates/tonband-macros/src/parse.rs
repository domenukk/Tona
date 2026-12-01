//! Attribute parsers for `#[audio_node]`, `#[inputs]`, `#[outputs]`, `#[group]`,
//! `#[group_ports]`, `#[visualizer]`, and `#[parameter_grid]`.

use syn::{LitFloat, LitStr, spanned::Spanned};

use crate::ast::{
    DataTypeKind, GroupInfo, GroupPortInfo, GroupPortParamInfo, ParameterGridInfo, PortInfo,
    PortParamInfo, VisualizerInfo,
};

fn require_ident_string(path: &syn::Path, context: &str) -> syn::Result<String> {
    path.get_ident()
        .map(std::string::ToString::to_string)
        .ok_or_else(|| {
            syn::Error::new_spanned(path, format!("expected a single identifier in {context}"))
        })
}

pub fn parse_crate_path(v: syn::parse::ParseStream<'_>) -> syn::Result<syn::Path> {
    if v.peek(LitStr) {
        let lit: LitStr = v.parse()?;
        syn::parse_str::<syn::Path>(&lit.value())
            .map_err(|err| syn::Error::new(lit.span(), format!("invalid crate path: {err}")))
    } else {
        v.parse::<syn::Path>()
    }
}

pub fn parse_enum_type(v: syn::parse::ParseStream<'_>) -> syn::Result<syn::Type> {
    if v.peek(LitStr) {
        let lit: LitStr = v.parse()?;
        syn::parse_str::<syn::Type>(&lit.value())
            .map_err(|err| syn::Error::new(lit.span(), format!("invalid enum_type: {err}")))
    } else {
        v.parse::<syn::Type>()
    }
}

pub fn parse_enum_labels_value(
    v: syn::parse::ParseStream<'_>,
    out: &mut Vec<String>,
) -> syn::Result<()> {
    if v.peek(syn::token::Bracket) {
        let content;
        syn::bracketed!(content in v);
        let elems =
            content.parse_terminated(<LitStr as syn::parse::Parse>::parse, syn::Token![,])?;
        for elem in elems {
            out.push(elem.value());
        }
    } else {
        let lit: LitStr = v.parse()?;
        for part in lit.value().split(',') {
            let trimmed = part.trim();
            if !trimmed.is_empty() {
                out.push(trimmed.to_string());
            }
        }
    }
    Ok(())
}

pub fn parse_ports(attr: &syn::Attribute) -> syn::Result<Vec<PortInfo>> {
    let mut ports = Vec::new();
    attr.parse_nested_meta(|meta| {
        let port_name = require_ident_string(&meta.path, "port list")?;
        let mut types = Vec::new();
        let mut required = false;
        let mut doc = String::new();
        let mut label = String::new();
        let mut min: Option<f32> = None;
        let mut max: Option<f32> = None;
        let mut default: Option<f32> = None;
        let mut unit = String::new();
        let mut display_feedback = false;
        let mut integer = false;
        let mut enum_labels: Vec<String> = Vec::new();
        let mut enum_type: Option<syn::Type> = None;
        let mut count: Option<syn::Expr> = None;
        let mut port = true;

        meta.parse_nested_meta(|inner| {
            let ident_name = require_ident_string(&inner.path, "port definition")?;
            if let Some(dtype) = DataTypeKind::from_ident(&ident_name) {
                types.push(dtype);
            } else if ident_name == "required" {
                required = true;
            } else if ident_name == "doc" {
                let lit: LitStr = inner.value()?.parse()?;
                doc = lit.value();
            } else if ident_name == "label" {
                let lit: LitStr = inner.value()?.parse()?;
                label = lit.value();
            } else if ident_name == "min" {
                let lit: LitFloat = inner.value()?.parse()?;
                min = Some(lit.base10_parse::<f32>()?);
            } else if ident_name == "max" {
                let lit: LitFloat = inner.value()?.parse()?;
                max = Some(lit.base10_parse::<f32>()?);
            } else if ident_name == "default" {
                let lit: LitFloat = inner.value()?.parse()?;
                default = Some(lit.base10_parse::<f32>()?);
            } else if ident_name == "unit" {
                let lit: LitStr = inner.value()?.parse()?;
                unit = lit.value();
            } else if ident_name == "display_feedback" {
                display_feedback = true;
            } else if ident_name == "integer" {
                integer = true;
            } else if matches!(ident_name.as_str(), "boolean" | "bool" | "is_bool") {
                integer = true;
                if min.is_none() {
                    min = Some(0.0);
                }
                if max.is_none() {
                    max = Some(1.0);
                }
                if default.is_none() {
                    default = Some(0.0);
                }
            } else if matches!(ident_name.as_str(), "labels" | "enum_labels") {
                parse_enum_labels_value(inner.value()?, &mut enum_labels)?;
                integer = true;
            } else if ident_name == "enum_type" {
                enum_type = Some(parse_enum_type(inner.value()?)?);
                integer = true;
            } else if ident_name == "count" {
                let lit: LitStr = inner.value()?.parse()?;
                count = Some(syn::parse_str::<syn::Expr>(&lit.value()).map_err(|err| {
                    syn::Error::new(lit.span(), format!("invalid count expression: {err}"))
                })?);
            } else if ident_name == "port" {
                let lit: syn::LitBool = inner.value()?.parse()?;
                port = lit.value;
            } else {
                return Err(syn::Error::new(
                    inner.path.span(),
                    format!("Unknown attribute `{ident_name}` in port definition"),
                ));
            }
            Ok(())
        })?;

        if doc.is_empty() {
            return Err(syn::Error::new(
                meta.path.span(),
                format!(
                    "Port `{port_name}` is missing required `doc = \"...\"`. All ports must be documented."
                ),
            ));
        }
        if types.is_empty() {
            return Err(syn::Error::new(
                meta.path.span(),
                format!(
                    "Port `{port_name}` has no type. Specify at least one: Audio, Midi, Control, etc."
                ),
            ));
        }

        let has_explicit_max = max.is_some();
        let param = if min.is_some()
            || max.is_some()
            || default.is_some()
            || !enum_labels.is_empty()
            || enum_type.is_some()
        {
            if label.is_empty() {
                let mut chars = port_name.chars();
                label = match chars.next() {
                    Some(c) => c.to_uppercase().to_string() + chars.as_str(),
                    None => port_name.clone(),
                };
            }
            let default_max = if enum_labels.is_empty() {
                1.0
            } else {
                (enum_labels.len().saturating_sub(1)) as f32
            };
            Some(PortParamInfo {
                label,
                min: min.unwrap_or(0.0),
                max: max.unwrap_or(default_max),
                has_explicit_max,
                default: default.unwrap_or(0.0),
                unit,
                display_feedback,
                integer,
                enum_labels,
                enum_type,
            })
        } else {
            None
        };

        ports.push(PortInfo {
            name: port_name,
            types,
            required,
            doc,
            param,
            count,
            port,
        });
        Ok(())
    })?;
    Ok(ports)
}

pub fn parse_group(attr: &syn::Attribute) -> syn::Result<GroupInfo> {
    let mut name = String::new();
    let mut count_lit: Option<LitStr> = None;
    attr.parse_nested_meta(|meta| {
        let ident_name = require_ident_string(&meta.path, "group definition")?;
        if ident_name == "name" {
            let lit: LitStr = meta.value()?.parse()?;
            name = lit.value();
        } else if ident_name == "count" {
            let lit: LitStr = meta.value()?.parse()?;
            count_lit = Some(lit);
        } else {
            return Err(syn::Error::new(
                meta.path.span(),
                format!("Unknown attribute `{ident_name}` in group definition"),
            ));
        }
        Ok(())
    })?;
    if name.is_empty() {
        return Err(syn::Error::new_spanned(
            attr,
            "#[group(...)] requires `name = \"...\"`",
        ));
    }
    let lit = count_lit
        .ok_or_else(|| syn::Error::new_spanned(attr, "#[group(...)] requires `count = \"...\"`"))?;
    let count_expr = syn::parse_str::<syn::Expr>(&lit.value())
        .map_err(|err| syn::Error::new(lit.span(), format!("invalid group count: {err}")))?;
    Ok(GroupInfo { name, count_expr })
}

pub fn parse_visualizer(attr: &syn::Attribute) -> syn::Result<VisualizerInfo> {
    let mut decimation = 1;
    attr.parse_nested_meta(|meta| {
        let ident_name = require_ident_string(&meta.path, "visualizer definition")?;
        if ident_name == "decimation" {
            let lit: syn::LitInt = meta.value()?.parse()?;
            decimation = lit.base10_parse::<u32>()?;
        } else {
            return Err(syn::Error::new(
                meta.path.span(),
                format!("Unknown attribute `{ident_name}` in visualizer definition"),
            ));
        }
        Ok(())
    })?;
    Ok(VisualizerInfo { decimation })
}

pub fn parse_parameter_grid(attr: &syn::Attribute) -> syn::Result<ParameterGridInfo> {
    let mut field = String::new();
    let mut rows: Option<usize> = None;
    let mut cols: Option<usize> = None;
    let mut prefix = String::new();
    let mut label_template = String::new();
    let mut min = 0.0f32;
    let mut max = 1.0f32;
    let mut default = 0.0f32;
    attr.parse_nested_meta(|meta| {
        let ident_name = require_ident_string(&meta.path, "parameter_grid")?;
        if ident_name == "field" {
            let lit: LitStr = meta.value()?.parse()?;
            field = lit.value();
        } else if ident_name == "rows" {
            let lit: LitStr = meta.value()?.parse()?;
            rows = Some(lit.value().parse::<usize>().map_err(|parse_err| {
                syn::Error::new(
                    lit.span(),
                    format!("rows must be a positive integer: {parse_err}"),
                )
            })?);
        } else if ident_name == "cols" {
            let lit: LitStr = meta.value()?.parse()?;
            cols = Some(lit.value().parse::<usize>().map_err(|parse_err| {
                syn::Error::new(
                    lit.span(),
                    format!("cols must be a positive integer: {parse_err}"),
                )
            })?);
        } else if ident_name == "prefix" {
            let lit: LitStr = meta.value()?.parse()?;
            prefix = lit.value();
        } else if ident_name == "label" {
            let lit: LitStr = meta.value()?.parse()?;
            label_template = lit.value();
        } else if ident_name == "min" {
            let lit: LitFloat = meta.value()?.parse()?;
            min = lit.base10_parse::<f32>()?;
        } else if ident_name == "max" {
            let lit: LitFloat = meta.value()?.parse()?;
            max = lit.base10_parse::<f32>()?;
        } else if ident_name == "default" {
            let lit: LitFloat = meta.value()?.parse()?;
            default = lit.base10_parse::<f32>()?;
        } else {
            return Err(syn::Error::new(
                meta.path.span(),
                format!("Unknown attribute `{ident_name}` in parameter_grid"),
            ));
        }
        Ok(())
    })?;
    if field.is_empty() {
        return Err(syn::Error::new_spanned(
            attr,
            "parameter_grid requires `field = \"...\"`",
        ));
    }
    let rows = rows
        .ok_or_else(|| syn::Error::new_spanned(attr, "parameter_grid requires `rows = \"N\"`"))?;
    let cols = cols
        .ok_or_else(|| syn::Error::new_spanned(attr, "parameter_grid requires `cols = \"N\"`"))?;
    if prefix.is_empty() {
        prefix = "p".to_string();
    }
    if label_template.is_empty() {
        label_template = "{row}_{col}".to_string();
    }
    Ok(ParameterGridInfo {
        field,
        rows,
        cols,
        prefix,
        label_template,
        min,
        max,
        default,
    })
}

pub fn parse_group_ports(attr: &syn::Attribute) -> syn::Result<Vec<GroupPortInfo>> {
    let mut ports = Vec::new();
    attr.parse_nested_meta(|meta| {
        let port_name = require_ident_string(&meta.path, "group_ports")?;
        let mut port_type: Option<DataTypeKind> = None;
        let mut prefix = String::new();
        let mut doc = String::new();
        let mut label = String::new();
        let mut min: Option<f32> = None;
        let mut max: Option<f32> = None;
        let mut default: Option<f32> = None;
        let mut field = String::new();
        let mut port = true;

        meta.parse_nested_meta(|inner| {
            let ident_name = require_ident_string(&inner.path, "group port definition")?;
            if let Some(dtype) = DataTypeKind::from_ident(&ident_name) {
                port_type = Some(dtype);
            } else if ident_name == "prefix" {
                let lit: LitStr = inner.value()?.parse()?;
                prefix = lit.value();
            } else if ident_name == "doc" {
                let lit: LitStr = inner.value()?.parse()?;
                doc = lit.value();
            } else if ident_name == "label" {
                let lit: LitStr = inner.value()?.parse()?;
                label = lit.value();
            } else if ident_name == "min" {
                let lit: LitFloat = inner.value()?.parse()?;
                min = Some(lit.base10_parse::<f32>()?);
            } else if ident_name == "max" {
                let lit: LitFloat = inner.value()?.parse()?;
                max = Some(lit.base10_parse::<f32>()?);
            } else if ident_name == "default" {
                let lit: LitFloat = inner.value()?.parse()?;
                default = Some(lit.base10_parse::<f32>()?);
            } else if ident_name == "field" {
                let lit: LitStr = inner.value()?.parse()?;
                field = lit.value();
            } else if ident_name == "port" {
                let lit: syn::LitBool = inner.value()?.parse()?;
                port = lit.value;
            } else {
                return Err(syn::Error::new(
                    inner.path.span(),
                    format!("Unknown attribute `{ident_name}` in group port definition"),
                ));
            }
            Ok(())
        })?;

        if doc.is_empty() {
            return Err(syn::Error::new(
                meta.path.span(),
                format!("Group port `{port_name}` is missing required `doc = \"...\"`."),
            ));
        }
        let Some(port_type) = port_type else {
            return Err(syn::Error::new(
                meta.path.span(),
                format!("Group port `{port_name}` has no type. Use Audio, Midi, Control, etc."),
            ));
        };
        if prefix.is_empty() {
            prefix.clone_from(&port_name);
        }

        let param = if min.is_some() || max.is_some() || default.is_some() {
            if field.is_empty() {
                return Err(syn::Error::new(
                    meta.path.span(),
                    format!(
                        "Group port `{port_name}` has parameter attributes but no `field = \"\"`. \
                         Specify the Vec<f32> field name."
                    ),
                ));
            }
            if label.is_empty() {
                let mut chars = port_name.chars();
                label = match chars.next() {
                    Some(c) => c.to_uppercase().to_string() + chars.as_str(),
                    None => port_name.clone(),
                };
            }
            Some(GroupPortParamInfo {
                label,
                default: default.unwrap_or(0.0),
                min: min.unwrap_or(0.0),
                max: max.unwrap_or(1.0),
                field,
            })
        } else {
            None
        };

        if !port && param.is_none() {
            return Err(syn::Error::new(
                meta.path.span(),
                format!(
                    "Group port `{port_name}` sets `port = false` without parameter metadata (`min`/`max`/`default`/`field`)."
                ),
            ));
        }

        ports.push(GroupPortInfo {
            name: port_name,
            port_type,
            prefix,
            doc,
            param,
            port,
        });
        Ok(())
    })?;
    Ok(ports)
}
