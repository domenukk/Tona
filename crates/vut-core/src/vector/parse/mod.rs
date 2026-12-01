//! `#![no_std]` W3C SVG 1.1/2 parser and serializer backed by [`roxmltree`], [`svgtypes`], and [`kurbo`].

pub(super) mod serialize;
pub(super) mod smil;

use alloc::{
    boxed::Box,
    collections::BTreeMap,
    format,
    string::{String, ToString},
    vec::Vec,
};
use core::str::FromStr as _;

use roxmltree::{Document, Node};
use svgtypes::{
    Color as SvgColor, FuncIRI, Length, LengthListParser, LengthUnit, Paint, PaintFallback,
    PointsParser, TransformListParser, TransformListToken, ViewBox as SvgViewBox,
};

use super::{
    Affine2d, DEFAULT_MITER_LIMIT, GradientSpread, GradientStop, GradientUnits,
    LinearGradientPaint, MAX_SVG_INPUT_BYTES, RadialGradientPaint, StrokeTrim, SvgError,
    VectorColor, VectorDocument, VectorFillRule, VectorGroup, VectorLineCap, VectorLineJoin,
    VectorNode, VectorPaint, VectorPath, VectorPlayback, VectorShape, VectorStroke, VectorTrack,
    ViewBox,
};
use crate::color::RgbaColor;

/// Hard element-nesting limit guarding untrusted SVG documents and `<use>` cycles.
const MAX_TREE_DEPTH: usize = 48;
/// Hard drawable/container node budget per document.
const MAX_DOCUMENT_NODES: usize = 16_384;
/// Default CSS root font size (`px`) for `em`/`rem` length resolution.
const DEFAULT_EM_PX: f32 = 16.0;
/// CSS absolute unit conversions (`pt`, `pc`, `mm`, `cm`, `in`) to `96 DPI` logical pixels.
const PX_PER_INCH: f32 = 96.0;

pub(crate) struct ParsedSmilTimeline {
    pub(crate) tracks: Vec<VectorTrack>,
    pub(crate) duration_secs: f32,
    pub(crate) playback: VectorPlayback,
}

#[derive(Clone)]
struct InheritedStyle {
    fill: VectorPaint,
    fill_opacity: f32,
    fill_rule: VectorFillRule,
    stroke: VectorPaint,
    stroke_width: f32,
    stroke_opacity: f32,
    stroke_cap: VectorLineCap,
    stroke_join: VectorLineJoin,
    stroke_miter: f32,
    dash_array: Vec<f32>,
    dash_offset: f32,
    explicit_color: Option<RgbaColor>,
    visible: bool,
}

impl Default for InheritedStyle {
    fn default() -> Self {
        Self {
            fill: VectorPaint::solid(RgbaColor::BLACK),
            fill_opacity: 1.0,
            fill_rule: VectorFillRule::NonZero,
            stroke: VectorPaint::None,
            stroke_width: 1.0,
            stroke_opacity: 1.0,
            stroke_cap: VectorLineCap::Butt,
            stroke_join: VectorLineJoin::Miter,
            stroke_miter: DEFAULT_MITER_LIMIT,
            dash_array: Vec::new(),
            dash_offset: 0.0,
            explicit_color: None,
            visible: true,
        }
    }
}

struct ParseCtx<'a, 'input> {
    view_box: ViewBox,
    paints: BTreeMap<&'a str, VectorPaint>,
    clips: BTreeMap<&'a str, (VectorPath, VectorFillRule)>,
    defs_by_id: BTreeMap<&'a str, Node<'a, 'input>>,
    css_rules: BTreeMap<String, Vec<(String, String)>>,
    tracks: Vec<VectorTrack>,
    has_indefinite: bool,
    max_end_secs: f32,
    auto_id_seq: u32,
    node_count: usize,
}

