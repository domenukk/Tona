//! W3C SVG 1.1 XML serializer for [`VectorDocument`].

use alloc::{
    format,
    string::{String, ToString},
};
use core::fmt::Write as _;

use crate::{
    color::RgbaColor,
    vector::{
        Affine2d, GradientUnits, VectorColor, VectorDocument, VectorFillRule, VectorLineCap,
        VectorLineJoin, VectorNode, VectorPaint, VectorPath,
    },
};

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "Clamped [0.0, 255.0] channel rounds cleanly to u8"
)]
fn rgba_to_u8(c: RgbaColor) -> [u8; 4] {
    [
        (c.r.clamp(0.0, 1.0) * 255.0 + 0.5) as u8,
        (c.g.clamp(0.0, 1.0) * 255.0 + 0.5) as u8,
        (c.b.clamp(0.0, 1.0) * 255.0 + 0.5) as u8,
        (c.a.clamp(0.0, 1.0) * 255.0 + 0.5) as u8,
    ]
}

#[inline]
pub(in crate::vector) fn push_fmt(dst: &mut String, args: core::fmt::Arguments<'_>) {
    if dst.write_fmt(args).is_err() {
        dst.clear();
    }
}

/// Serializes a [`VectorDocument`] into a clean, valid W3C SVG 1.1 document.
pub(in crate::vector) fn serialize_svg_document(doc: &VectorDocument) -> String {
    let vb = doc.view_box;
    let [w, h] = doc.intrinsic_size();
    let mut out = String::with_capacity(512);
    push_fmt(
        &mut out,
        format_args!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{w}\" height=\"{h}\" viewBox=\"{} {} {} {}\">",
            vb.min_x, vb.min_y, vb.width, vb.height
        ),
    );
    if let Some(ref title) = doc.title {
        out.push_str("<title>");
        push_xml_escaped(&mut out, title);
        out.push_str("</title>");
    }
    let mut defs = String::new();
    let mut grad_seq = 0_u32;
    let mut body = String::new();
    for node in &doc.nodes {
        serialize_node(node, &mut body, &mut defs, &mut grad_seq);
    }
    if !defs.is_empty() {
        out.push_str("<defs>");
        out.push_str(&defs);
        out.push_str("</defs>");
    }
    out.push_str(&body);
    out.push_str("</svg>");
    out
}

fn serialize_node(node: &VectorNode, body: &mut String, defs: &mut String, seq: &mut u32) {
    match node {
        VectorNode::Group(g) => {
            body.push_str("<g");
            if let Some(ref id) = g.id {
                body.push_str(" id=\"");
                push_xml_escaped(body, id);
                body.push('"');
            }
            write_transform_attr(body, g.transform);
            if (g.opacity - 1.0).abs() > 1.0e-4 {
                push_fmt(body, format_args!(" opacity=\"{:.4}\"", g.opacity));
            }
            body.push('>');
            for child in &g.children {
                serialize_node(child, body, defs, seq);
            }
            body.push_str("</g>");
        }
        VectorNode::Shape(s) => {
            let bez = if s.trim.is_full() {
                s.path.to_bez_path()
            } else {
                s.trim.apply_to_bez_path(&s.path.to_bez_path())
            };
            let trimmed_path = VectorPath::from_bez_path(&bez);
            if trimmed_path.is_empty() {
                return;
            }
            body.push_str("<path");
            if let Some(ref id) = s.id {
                body.push_str(" id=\"");
                push_xml_escaped(body, id);
                body.push('"');
            }
            write_transform_attr(body, s.transform);
            body.push_str(" d=\"");
            body.push_str(&trimmed_path.to_svg_d());
            body.push('"');
            let fill_val = serialize_paint(&s.fill, defs, seq);
            push_fmt(body, format_args!(" fill=\"{fill_val}\""));
            if s.fill_rule == VectorFillRule::EvenOdd {
                body.push_str(" fill-rule=\"evenodd\"");
            }
            if (s.fill_opacity - 1.0).abs() > 1.0e-4 {
                push_fmt(
                    body,
                    format_args!(" fill-opacity=\"{:.4}\"", s.fill_opacity),
                );
            }
            if let Some(ref st) = s.stroke {
                let stroke_val = serialize_paint(&st.paint, defs, seq);
                let cap = match st.cap {
                    VectorLineCap::Butt => "butt",
                    VectorLineCap::Round => "round",
                    VectorLineCap::Square => "square",
                };
                let join = match st.join {
                    VectorLineJoin::Miter => "miter",
                    VectorLineJoin::Round => "round",
                    VectorLineJoin::Bevel => "bevel",
                };
                push_fmt(
                    body,
                    format_args!(
                        " stroke=\"{stroke_val}\" stroke-width=\"{:.3}\" stroke-linecap=\"{cap}\" stroke-linejoin=\"{join}\"",
                        st.width
                    ),
                );
                if (st.opacity - 1.0).abs() > 1.0e-4 {
                    push_fmt(body, format_args!(" stroke-opacity=\"{:.4}\"", st.opacity));
                }
                if !st.dash_array.is_empty() {
                    body.push_str(" stroke-dasharray=\"");
                    for (i, d) in st.dash_array.iter().enumerate() {
                        if i > 0 {
                            body.push(' ');
                        }
                        push_fmt(body, format_args!("{d:.3}"));
                    }
                    body.push('"');
                    if st.dash_offset.abs() > 1.0e-4 {
                        push_fmt(
                            body,
                            format_args!(" stroke-dashoffset=\"{:.3}\"", st.dash_offset),
                        );
                    }
                }
            }
            if (s.opacity - 1.0).abs() > 1.0e-4 {
                push_fmt(body, format_args!(" opacity=\"{:.4}\"", s.opacity));
            }
            body.push_str("/>");
        }
    }
}

