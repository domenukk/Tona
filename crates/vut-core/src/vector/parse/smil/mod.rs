//! W3C SMIL `<animate>`, `<animateTransform>`, and `<set>` extractor for [`AnimatedVector`](crate::vector::AnimatedVector).

use alloc::{string::String, vec, vec::Vec};

use roxmltree::Node;

use super::{ParseCtx, parse_unit_or_percent, parse_vector_color};
use crate::{
    color::RgbaColor,
    motion::{CubicBezier, EaseCurve},
    vector::{
        TrackRepeat, VectorColor, VectorKeyframe, VectorPath, VectorTrack, VectorTrackChannel,
    },
};

const MIN_SMIL_DUR_SECS: f32 = 0.001;
const MAX_SMIL_DUR_SECS: f32 = 3600.0;

pub(super) fn extract_smil_children(
    parent: Node<'_, '_>,
    target_id: Option<&str>,
    ctx: &mut ParseCtx<'_, '_>,
    base_path: Option<&VectorPath>,
) {
    let Some(id) = target_id else {
        return;
    };
    for child in parent.children().filter(Node::is_element) {
        let tag = child.tag_name().name();
        let track_opt = match tag {
            "animate" | "set" => parse_animate_tag(child, parent, id, base_path),
            "animateTransform" => parse_animate_transform_tag(child, id),
            _ => None,
        };
        if let Some(track) = track_opt {
            if matches!(track.repeat, TrackRepeat::Indefinite) {
                ctx.has_indefinite = true;
                ctx.max_end_secs = ctx.max_end_secs.max(track.delay_secs + track.duration_secs);
            } else {
                let mult = match track.repeat {
                    TrackRepeat::Once | TrackRepeat::Indefinite => 1.0,
                    TrackRepeat::Count(c) => c.clamp(1.0, 64.0),
                };
                ctx.max_end_secs = ctx
                    .max_end_secs
                    .max(track.delay_secs + track.duration_secs * mult);
            }
            ctx.tracks.push(track);
        }
    }
}

#[inline]
pub(super) fn parse_finite_f32(raw: &str) -> Option<f32> {
    let Ok(v) = raw.trim().parse::<f32>() else {
        return None;
    };
    v.is_finite().then_some(v)
}

fn parse_clock_secs(raw: &str) -> Option<f32> {
    let t = raw.trim();
    if let Some(ms) = t.strip_suffix("ms") {
        let v = parse_finite_f32(ms)?;
        return v
            .is_finite()
            .then_some((v * 0.001).clamp(0.0, MAX_SMIL_DUR_SECS));
    }
    if let Some(sec) = t.strip_suffix('s') {
        let v = parse_finite_f32(sec)?;
        return v.is_finite().then_some(v.clamp(0.0, MAX_SMIL_DUR_SECS));
    }
    if let Some(min) = t.strip_suffix("min") {
        let v = parse_finite_f32(min)?;
        return v
            .is_finite()
            .then_some((v * 60.0).clamp(0.0, MAX_SMIL_DUR_SECS));
    }
    let v = parse_finite_f32(t)?;
    v.is_finite().then_some(v.clamp(0.0, MAX_SMIL_DUR_SECS))
}

fn parse_repeat(raw: Option<&str>) -> TrackRepeat {
    let Some(s) = raw.map(str::trim) else {
        return TrackRepeat::Once;
    };
    if s.eq_ignore_ascii_case("indefinite") {
        return TrackRepeat::Indefinite;
    }
    if let Some(c) = parse_finite_f32(s)
        && c > 0.0
    {
        return TrackRepeat::Count(c);
    }
    TrackRepeat::Once
}

fn raw_stop_strings(node: Node<'_, '_>) -> Vec<String> {
    if let Some(values) = node.attribute("values") {
        return values
            .split(';')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from)
            .collect();
    }
    let from = node.attribute("from").map(str::trim);
    let to = node.attribute("to").map(str::trim);
    match (from, to) {
        (Some(a), Some(b)) if !a.is_empty() && !b.is_empty() => {
            vec![String::from(a), String::from(b)]
        }
        (None, Some(b)) if !b.is_empty() => vec![String::from(b)],
        _ => Vec::new(),
    }
}