pub(crate) fn parse_svg_document(
    svg: &str,
) -> Result<(VectorDocument, ParsedSmilTimeline), SvgError> {
    if svg.len() > MAX_SVG_INPUT_BYTES {
        return Err(SvgError::InputTooLarge {
            len: svg.len(),
            max: MAX_SVG_INPUT_BYTES,
        });
    }
    let trimmed = svg.trim();
    if trimmed.is_empty() {
        return Err(SvgError::EmptyInput);
    }
    let xml = Document::parse(trimmed).map_err(|e| SvgError::InvalidXml(e.to_string()))?;
    let root = xml.root_element();
    if !root.tag_name().name().eq_ignore_ascii_case("svg") {
        return Err(SvgError::MissingSvgRoot);
    }

    let width_attr = root.attribute("width").and_then(|v| parse_length(v, 24.0));
    let height_attr = root.attribute("height").and_then(|v| parse_length(v, 24.0));
    let view_box = if let Some(vb_raw) = root.attribute("viewBox") {
        let Ok(parsed) = SvgViewBox::from_str(vb_raw) else {
            return Err(SvgError::InvalidViewBox);
        };
        #[expect(
            clippy::cast_possible_truncation,
            reason = "SVG viewBox coordinates fit cleanly in f32"
        )]
        ViewBox::new(
            parsed.x as f32,
            parsed.y as f32,
            parsed.w as f32,
            parsed.h as f32,
        )
        .ok_or(SvgError::InvalidViewBox)?
    } else {
        let w = width_attr.filter(|v| *v > 0.0).unwrap_or(24.0);
        let h = height_attr.filter(|v| *v > 0.0).unwrap_or(24.0);
        ViewBox::new(0.0, 0.0, w, h).ok_or(SvgError::InvalidViewBox)?
    };

    let mut ctx = ParseCtx {
        view_box,
        paints: BTreeMap::new(),
        clips: BTreeMap::new(),
        defs_by_id: BTreeMap::new(),
        css_rules: BTreeMap::new(),
        tracks: Vec::new(),
        has_indefinite: false,
        max_end_secs: 0.0,
        auto_id_seq: 0,
        node_count: 0,
    };

    collect_defs_and_styles(root, &mut ctx, 0);
    resolve_gradients_and_clips(root, &mut ctx, 0);

    let mut title = None;
    let mut description = None;
    for child in root.children().filter(Node::is_element) {
        match child.tag_name().name() {
            "title" if title.is_none() => {
                let text = collect_text(child);
                if !text.is_empty() {
                    title = Some(text);
                }
            }
            "desc" if description.is_none() => {
                let text = collect_text(child);
                if !text.is_empty() {
                    description = Some(text);
                }
            }
            _ => {}
        }
    }

    let root_style = apply_node_style(root, &InheritedStyle::default(), &ctx).inherited;
    let mut nodes = Vec::new();
    for child in root.children().filter(Node::is_element) {
        parse_element(child, &root_style, &mut ctx, &mut nodes, 1)?;
    }

    let playback = if ctx.has_indefinite {
        VectorPlayback::Loop
    } else {
        VectorPlayback::Once
    };
    let duration_secs = if ctx.max_end_secs > 0.0 {
        ctx.max_end_secs
    } else {
        0.3
    };
    let doc = VectorDocument {
        view_box,
        width: width_attr.filter(|v| *v > 0.0),
        height: height_attr.filter(|v| *v > 0.0),
        title,
        description,
        nodes,
    };
    let smil_tl = ParsedSmilTimeline {
        tracks: ctx.tracks,
        duration_secs,
        playback,
    };
    Ok((doc, smil_tl))
}

fn collect_text(node: Node<'_, '_>) -> String {
    let mut s = String::new();
    for child in node.children() {
        if let Some(t) = child.text() {
            s.push_str(t);
        }
    }
    s.trim().to_string()
}

fn collect_defs_and_styles<'a, 'input>(
    node: Node<'a, 'input>,
    ctx: &mut ParseCtx<'a, 'input>,
    depth: usize,
) {
    if depth > MAX_TREE_DEPTH {
        return;
    }
    if let Some(id) = node
        .attribute("id")
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        ctx.defs_by_id.insert(id, node);
    }
    if node.tag_name().name() == "style" {
        parse_stylesheet(&collect_text(node), &mut ctx.css_rules);
    }
    for child in node.children().filter(Node::is_element) {
        collect_defs_and_styles(child, ctx, depth + 1);
    }
}

fn parse_stylesheet(css: &str, out: &mut BTreeMap<String, Vec<(String, String)>>) {
    for block in css.split('}') {
        let Some((selectors, body)) = block.split_once('{') else {
            continue;
        };
        let decls = parse_inline_style(body);
        if decls.is_empty() {
            continue;
        }
        for sel in selectors.split(',') {
            let key = sel.trim();
            if !key.is_empty() && key.len() <= 64 {
                out.entry(key.to_string())
                    .or_default()
                    .extend(decls.iter().cloned());
            }
        }
    }
}

fn parse_inline_style(raw: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for part in raw.split(';') {
        let Some((k, v)) = part.split_once(':') else {
            continue;
        };
        let key = k.trim().to_ascii_lowercase();
        let val = v.trim().trim_end_matches("!important").trim();
        if !key.is_empty() && !val.is_empty() {
            out.push((key, val.to_string()));
        }
    }
    out
}