fn write_transform_attr(out: &mut String, tf: Affine2d) {
    if !tf.is_identity() {
        let [a, b, c, d, e, f] = tf.0;
        push_fmt(
            out,
            format_args!(" transform=\"matrix({a:.5} {b:.5} {c:.5} {d:.5} {e:.5} {f:.5})\""),
        );
    }
}

fn serialize_color(c: VectorColor) -> (String, f32) {
    match c {
        VectorColor::CurrentColor { alpha } => ("currentColor".to_string(), alpha),
        VectorColor::Rgba(rgba) => {
            let [r, g, b, _] = rgba_to_u8(rgba);
            (format!("#{r:02x}{g:02x}{b:02x}"), rgba.a)
        }
    }
}

fn serialize_paint(paint: &VectorPaint, defs: &mut String, seq: &mut u32) -> String {
    match paint {
        VectorPaint::None => "none".to_string(),
        VectorPaint::Color(VectorColor::CurrentColor { .. }) => "currentColor".to_string(),
        VectorPaint::Color(VectorColor::Rgba(c)) => {
            let [r, g, b, a] = rgba_to_u8(*c);
            if a == 255 {
                format!("#{r:02x}{g:02x}{b:02x}")
            } else {
                format!("rgba({r},{g},{b},{:.4})", c.a.clamp(0.0, 1.0))
            }
        }
        VectorPaint::LinearGradient(g) => {
            let id = format!("vg{seq}");
            *seq = seq.wrapping_add(1);
            let units = match g.units {
                GradientUnits::ObjectBoundingBox => "objectBoundingBox",
                GradientUnits::UserSpaceOnUse => "userSpaceOnUse",
            };
            push_fmt(
                defs,
                format_args!(
                    "<linearGradient id=\"{id}\" x1=\"{}\" y1=\"{}\" x2=\"{}\" y2=\"{}\" gradientUnits=\"{units}\">",
                    g.x1, g.y1, g.x2, g.y2
                ),
            );
            for st in &g.stops {
                let (col, alpha) = serialize_color(st.color);
                push_fmt(
                    defs,
                    format_args!(
                        "<stop offset=\"{:.4}\" stop-color=\"{col}\" stop-opacity=\"{alpha:.4}\"/>",
                        st.offset
                    ),
                );
            }
            defs.push_str("</linearGradient>");
            format!("url(#{id})")
        }
        VectorPaint::RadialGradient(g) => {
            let id = format!("vg{seq}");
            *seq = seq.wrapping_add(1);
            let units = match g.units {
                GradientUnits::ObjectBoundingBox => "objectBoundingBox",
                GradientUnits::UserSpaceOnUse => "userSpaceOnUse",
            };
            push_fmt(
                defs,
                format_args!(
                    "<radialGradient id=\"{id}\" cx=\"{}\" cy=\"{}\" r=\"{}\" fx=\"{}\" fy=\"{}\" gradientUnits=\"{units}\">",
                    g.cx, g.cy, g.r, g.fx, g.fy
                ),
            );
            for st in &g.stops {
                let (col, alpha) = serialize_color(st.color);
                push_fmt(
                    defs,
                    format_args!(
                        "<stop offset=\"{:.4}\" stop-color=\"{col}\" stop-opacity=\"{alpha:.4}\"/>",
                        st.offset
                    ),
                );
            }
            defs.push_str("</radialGradient>");
            format!("url(#{id})")
        }
    }
}

fn push_xml_escaped(out: &mut String, s: &str) {
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
}