fn resolve_key_times_and_eases(node: Node<'_, '_>, count: usize) -> (Vec<f32>, Vec<EaseCurve>) {
    if count == 0 {
        return (Vec::new(), Vec::new());
    }
    if count == 1 {
        return (vec![0.0], vec![EaseCurve::Step]);
    }
    let parsed_times: Vec<f32> = node.attribute("keyTimes").map_or_else(Vec::new, |kt| {
        kt.split(';')
            .filter_map(parse_finite_f32)
            .map(|v| v.clamp(0.0, 1.0))
            .collect()
    });
    #[expect(
        clippy::cast_precision_loss,
        reason = "SMIL keyframe list lengths are small (< 1024)"
    )]
    let times = if parsed_times.len() == count {
        parsed_times
    } else {
        let denom = (count - 1) as f32;
        (0..count).map(|i| (i as f32) / denom).collect()
    };

    let calc_mode = node.attribute("calcMode").map_or("linear", str::trim);
    if calc_mode == "discrete" {
        return (times, vec![EaseCurve::Step; count]);
    }
    if calc_mode == "spline"
        && let Some(raw_splines) = node.attribute("keySplines")
    {
        let mut eases: Vec<EaseCurve> = raw_splines
            .split(';')
            .filter_map(parse_key_spline)
            .collect();
        while eases.len() < count {
            eases.push(EaseCurve::Linear);
        }
        return (times, eases);
    }
    (times, vec![EaseCurve::Linear; count])
}

fn parse_key_spline(raw: &str) -> Option<EaseCurve> {
    let nums: Vec<f32> = raw
        .split(|c: char| c.is_ascii_whitespace() || c == ',')
        .filter(|s| !s.is_empty())
        .filter_map(parse_finite_f32)
        .filter(|v| v.is_finite())
        .collect();
    if nums.len() == 4 {
        Some(EaseCurve::Bezier(CubicBezier::new(
            nums[0].clamp(0.0, 1.0),
            nums[1],
            nums[2].clamp(0.0, 1.0),
            nums[3],
        )))
    } else {
        None
    }
}

fn build_keyframes<T>(node: Node<'_, '_>, stops: Vec<T>) -> Vec<VectorKeyframe<T>> {
    let (times, eases) = resolve_key_times_and_eases(node, stops.len());
    stops
        .into_iter()
        .enumerate()
        .map(|(i, value)| VectorKeyframe {
            offset: times.get(i).copied().unwrap_or(1.0),
            value,
            ease: eases.get(i).copied().unwrap_or(EaseCurve::Linear),
        })
        .collect()
}

fn parse_animate_tag(
    anim: Node<'_, '_>,
    parent: Node<'_, '_>,
    target_id: &str,
    base_path: Option<&VectorPath>,
) -> Option<VectorTrack> {
    let attr = anim.attribute("attributeName")?.trim();
    let dur = anim
        .attribute("dur")
        .and_then(parse_clock_secs)
        .unwrap_or(0.3)
        .max(MIN_SMIL_DUR_SECS);
    let delay = anim
        .attribute("begin")
        .and_then(parse_clock_secs)
        .unwrap_or(0.0);
    let repeat = parse_repeat(anim.attribute("repeatCount"));
    let mut raws = raw_stop_strings(anim);
    if raws.is_empty() {
        return None;
    }
    if raws.len() == 1
        && anim.tag_name().name() != "set"
        && let Some(cur) = parent.attribute(attr)
    {
        raws.insert(0, String::from(cur.trim()));
    }

    let channel = match attr {
        "opacity" => {
            let vals: Vec<f32> = raws
                .iter()
                .filter_map(|s| parse_unit_or_percent(s))
                .collect();
            if vals.is_empty() {
                return None;
            }
            VectorTrackChannel::Opacity(build_keyframes(anim, vals))
        }
        "fill-opacity" => {
            let vals: Vec<f32> = raws
                .iter()
                .filter_map(|s| parse_unit_or_percent(s))
                .collect();
            if vals.is_empty() {
                return None;
            }
            VectorTrackChannel::FillOpacity(build_keyframes(anim, vals))
        }
        "stroke-opacity" => {
            let vals: Vec<f32> = raws
                .iter()
                .filter_map(|s| parse_unit_or_percent(s))
                .collect();
            if vals.is_empty() {
                return None;
            }
            VectorTrackChannel::StrokeOpacity(build_keyframes(anim, vals))
        }
        "stroke-width" => {
            let vals: Vec<f32> = raws
                .iter()
                .filter_map(|s| parse_finite_f32(s.trim_end_matches("px")))
                .filter(|v| v.is_finite())
                .collect();
            if vals.is_empty() {
                return None;
            }
            VectorTrackChannel::StrokeWidth(build_keyframes(anim, vals))
        }
        "stroke-dashoffset" => {
            let vals: Vec<f32> = raws
                .iter()
                .filter_map(|s| parse_finite_f32(s.trim_end_matches("px")))
                .filter(|v| v.is_finite())
                .collect();
            if vals.is_empty() {
                return None;
            }
            VectorTrackChannel::DashOffset(build_keyframes(anim, vals))
        }
        "fill" => {
            let vals: Vec<RgbaColor> = raws
                .iter()
                .filter_map(|s| match parse_vector_color(s, None)? {
                    VectorColor::Rgba(c) => Some(c),
                    VectorColor::CurrentColor { .. } => None,
                })
                .collect();
            if vals.is_empty() {
                return None;
            }
            VectorTrackChannel::FillColor(build_keyframes(anim, vals))
        }
        "stroke" => {
            let vals: Vec<RgbaColor> = raws
                .iter()
                .filter_map(|s| match parse_vector_color(s, None)? {
                    VectorColor::Rgba(c) => Some(c),
                    VectorColor::CurrentColor { .. } => None,
                })
                .collect();
            if vals.is_empty() {
                return None;
            }
            VectorTrackChannel::StrokeColor(build_keyframes(anim, vals))
        }
        "d" => {
            let mut paths: Vec<VectorPath> = raws
                .iter()
                .filter_map(|s| Result::ok(VectorPath::from_svg_d(s)))
                .filter(|p| !p.is_empty())
                .collect();
            if paths.len() == 1
                && let Some(bp) = base_path
            {
                paths.insert(0, bp.clone());
            }
            if paths.is_empty() {
                return None;
            }
            VectorTrackChannel::MorphPath(build_keyframes(anim, paths))
        }
        "r" if parent.tag_name().name() == "circle" => {
            let cx = parent
                .attribute("cx")
                .and_then(parse_finite_f32)
                .unwrap_or(0.0);
            let cy = parent
                .attribute("cy")
                .and_then(parse_finite_f32)
                .unwrap_or(0.0);
            let paths: Vec<VectorPath> = raws
                .iter()
                .filter_map(|s| parse_finite_f32(s.trim_end_matches("px")))
                .filter(|r| r.is_finite() && *r > 0.0)
                .map(|r| VectorPath::circle(cx, cy, r))
                .collect();
            if paths.is_empty() {
                return None;
            }
            VectorTrackChannel::MorphPath(build_keyframes(anim, paths))
        }
        _ => return None,
    };

    Some(
        VectorTrack::new(target_id, dur, channel)
            .with_delay(delay)
            .with_repeat(repeat),
    )
}