fn resolve_gradients_and_clips<'a, 'input>(
    node: Node<'a, 'input>,
    ctx: &mut ParseCtx<'a, 'input>,
    depth: usize,
) {
    if depth > MAX_TREE_DEPTH {
        return;
    }
    match node.tag_name().name() {
        "linearGradient" => {
            if let Some(id) = node
                .attribute("id")
                .map(str::trim)
                .filter(|s| !s.is_empty())
                && let Some(g) = parse_linear_gradient(node, ctx, 0)
            {
                ctx.paints
                    .insert(id, VectorPaint::LinearGradient(Box::new(g)));
            }
        }
        "radialGradient" => {
            if let Some(id) = node
                .attribute("id")
                .map(str::trim)
                .filter(|s| !s.is_empty())
                && let Some(g) = parse_radial_gradient(node, ctx, 0)
            {
                ctx.paints
                    .insert(id, VectorPaint::RadialGradient(Box::new(g)));
            }
        }
        "clipPath" => {
            if let Some(id) = node
                .attribute("id")
                .map(str::trim)
                .filter(|s| !s.is_empty())
                && let Some(clip) = parse_clip_path(node, ctx.view_box)
            {
                ctx.clips.insert(id, clip);
            }
        }
        _ => {}
    }
    for child in node.children().filter(Node::is_element) {
        resolve_gradients_and_clips(child, ctx, depth + 1);
    }
}

fn href_target<'a>(node: Node<'a, '_>) -> Option<&'a str> {
    node.attribute("href")
        .or_else(|| node.attribute(("http://www.w3.org/1999/xlink", "href")))
        .map(str::trim)
        .and_then(|s| s.strip_prefix('#'))
        .filter(|s| !s.is_empty())
}

fn parse_gradient_stops(
    node: Node<'_, '_>,
    ctx: &ParseCtx<'_, '_>,
    depth: usize,
) -> Vec<GradientStop> {
    let mut stops = Vec::new();
    for child in node.children().filter(Node::is_element) {
        if child.tag_name().name() != "stop" {
            continue;
        }
        let inline = child
            .attribute("style")
            .map_or_else(Vec::new, parse_inline_style);
        let lookup = |name: &str| -> Option<String> {
            inline
                .iter()
                .rev()
                .find(|(k, _)| k == name)
                .map(|(_, v)| v.clone())
                .or_else(|| child.attribute(name).map(ToString::to_string))
        };
        let offset = child
            .attribute("offset")
            .and_then(parse_unit_or_percent)
            .unwrap_or(0.0)
            .clamp(0.0, 1.0);
        let alpha = lookup("stop-opacity")
            .and_then(|s| parse_unit_or_percent(&s))
            .unwrap_or(1.0)
            .clamp(0.0, 1.0);
        let base = lookup("stop-color")
            .and_then(|s| parse_vector_color(&s, None))
            .unwrap_or(VectorColor::Rgba(RgbaColor::BLACK));
        let color = match base {
            VectorColor::Rgba(c) => {
                VectorColor::Rgba(RgbaColor::new(c.r, c.g, c.b, (c.a * alpha).clamp(0.0, 1.0)))
            }
            VectorColor::CurrentColor { alpha: a0 } => VectorColor::CurrentColor {
                alpha: (a0 * alpha).clamp(0.0, 1.0),
            },
        };
        stops.push(GradientStop { offset, color });
    }
    if stops.is_empty()
        && depth < 6
        && let Some(ref_id) = href_target(node)
        && let Some(&target) = ctx.defs_by_id.get(ref_id)
    {
        return parse_gradient_stops(target, ctx, depth + 1);
    }
    stops
}

fn parse_gradient_units(raw: Option<&str>) -> GradientUnits {
    match raw.map(str::trim) {
        Some("userSpaceOnUse") => GradientUnits::UserSpaceOnUse,
        _ => GradientUnits::ObjectBoundingBox,
    }
}

fn parse_spread(raw: Option<&str>) -> GradientSpread {
    match raw.map(str::trim) {
        Some("reflect") => GradientSpread::Reflect,
        Some("repeat") => GradientSpread::Repeat,
        _ => GradientSpread::Pad,
    }
}

fn parse_grad_coord(raw: Option<&str>, default: f32, span: f32, units: GradientUnits) -> f32 {
    let Some(s) = raw else {
        return default;
    };
    match units {
        GradientUnits::ObjectBoundingBox => parse_unit_or_percent(s).unwrap_or(default),
        GradientUnits::UserSpaceOnUse => parse_length(s, span).unwrap_or(default),
    }
}

fn parse_linear_gradient(
    node: Node<'_, '_>,
    ctx: &ParseCtx<'_, '_>,
    depth: usize,
) -> Option<LinearGradientPaint> {
    let stops = parse_gradient_stops(node, ctx, depth);
    if stops.is_empty() {
        return None;
    }
    let units = parse_gradient_units(node.attribute("gradientUnits"));
    let (def_x1, def_y1, def_x2, def_y2) = match units {
        GradientUnits::ObjectBoundingBox => (0.0, 0.0, 1.0, 0.0),
        GradientUnits::UserSpaceOnUse => (
            ctx.view_box.min_x,
            ctx.view_box.min_y,
            ctx.view_box.min_x + ctx.view_box.width,
            ctx.view_box.min_y,
        ),
    };
    Some(LinearGradientPaint {
        x1: parse_grad_coord(node.attribute("x1"), def_x1, ctx.view_box.width, units),
        y1: parse_grad_coord(node.attribute("y1"), def_y1, ctx.view_box.height, units),
        x2: parse_grad_coord(node.attribute("x2"), def_x2, ctx.view_box.width, units),
        y2: parse_grad_coord(node.attribute("y2"), def_y2, ctx.view_box.height, units),
        units,
        spread: parse_spread(node.attribute("spreadMethod")),
        transform: node
            .attribute("gradientTransform")
            .map_or(Affine2d::IDENTITY, parse_transform),
        stops,
    })
}

fn parse_radial_gradient(
    node: Node<'_, '_>,
    ctx: &ParseCtx<'_, '_>,
    depth: usize,
) -> Option<RadialGradientPaint> {
    let stops = parse_gradient_stops(node, ctx, depth);
    if stops.is_empty() {
        return None;
    }
    let units = parse_gradient_units(node.attribute("gradientUnits"));
    let (def_cx, def_cy, def_r) = match units {
        GradientUnits::ObjectBoundingBox => (0.5, 0.5, 0.5),
        GradientUnits::UserSpaceOnUse => (
            ctx.view_box.min_x + ctx.view_box.width * 0.5,
            ctx.view_box.min_y + ctx.view_box.height * 0.5,
            ctx.view_box.width.min(ctx.view_box.height) * 0.5,
        ),
    };
    let cx = parse_grad_coord(node.attribute("cx"), def_cx, ctx.view_box.width, units);
    let cy = parse_grad_coord(node.attribute("cy"), def_cy, ctx.view_box.height, units);
    let r = parse_grad_coord(node.attribute("r"), def_r, ctx.view_box.width, units).max(1.0e-4);
    let fx = parse_grad_coord(node.attribute("fx"), cx, ctx.view_box.width, units);
    let fy = parse_grad_coord(node.attribute("fy"), cy, ctx.view_box.height, units);
    Some(RadialGradientPaint {
        cx,
        cy,
        r,
        fx,
        fy,
        units,
        spread: parse_spread(node.attribute("spreadMethod")),
        transform: node
            .attribute("gradientTransform")
            .map_or(Affine2d::IDENTITY, parse_transform),
        stops,
    })
}

fn parse_clip_path(node: Node<'_, '_>, vb: ViewBox) -> Option<(VectorPath, VectorFillRule)> {
    let mut combined = kurbo::BezPath::new();
    let mut rule = VectorFillRule::NonZero;
    for child in node.children().filter(Node::is_element) {
        if let Some(r) = child
            .attribute("clip-rule")
            .or_else(|| child.attribute("fill-rule"))
            && r.trim() == "evenodd"
        {
            rule = VectorFillRule::EvenOdd;
        }
        let clip_geom = match parse_shape_geometry(child, vb) {
            Ok(geom) => geom,
            Err(_malformed_clip_shape) => continue,
        };
        if let Some(path) = clip_geom {
            let mut bez = path.to_bez_path();
            if let Some(tf) = child.attribute("transform") {
                bez.apply_affine(parse_transform(tf).to_kurbo());
            }
            for &el in bez.elements() {
                combined.push(el);
            }
        }
    }
    if combined.is_empty() {
        None
    } else {
        Some((VectorPath::from_bez_path(&combined), rule))
    }
}