fn parse_number_tuple(raw: &str) -> Vec<f32> {
    raw.split(|c: char| c.is_ascii_whitespace() || c == ',')
        .filter(|s| !s.is_empty())
        .filter_map(parse_finite_f32)
        .filter(|v| v.is_finite())
        .collect()
}

fn parse_animate_transform_tag(anim: Node<'_, '_>, target_id: &str) -> Option<VectorTrack> {
    let kind = anim.attribute("type").map_or("translate", str::trim);
    let dur = anim
        .attribute("dur")
        .and_then(parse_clock_secs)
        .unwrap_or(0.3)
        .max(MIN_SMIL_DUR_SECS);
    let delay = anim
        .attribute("begin")
        .and_then(parse_clock_secs)
        .unwrap_or(0.0);
    let repeat = parse_repeat(anim.attribute("repeatCount"));
    let raws = raw_stop_strings(anim);
    if raws.is_empty() {
        return None;
    }

    let channel = match kind {
        "translate" => {
            let pts: Vec<[f32; 2]> = raws
                .iter()
                .filter_map(|s| {
                    let ns = parse_number_tuple(s);
                    let tx = *ns.first()?;
                    let ty = ns.get(1).copied().unwrap_or(0.0);
                    Some([tx, ty])
                })
                .collect();
            if pts.is_empty() {
                return None;
            }
            VectorTrackChannel::Translate(build_keyframes(anim, pts))
        }
        "scale" => {
            let scales: Vec<[f32; 2]> = raws
                .iter()
                .filter_map(|s| {
                    let ns = parse_number_tuple(s);
                    let sx = *ns.first()?;
                    let sy = ns.get(1).copied().unwrap_or(sx);
                    Some([sx, sy])
                })
                .collect();
            if scales.is_empty() {
                return None;
            }
            VectorTrackChannel::Scale {
                pivot: [0.0, 0.0],
                keys: build_keyframes(anim, scales),
            }
        }
        "rotate" => {
            let mut pivot = [0.0_f32; 2];
            let angles: Vec<f32> = raws
                .iter()
                .filter_map(|s| {
                    let ns = parse_number_tuple(s);
                    let deg = *ns.first()?;
                    if let (Some(&cx), Some(&cy)) = (ns.get(1), ns.get(2)) {
                        pivot = [cx, cy];
                    }
                    Some(deg)
                })
                .collect();
            if angles.is_empty() {
                return None;
            }
            VectorTrackChannel::Rotate {
                pivot,
                keys: build_keyframes(anim, angles),
            }
        }
        _ => return None,
    };

    Some(
        VectorTrack::new(target_id, dur, channel)
            .with_delay(delay)
            .with_repeat(repeat),
    )
}