fn parse_element<'a, 'input>(
    node: Node<'a, 'input>,
    parent_style: &InheritedStyle,
    ctx: &mut ParseCtx<'a, 'input>,
    out: &mut Vec<VectorNode>,
    depth: usize,
) -> Result<(), SvgError> {
    if depth > MAX_TREE_DEPTH {
        return Err(SvgError::NestingTooDeep);
    }
    if ctx.node_count >= MAX_DOCUMENT_NODES {
        return Ok(());
    }
    let tag = node.tag_name().name();
    match tag {
        "defs" | "style" | "title" | "desc" | "metadata" | "linearGradient" | "radialGradient"
        | "pattern" | "clipPath" | "mask" | "filter" | "symbol" | "animate"
        | "animateTransform" | "animateMotion" | "set" => return Ok(()),
        _ => {}
    }

    let ResolvedNodeStyle {
        inherited: style,
        opacity: elem_opacity,
        display_none,
        clip_ref,
    } = apply_node_style(node, parent_style, ctx);
    if display_none {
        return Ok(());
    }
    let tf = node
        .attribute("transform")
        .map_or(Affine2d::IDENTITY, parse_transform);

    if tag == "g" || tag == "a" || tag == "svg" {
        ctx.node_count += 1;
        let id = resolve_or_mint_id(node, ctx);
        smil::extract_smil_children(node, id.as_deref(), ctx, None);
        let mut group_tf = tf;
        if tag == "svg" {
            let x = node
                .attribute("x")
                .and_then(|v| parse_length(v, ctx.view_box.width))
                .unwrap_or(0.0);
            let y = node
                .attribute("y")
                .and_then(|v| parse_length(v, ctx.view_box.height))
                .unwrap_or(0.0);
            if x != 0.0 || y != 0.0 {
                group_tf = group_tf.pre_concat(Affine2d::translate(x, y));
            }
        }
        let (clip_path, clip_rule) = clip_ref
            .as_deref()
            .and_then(|cid| ctx.clips.get(cid).cloned())
            .map_or((None, VectorFillRule::NonZero), |(p, r)| (Some(p), r));
        let mut children = Vec::new();
        for child in node.children().filter(Node::is_element) {
            parse_element(child, &style, ctx, &mut children, depth + 1)?;
        }
        if !children.is_empty() || id.is_some() {
            out.push(VectorNode::Group(VectorGroup {
                id,
                transform: group_tf,
                opacity: elem_opacity,
                clip_path,
                clip_rule,
                children,
            }));
        }
        return Ok(());
    }

    if tag == "use" {
        if let Some(ref_id) = href_target(node)
            && let Some(&target) = ctx.defs_by_id.get(ref_id)
        {
            ctx.node_count += 1;
            let x = node
                .attribute("x")
                .and_then(|v| parse_length(v, ctx.view_box.width))
                .unwrap_or(0.0);
            let y = node
                .attribute("y")
                .and_then(|v| parse_length(v, ctx.view_box.height))
                .unwrap_or(0.0);
            let use_tf = tf.pre_concat(Affine2d::translate(x, y));
            let id = resolve_or_mint_id(node, ctx);
            smil::extract_smil_children(node, id.as_deref(), ctx, None);
            let mut children = Vec::new();
            if target.tag_name().name() == "symbol" {
                for sym_child in target.children().filter(Node::is_element) {
                    parse_element(sym_child, &style, ctx, &mut children, depth + 1)?;
                }
            } else {
                parse_element(target, &style, ctx, &mut children, depth + 1)?;
            }
            if !children.is_empty() {
                out.push(VectorNode::Group(VectorGroup {
                    id,
                    transform: use_tf,
                    opacity: elem_opacity,
                    clip_path: None,
                    clip_rule: VectorFillRule::NonZero,
                    children,
                }));
            }
        }
        return Ok(());
    }

    if !style.visible {
        return Ok(());
    }

    if let Some(path) = parse_shape_geometry(node, ctx.view_box)? {
        ctx.node_count += 1;
        let id = resolve_or_mint_id(node, ctx);
        smil::extract_smil_children(node, id.as_deref(), ctx, Some(&path));
        let stroke = if !matches!(style.stroke, VectorPaint::None) && style.stroke_width > 0.0 {
            Some(VectorStroke {
                paint: style.stroke,
                width: style.stroke_width,
                cap: style.stroke_cap,
                join: style.stroke_join,
                miter_limit: style.stroke_miter.max(1.0),
                dash_array: style.dash_array,
                dash_offset: style.dash_offset,
                opacity: style.stroke_opacity,
            })
        } else {
            None
        };
        let shape = VectorShape {
            id,
            path,
            fill: style.fill,
            fill_rule: style.fill_rule,
            fill_opacity: style.fill_opacity,
            stroke,
            trim: StrokeTrim::FULL,
            transform: tf,
            opacity: elem_opacity,
        };
        if let Some((clip_path, clip_rule)) = clip_ref
            .as_deref()
            .and_then(|cid| ctx.clips.get(cid).cloned())
        {
            out.push(VectorNode::Group(VectorGroup {
                id: None,
                transform: Affine2d::IDENTITY,
                opacity: 1.0,
                clip_path: Some(clip_path),
                clip_rule,
                children: alloc::vec![VectorNode::Shape(Box::new(shape))],
            }));
        } else {
            out.push(VectorNode::Shape(Box::new(shape)));
        }
    }
    Ok(())
}

fn resolve_or_mint_id(node: Node<'_, '_>, ctx: &mut ParseCtx<'_, '_>) -> Option<String> {
    if let Some(id) = node
        .attribute("id")
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return Some(id.to_string());
    }
    let has_smil = node
        .children()
        .filter(Node::is_element)
        .any(|c| matches!(c.tag_name().name(), "animate" | "animateTransform" | "set"));
    if has_smil {
        let idx = ctx.auto_id_seq;
        ctx.auto_id_seq = ctx.auto_id_seq.wrapping_add(1);
        Some(format!("__vut_smil_{idx}"))
    } else {
        None
    }
}

fn parse_shape_geometry(node: Node<'_, '_>, vb: ViewBox) -> Result<Option<VectorPath>, SvgError> {
    let diag = libm::hypotf(vb.width, vb.height) * core::f32::consts::FRAC_1_SQRT_2;
    let geom = match node.tag_name().name() {
        "path" => {
            let d = node.attribute("d").unwrap_or("");
            VectorPath::from_svg_d(d)?
        }
        "rect" => {
            let x = node
                .attribute("x")
                .and_then(|v| parse_length(v, vb.width))
                .unwrap_or(0.0);
            let y = node
                .attribute("y")
                .and_then(|v| parse_length(v, vb.height))
                .unwrap_or(0.0);
            let w = node
                .attribute("width")
                .and_then(|v| parse_length(v, vb.width))
                .unwrap_or(0.0);
            let h = node
                .attribute("height")
                .and_then(|v| parse_length(v, vb.height))
                .unwrap_or(0.0);
            let rx_opt = node.attribute("rx").and_then(|v| parse_length(v, vb.width));
            let ry_opt = node
                .attribute("ry")
                .and_then(|v| parse_length(v, vb.height));
            let (rx, ry) = match (rx_opt, ry_opt) {
                (Some(rx), Some(ry)) => (rx.max(0.0), ry.max(0.0)),
                (Some(rx), None) => (rx.max(0.0), rx.max(0.0)),
                (None, Some(ry)) => (ry.max(0.0), ry.max(0.0)),
                (None, None) => (0.0, 0.0),
            };
            VectorPath::rect(x, y, w, h, rx, ry)
        }
        "circle" => {
            let cx = node
                .attribute("cx")
                .and_then(|v| parse_length(v, vb.width))
                .unwrap_or(0.0);
            let cy = node
                .attribute("cy")
                .and_then(|v| parse_length(v, vb.height))
                .unwrap_or(0.0);
            let r = node
                .attribute("r")
                .and_then(|v| parse_length(v, diag))
                .unwrap_or(0.0);
            VectorPath::circle(cx, cy, r)
        }
        "ellipse" => {
            let cx = node
                .attribute("cx")
                .and_then(|v| parse_length(v, vb.width))
                .unwrap_or(0.0);
            let cy = node
                .attribute("cy")
                .and_then(|v| parse_length(v, vb.height))
                .unwrap_or(0.0);
            let rx = node
                .attribute("rx")
                .and_then(|v| parse_length(v, vb.width))
                .unwrap_or(0.0);
            let ry = node
                .attribute("ry")
                .and_then(|v| parse_length(v, vb.height))
                .unwrap_or(0.0);
            VectorPath::ellipse(cx, cy, rx, ry)
        }
        "line" => {
            let x1 = node
                .attribute("x1")
                .and_then(|v| parse_length(v, vb.width))
                .unwrap_or(0.0);
            let y1 = node
                .attribute("y1")
                .and_then(|v| parse_length(v, vb.height))
                .unwrap_or(0.0);
            let x2 = node
                .attribute("x2")
                .and_then(|v| parse_length(v, vb.width))
                .unwrap_or(0.0);
            let y2 = node
                .attribute("y2")
                .and_then(|v| parse_length(v, vb.height))
                .unwrap_or(0.0);
            VectorPath::line(x1, y1, x2, y2)
        }
        "polyline" | "polygon" => {
            let raw = node.attribute("points").unwrap_or("");
            #[expect(
                clippy::cast_possible_truncation,
                reason = "SVG polygon vertices fit cleanly in f32"
            )]
            let pts: Vec<[f32; 2]> = PointsParser::from(raw)
                .filter(|(x, y)| x.is_finite() && y.is_finite())
                .map(|(x, y)| [x as f32, y as f32])
                .collect();
            VectorPath::polyline(&pts, node.tag_name().name() == "polygon")
        }
        _ => return Ok(None),
    };
    if geom.is_empty() {
        Ok(None)
    } else {
        Ok(Some(geom))
    }
}

struct ResolvedNodeStyle {
    inherited: InheritedStyle,
    opacity: f32,
    display_none: bool,
    clip_ref: Option<String>,
}

fn apply_node_style(
    node: Node<'_, '_>,
    parent: &InheritedStyle,
    ctx: &ParseCtx<'_, '_>,
) -> ResolvedNodeStyle {
    let mut resolved = ResolvedNodeStyle {
        inherited: parent.clone(),
        opacity: 1.0,
        display_none: false,
        clip_ref: None,
    };
    let diag =
        libm::hypotf(ctx.view_box.width, ctx.view_box.height) * core::f32::consts::FRAC_1_SQRT_2;

    // 1. Tag CSS rules -> 2. Presentation attributes -> 3. Class CSS -> 4. ID CSS -> 5. Inline style.
    if let Some(decls) = ctx.css_rules.get(node.tag_name().name()) {
        for (k, v) in decls {
            resolved.apply_prop(k, v, ctx, diag);
        }
    }
    for attr in node.attributes() {
        if attr.name() == "style" {
            continue;
        }
        resolved.apply_prop(attr.name(), attr.value(), ctx, diag);
    }
    if let Some(classes) = node.attribute("class") {
        for cls in classes.split_whitespace() {
            let mut key = String::with_capacity(cls.len() + 1);
            key.push('.');
            key.push_str(cls);
            if let Some(decls) = ctx.css_rules.get(&key) {
                for (k, v) in decls {
                    resolved.apply_prop(k, v, ctx, diag);
                }
            }
        }
    }
    if let Some(id) = node
        .attribute("id")
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let mut key = String::with_capacity(id.len() + 1);
        key.push('#');
        key.push_str(id);
        if let Some(decls) = ctx.css_rules.get(&key) {
            for (k, v) in decls {
                resolved.apply_prop(k, v, ctx, diag);
            }
        }
    }
    if let Some(inline) = node.attribute("style") {
        for (k, v) in parse_inline_style(inline) {
            resolved.apply_prop(&k, &v, ctx, diag);
        }
    }
    resolved
}

impl ResolvedNodeStyle {
    fn apply_prop(&mut self, key: &str, val: &str, ctx: &ParseCtx<'_, '_>, diag: f32) {
        let v = val.trim();
        if v.is_empty() || v == "inherit" {
            return;
        }
        let style = &mut self.inherited;
        match key {
            "color" => {
                if let Some(VectorColor::Rgba(c)) = parse_vector_color(v, None) {
                    style.explicit_color = Some(c);
                } else if v.eq_ignore_ascii_case("currentcolor") {
                    style.explicit_color = None;
                }
            }
            "fill" => {
                if let Some(p) = parse_paint(v, &ctx.paints, style.explicit_color) {
                    style.fill = p;
                }
            }
            "fill-opacity" => {
                if let Some(a) = parse_unit_or_percent(v) {
                    style.fill_opacity = a.clamp(0.0, 1.0);
                }
            }
            "fill-rule" => {
                style.fill_rule = if v == "evenodd" {
                    VectorFillRule::EvenOdd
                } else {
                    VectorFillRule::NonZero
                };
            }
            "stroke" => {
                if let Some(p) = parse_paint(v, &ctx.paints, style.explicit_color) {
                    style.stroke = p;
                }
            }
            "stroke-width" => {
                if let Some(w) = parse_length(v, diag) {
                    style.stroke_width = w.max(0.0);
                }
            }
            "stroke-opacity" => {
                if let Some(a) = parse_unit_or_percent(v) {
                    style.stroke_opacity = a.clamp(0.0, 1.0);
                }
            }
            "stroke-linecap" => {
                style.stroke_cap = match v {
                    "round" => VectorLineCap::Round,
                    "square" => VectorLineCap::Square,
                    _ => VectorLineCap::Butt,
                };
            }
            "stroke-linejoin" => {
                style.stroke_join = match v {
                    "round" => VectorLineJoin::Round,
                    "bevel" => VectorLineJoin::Bevel,
                    _ => VectorLineJoin::Miter,
                };
            }
            "stroke-miterlimit" => {
                if let Some(ml) = smil::parse_finite_f32(v) {
                    style.stroke_miter = ml.max(1.0);
                }
            }
            "stroke-dasharray" => {
                if v == "none" {
                    style.dash_array.clear();
                } else {
                    let arr: Vec<f32> = LengthListParser::from(v)
                        .filter_map(Result::ok)
                        .map(|l| length_to_px(l, diag).max(0.0))
                        .collect();
                    if arr.iter().any(|&d| d > 0.0) {
                        style.dash_array = arr;
                    } else {
                        style.dash_array.clear();
                    }
                }
            }
            "stroke-dashoffset" => {
                if let Some(off) = parse_length(v, diag) {
                    style.dash_offset = off;
                }
            }
            "opacity" => {
                if let Some(a) = parse_unit_or_percent(v) {
                    self.opacity = a.clamp(0.0, 1.0);
                }
            }
            "display" => {
                self.display_none = v == "none";
            }
            "visibility" => {
                style.visible = v != "hidden" && v != "collapse";
            }
            "clip-path" => {
                if v == "none" {
                    self.clip_ref = None;
                } else if let Some(id) = parse_func_iri(v) {
                    self.clip_ref = Some(id.to_string());
                }
            }
            _ => {}
        }
    }
}

fn parse_func_iri(raw: &str) -> Option<&str> {
    let Ok(FuncIRI(id)) = FuncIRI::from_str(raw) else {
        return None;
    };
    Some(id)
}

fn svg_color_to_rgba(c: SvgColor) -> RgbaColor {
    RgbaColor::new(
        f32::from(c.red) / 255.0,
        f32::from(c.green) / 255.0,
        f32::from(c.blue) / 255.0,
        f32::from(c.alpha) / 255.0,
    )
}

pub(super) fn parse_vector_color(
    raw: &str,
    explicit_color: Option<RgbaColor>,
) -> Option<VectorColor> {
    let t = raw.trim();
    if t.eq_ignore_ascii_case("currentcolor") {
        return Some(
            explicit_color.map_or(VectorColor::CurrentColor { alpha: 1.0 }, VectorColor::Rgba),
        );
    }
    if t.eq_ignore_ascii_case("transparent") {
        return Some(VectorColor::Rgba(RgbaColor::TRANSPARENT));
    }
    let Ok(c) = SvgColor::from_str(t) else {
        return None;
    };
    Some(VectorColor::Rgba(svg_color_to_rgba(c)))
}

fn parse_paint(
    raw: &str,
    paints: &BTreeMap<&str, VectorPaint>,
    explicit_color: Option<RgbaColor>,
) -> Option<VectorPaint> {
    let t = raw.trim();
    if t.eq_ignore_ascii_case("currentcolor") {
        return Some(VectorPaint::Color(explicit_color.map_or(
            VectorColor::CurrentColor { alpha: 1.0 },
            VectorColor::Rgba,
        )));
    }
    if t.eq_ignore_ascii_case("transparent") {
        return Some(VectorPaint::None);
    }
    let Ok(parsed_paint) = Paint::from_str(t) else {
        return None;
    };
    match parsed_paint {
        Paint::None => Some(VectorPaint::None),
        Paint::Inherit => None,
        Paint::CurrentColor | Paint::ContextFill | Paint::ContextStroke => Some(
            VectorPaint::Color(
                explicit_color.map_or(VectorColor::CurrentColor { alpha: 1.0 }, VectorColor::Rgba),
            ),
        ),
        Paint::Color(c) => Some(VectorPaint::solid(svg_color_to_rgba(c))),
        Paint::FuncIRI(id, fallback) => {
            if let Some(p) = paints.get(id) {
                return Some(p.clone());
            }
            match fallback {
                Some(PaintFallback::None) | None => Some(VectorPaint::None),
                Some(PaintFallback::CurrentColor) => Some(VectorPaint::current_color()),
                Some(PaintFallback::Color(c)) => Some(VectorPaint::solid(svg_color_to_rgba(c))),
            }
        }
    }
}

pub(super) fn parse_transform(raw: &str) -> Affine2d {
    let mut acc = Affine2d::IDENTITY;
    for token in TransformListParser::from(raw).flatten() {
        #[expect(
            clippy::cast_possible_truncation,
            reason = "SVG transform parameters convert cleanly to f32 helpers"
        )]
        let step = match token {
            TransformListToken::Matrix { a, b, c, d, e, f } => Affine2d([a, b, c, d, e, f]),
            TransformListToken::Translate { tx, ty } => Affine2d::translate(tx as f32, ty as f32),
            TransformListToken::Scale { sx, sy } => Affine2d::scale(sx as f32, sy as f32),
            TransformListToken::Rotate { angle } => {
                Affine2d::rotate_around_deg(angle as f32, 0.0, 0.0)
            }
            TransformListToken::SkewX { angle } => Affine2d::skew_x_deg(angle as f32),
            TransformListToken::SkewY { angle } => Affine2d::skew_y_deg(angle as f32),
        };
        acc = acc.pre_concat(step);
    }
    acc
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "SVG length values fit within f32 UI coordinates"
)]
fn length_to_px(len: Length, ref_span: f32) -> f32 {
    let n = len.number as f32;
    if !n.is_finite() {
        return 0.0;
    }
    match len.unit {
        LengthUnit::None | LengthUnit::Px => n,
        LengthUnit::Percent => n * 0.01 * ref_span,
        LengthUnit::Em => n * DEFAULT_EM_PX,
        LengthUnit::Ex => n * (DEFAULT_EM_PX * 0.5),
        LengthUnit::Pt => n * (PX_PER_INCH / 72.0),
        LengthUnit::Pc => n * (PX_PER_INCH / 6.0),
        LengthUnit::In => n * PX_PER_INCH,
        LengthUnit::Cm => n * (PX_PER_INCH / 2.54),
        LengthUnit::Mm => n * (PX_PER_INCH / 25.4),
    }
}

pub(super) fn parse_length(raw: &str, ref_span: f32) -> Option<f32> {
    let Ok(len) = Length::from_str(raw.trim()) else {
        return None;
    };
    let px = length_to_px(len, ref_span);
    px.is_finite().then_some(px)
}

pub(super) fn parse_unit_or_percent(raw: &str) -> Option<f32> {
    let t = raw.trim();
    if let Some(pct) = t.strip_suffix('%') {
        let Ok(v) = pct.trim().parse::<f32>() else {
            return None;
        };
        return v.is_finite().then_some(v * 0.01);
    }
    let Ok(v) = t.parse::<f32>() else {
        return None;
    };
    v.is_finite().then_some(v)
}
