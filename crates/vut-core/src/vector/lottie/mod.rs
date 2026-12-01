//! Strongly-typed Bodymovin / Lottie JSON animation parser (`#![no_std]` + `alloc`).
//!
//! Parses standard Lottie JSON compositions into [`AnimatedVector`] using typed `serde` schemas
//! (shape layers `ty: 4`, groups `gr`, Bezier paths `sh` with morph keyframes, rectangles `rc`,
//! ellipses `el`, solid fills `fl`, solid strokes `st`, trim paths `tm`, and group/layer
//! transforms `tr`/`ks` with cubic-Bezier and discrete-hold keyframes).

use alloc::{
    boxed::Box,
    format,
    string::{String, ToString},
    vec::Vec,
};

use serde::Deserialize;

use super::{
    Affine2d, DEFAULT_MITER_LIMIT, MAX_SVG_INPUT_BYTES, StrokeTrim, SvgError, TrackRepeat,
    VectorDocument, VectorFillRule, VectorGroup, VectorKeyframe, VectorLineCap, VectorLineJoin,
    VectorNode, VectorPaint, VectorPath, VectorPathEl, VectorPlayback, VectorShape, VectorStroke,
    VectorTrack, VectorTrackChannel, ViewBox, animate::AnimatedVector,
};
use crate::{
    color::RgbaColor,
    motion::{CubicBezier, EaseCurve},
};

const MAX_LOTTIE_DEPTH: usize = 32;
const DEFAULT_FPS: f32 = 60.0;

#[derive(Deserialize)]
struct LottieComp {
    #[serde(default = "default_dim")]
    w: f32,
    #[serde(default = "default_dim")]
    h: f32,
    #[serde(default = "default_fps")]
    fr: f32,
    #[serde(default)]
    ip: f32,
    #[serde(default = "default_op")]
    op: f32,
    #[serde(default)]
    nm: Option<String>,
    #[serde(default)]
    layers: Vec<LottieLayer>,
}

const fn default_dim() -> f32 {
    100.0
}
const fn default_fps() -> f32 {
    DEFAULT_FPS
}
const fn default_op() -> f32 {
    60.0
}

#[derive(Deserialize)]
struct LottieLayer {
    #[serde(default)]
    ty: u8,
    #[serde(default)]
    hd: bool,
    #[serde(default)]
    ks: Option<LottieTransform>,
    #[serde(default)]
    shapes: Vec<LottieShapeItem>,
}

#[derive(Deserialize, Default)]
struct LottieTransform {
    #[serde(default)]
    a: Option<LottieValueProp>,
    #[serde(default)]
    p: Option<LottieValueProp>,
    #[serde(default)]
    s: Option<LottieValueProp>,
    #[serde(default)]
    r: Option<LottieValueProp>,
    #[serde(default)]
    o: Option<LottieValueProp>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum ScalarOrVec {
    Scalar(f32),
    Vec(Vec<f32>),
}

impl ScalarOrVec {
    fn first(&self) -> Option<f32> {
        match self {
            Self::Scalar(v) => v.is_finite().then_some(*v),
            Self::Vec(vs) => vs.first().copied().filter(|v| v.is_finite()),
        }
    }

    fn as_vec2(&self, default_y: f32) -> Option<[f32; 2]> {
        match self {
            Self::Scalar(v) => v.is_finite().then_some([*v, *v]),
            Self::Vec(vs) => {
                let x = *vs.first()?;
                let y = vs.get(1).copied().unwrap_or(default_y);
                (x.is_finite() && y.is_finite()).then_some([x, y])
            }
        }
    }

    fn as_rgba(&self) -> Option<RgbaColor> {
        let Self::Vec(vs) = self else {
            return None;
        };
        if vs.len() < 3 {
            return None;
        }
        let scale = if vs[0] > 1.001 || vs[1] > 1.001 || vs[2] > 1.001 {
            1.0 / 255.0
        } else {
            1.0
        };
        let a = vs.get(3).copied().map_or(1.0, |raw| {
            if raw > 1.001 {
                (raw / 255.0).clamp(0.0, 1.0)
            } else {
                raw.clamp(0.0, 1.0)
            }
        });
        Some(RgbaColor::new(
            (vs[0] * scale).clamp(0.0, 1.0),
            (vs[1] * scale).clamp(0.0, 1.0),
            (vs[2] * scale).clamp(0.0, 1.0),
            a,
        ))
    }
}

#[derive(Deserialize)]
struct LottieHandle {
    x: ScalarOrVec,
    y: ScalarOrVec,
}

#[derive(Deserialize)]
struct LottieNumKeyframe {
    #[serde(default)]
    t: f32,
    #[serde(default)]
    s: Option<ScalarOrVec>,
    #[serde(default)]
    e: Option<ScalarOrVec>,
    #[serde(default)]
    i: Option<LottieHandle>,
    #[serde(default)]
    o: Option<LottieHandle>,
    #[serde(default)]
    h: u8,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum LottiePropData {
    Static(ScalarOrVec),
    Keyframes(Vec<LottieNumKeyframe>),
}

#[derive(Deserialize)]
struct LottieValueProp {
    #[serde(default)]
    a: u8,
    k: LottiePropData,
}

#[derive(Deserialize, Clone)]
struct LottieBezier {
    #[serde(default)]
    c: bool,
    #[serde(default)]
    v: Vec<[f32; 2]>,
    #[serde(default)]
    i: Vec<[f32; 2]>,
    #[serde(default)]
    o: Vec<[f32; 2]>,
}

impl LottieBezier {
    fn to_vector_path(&self) -> VectorPath {
        let n = self.v.len();
        if n == 0 {
            return VectorPath::default();
        }
        let mut els = Vec::with_capacity(n + 2);
        els.push(VectorPathEl::MoveTo(self.v[0]));
        for idx in 0..n.saturating_sub(1) {
            push_lottie_cubic(&mut els, self, idx, idx + 1);
        }
        if self.c && n >= 2 {
            push_lottie_cubic(&mut els, self, n - 1, 0);
            els.push(VectorPathEl::ClosePath);
        }
        VectorPath(els)
    }
}

fn push_lottie_cubic(els: &mut Vec<VectorPathEl>, bz: &LottieBezier, from: usize, to: usize) {
    let p0 = bz.v[from];
    let p3 = bz.v[to];
    let out_t = bz.o.get(from).copied().unwrap_or([0.0, 0.0]);
    let in_t = bz.i.get(to).copied().unwrap_or([0.0, 0.0]);
    let c1 = [p0[0] + out_t[0], p0[1] + out_t[1]];
    let c2 = [p3[0] + in_t[0], p3[1] + in_t[1]];
    els.push(VectorPathEl::CurveTo(c1, c2, p3));
}

#[derive(Deserialize)]
#[serde(untagged)]
enum OneOrManyBezier {
    One(LottieBezier),
    Many(Vec<LottieBezier>),
}

impl OneOrManyBezier {
    fn first_path(&self) -> Option<VectorPath> {
        match self {
            Self::One(b) => Some(b.to_vector_path()),
            Self::Many(bs) => bs.first().map(LottieBezier::to_vector_path),
        }
    }
}

#[derive(Deserialize)]
struct LottieShapeKeyframe {
    #[serde(default)]
    t: f32,
    #[serde(default)]
    s: Option<OneOrManyBezier>,
    #[serde(default)]
    e: Option<OneOrManyBezier>,
    #[serde(default)]
    i: Option<LottieHandle>,
    #[serde(default)]
    o: Option<LottieHandle>,
    #[serde(default)]
    h: u8,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum LottieShapeData {
    Static(LottieBezier),
    Keyframes(Vec<LottieShapeKeyframe>),
}

#[derive(Deserialize)]
struct LottieShapeProp {
    #[serde(default)]
    a: u8,
    k: LottieShapeData,
}

#[derive(Deserialize)]
struct LottieShapeItem {
    ty: String,
    #[serde(default)]
    hd: bool,
    #[serde(default)]
    it: Vec<Self>,
    #[serde(default)]
    ks: Option<LottieShapeProp>,
    #[serde(default)]
    p: Option<LottieValueProp>,
    #[serde(default)]
    s: Option<LottieValueProp>,
    #[serde(default)]
    e: Option<LottieValueProp>,
    #[serde(default)]
    o: Option<LottieValueProp>,
    #[serde(default)]
    r: Option<LottieValueProp>,
    #[serde(default)]
    c: Option<LottieValueProp>,
    #[serde(default)]
    w: Option<LottieValueProp>,
    #[serde(default)]
    lc: Option<u8>,
    #[serde(default)]
    lj: Option<u8>,
    #[serde(default)]
    ml: Option<f32>,
    #[serde(default)]
    a: Option<LottieValueProp>,
}

struct LottieBuildCtx {
    ip: f32,
    frame_span: f32,
    duration_secs: f32,
    tracks: Vec<VectorTrack>,
    id_seq: u32,
}

impl LottieBuildCtx {
    fn next_id(&mut self, prefix: &str) -> String {
        let n = self.id_seq;
        self.id_seq = self.id_seq.wrapping_add(1);
        format!("lt_{prefix}_{n}")
    }

    fn frame_to_offset(&self, frame: f32) -> f32 {
        ((frame - self.ip) / self.frame_span.max(1.0e-4)).clamp(0.0, 1.0)
    }
}

pub(crate) fn parse_lottie_json(json: &str) -> Result<AnimatedVector, SvgError> {
    if json.len() > MAX_SVG_INPUT_BYTES {
        return Err(SvgError::InputTooLarge {
            len: json.len(),
            max: MAX_SVG_INPUT_BYTES,
        });
    }
    let trimmed = json.trim();
    if trimmed.is_empty() {
        return Err(SvgError::EmptyInput);
    }
    let comp: LottieComp =
        serde_json::from_str(trimmed).map_err(|e| SvgError::InvalidLottie(e.to_string()))?;
    let view_box = ViewBox::new(0.0, 0.0, comp.w, comp.h).ok_or(SvgError::InvalidViewBox)?;
    let fps = if comp.fr.is_finite() && comp.fr > 0.1 {
        comp.fr
    } else {
        DEFAULT_FPS
    };
    let frame_span = (comp.op - comp.ip).max(1.0);
    let duration_secs = (frame_span / fps).max(0.016);

    let mut ctx = LottieBuildCtx {
        ip: comp.ip,
        frame_span,
        duration_secs,
        tracks: Vec::new(),
        id_seq: 0,
    };

    let mut nodes = Vec::new();
    // Lottie stacks layers top-to-bottom (index 0 is frontmost); iterate in reverse for painter's order.
    for layer in comp.layers.iter().rev() {
        if layer.hd || layer.ty != 4 {
            continue;
        }
        if let Some(group) = build_shape_group(&layer.shapes, layer.ks.as_ref(), &mut ctx, 0) {
            nodes.push(VectorNode::Group(group));
        }
    }

    let doc = VectorDocument {
        view_box,
        width: Some(comp.w),
        height: Some(comp.h),
        title: comp.nm.filter(|s| !s.trim().is_empty()),
        description: None,
        nodes,
    };
    Ok(AnimatedVector {
        document: doc,
        tracks: ctx.tracks,
        duration_secs,
        playback: VectorPlayback::Loop,
        reduced_motion_progress: 0.5,
    })
}

fn build_shape_group(
    items: &[LottieShapeItem],
    explicit_tf: Option<&LottieTransform>,
    ctx: &mut LottieBuildCtx,
    depth: usize,
) -> Option<VectorGroup> {
    if depth > MAX_LOTTIE_DEPTH {
        return None;
    }
    let mut fill_item: Option<&LottieShapeItem> = None;
    let mut stroke_item: Option<&LottieShapeItem> = None;
    let mut trim_item: Option<&LottieShapeItem> = None;
    let mut group_tr_item: Option<&LottieShapeItem> = None;

    for item in items {
        if item.hd {
            continue;
        }
        match item.ty.as_str() {
            "fl" if fill_item.is_none() => fill_item = Some(item),
            "st" if stroke_item.is_none() => stroke_item = Some(item),
            "tm" if trim_item.is_none() => trim_item = Some(item),
            "tr" => group_tr_item = Some(item),
            _ => {}
        }
    }

    let group_id = ctx.next_id("g");
    let (base_tf, base_opacity) = if let Some(ks) = explicit_tf {
        extract_transform(
            ks.a.as_ref(),
            ks.p.as_ref(),
            ks.s.as_ref(),
            ks.r.as_ref(),
            ks.o.as_ref(),
            &group_id,
            ctx,
        )
    } else if let Some(tr) = group_tr_item {
        extract_transform(
            tr.a.as_ref(),
            tr.p.as_ref(),
            tr.s.as_ref(),
            tr.r.as_ref(),
            tr.o.as_ref(),
            &group_id,
            ctx,
        )
    } else {
        (Affine2d::IDENTITY, 1.0)
    };

    let mut children = Vec::new();
    for item in items.iter().rev() {
        if item.hd {
            continue;
        }
        match item.ty.as_str() {
            "gr" => {
                if let Some(sub) = build_shape_group(&item.it, None, ctx, depth + 1) {
                    children.push(VectorNode::Group(sub));
                }
            }
            "sh" | "rc" | "el" => {
                if let Some(shape) = build_leaf_shape(item, fill_item, stroke_item, trim_item, ctx)
                {
                    children.push(VectorNode::Shape(Box::new(shape)));
                }
            }
            _ => {}
        }
    }

    if children.is_empty() {
        None
    } else {
        Some(VectorGroup {
            id: Some(group_id),
            transform: base_tf,
            opacity: base_opacity,
            clip_path: None,
            clip_rule: VectorFillRule::NonZero,
            children,
        })
    }
}

fn build_leaf_shape(
    geom: &LottieShapeItem,
    fill_item: Option<&LottieShapeItem>,
    stroke_item: Option<&LottieShapeItem>,
    trim_item: Option<&LottieShapeItem>,
    ctx: &mut LottieBuildCtx,
) -> Option<VectorShape> {
    let shape_id = ctx.next_id("s");
    let path = match geom.ty.as_str() {
        "sh" => {
            let sp = geom.ks.as_ref()?;
            match &sp.k {
                LottieShapeData::Static(bz) => bz.to_vector_path(),
                LottieShapeData::Keyframes(kfs) => {
                    let keys = extract_morph_keys(kfs, ctx);
                    let initial = keys.first()?.value.clone();
                    if sp.a != 0 && keys.len() >= 2 {
                        push_lottie_track(ctx, &shape_id, VectorTrackChannel::MorphPath(keys));
                    }
                    initial
                }
            }
        }
        "rc" => {
            let pos = geom
                .p
                .as_ref()
                .and_then(|p| static_vec2(p, 0.0))
                .unwrap_or([0.0, 0.0]);
            let sz = geom
                .s
                .as_ref()
                .and_then(|s| static_vec2(s, 0.0))
                .unwrap_or([0.0, 0.0]);
            let rad = geom.r.as_ref().and_then(static_f32).unwrap_or(0.0);
            VectorPath::rect(
                pos[0] - sz[0] * 0.5,
                pos[1] - sz[1] * 0.5,
                sz[0],
                sz[1],
                rad,
                rad,
            )
        }
        "el" => {
            let pos = geom
                .p
                .as_ref()
                .and_then(|p| static_vec2(p, 0.0))
                .unwrap_or([0.0, 0.0]);
            let sz = geom
                .s
                .as_ref()
                .and_then(|s| static_vec2(s, 0.0))
                .unwrap_or([0.0, 0.0]);
            VectorPath::ellipse(pos[0], pos[1], sz[0] * 0.5, sz[1] * 0.5)
        }
        _ => return None,
    };
    if path.is_empty() {
        return None;
    }

    let mut fill = VectorPaint::None;
    let mut fill_opacity = 1.0_f32;
    if let Some(fl) = fill_item {
        if let Some(ref c_prop) = fl.c {
            if let Some(c0) = static_rgba(c_prop) {
                fill = VectorPaint::solid(c0);
            }
            if let Some(keys) = anim_keys(c_prop, ctx, ScalarOrVec::as_rgba) {
                push_lottie_track(ctx, &shape_id, VectorTrackChannel::FillColor(keys));
            }
        }
        if let Some(ref o_prop) = fl.o {
            fill_opacity = (static_f32(o_prop).unwrap_or(100.0) * 0.01).clamp(0.0, 1.0);
            if let Some(keys) =
                anim_keys(o_prop, ctx, |v| Some((v.first()? * 0.01).clamp(0.0, 1.0)))
            {
                push_lottie_track(ctx, &shape_id, VectorTrackChannel::FillOpacity(keys));
            }
        }
    }

    let stroke = stroke_item.and_then(|st| {
        let c_prop = st.c.as_ref()?;
        let c0 = static_rgba(c_prop)?;
        if let Some(keys) = anim_keys(c_prop, ctx, ScalarOrVec::as_rgba) {
            push_lottie_track(ctx, &shape_id, VectorTrackChannel::StrokeColor(keys));
        }
        let mut width = 1.0_f32;
        if let Some(ref w_prop) = st.w {
            width = static_f32(w_prop).unwrap_or(1.0).max(0.0);
            if let Some(keys) = anim_keys(w_prop, ctx, |v| Some(v.first()?.max(0.0))) {
                push_lottie_track(ctx, &shape_id, VectorTrackChannel::StrokeWidth(keys));
            }
        }
        let mut st_op = 1.0_f32;
        if let Some(ref o_prop) = st.o {
            st_op = (static_f32(o_prop).unwrap_or(100.0) * 0.01).clamp(0.0, 1.0);
            if let Some(keys) =
                anim_keys(o_prop, ctx, |v| Some((v.first()? * 0.01).clamp(0.0, 1.0)))
            {
                push_lottie_track(ctx, &shape_id, VectorTrackChannel::StrokeOpacity(keys));
            }
        }
        Some(VectorStroke {
            paint: VectorPaint::solid(c0),
            width,
            cap: match st.lc.unwrap_or(1) {
                2 => VectorLineCap::Round,
                3 => VectorLineCap::Square,
                _ => VectorLineCap::Butt,
            },
            join: match st.lj.unwrap_or(1) {
                2 => VectorLineJoin::Round,
                3 => VectorLineJoin::Bevel,
                _ => VectorLineJoin::Miter,
            },
            miter_limit: st.ml.unwrap_or(DEFAULT_MITER_LIMIT).max(1.0),
            dash_array: Vec::new(),
            dash_offset: 0.0,
            opacity: st_op,
        })
    });

    let mut trim = StrokeTrim::FULL;
    if let Some(tm) = trim_item {
        if let Some(ref s_prop) = tm.s {
            trim.start = (static_f32(s_prop).unwrap_or(0.0) * 0.01).clamp(0.0, 1.0);
            if let Some(keys) =
                anim_keys(s_prop, ctx, |v| Some((v.first()? * 0.01).clamp(0.0, 1.0)))
            {
                push_lottie_track(ctx, &shape_id, VectorTrackChannel::TrimStart(keys));
            }
        }
        if let Some(ref e_prop) = tm.e {
            trim.end = (static_f32(e_prop).unwrap_or(100.0) * 0.01).clamp(0.0, 1.0);
            if let Some(keys) =
                anim_keys(e_prop, ctx, |v| Some((v.first()? * 0.01).clamp(0.0, 1.0)))
            {
                push_lottie_track(ctx, &shape_id, VectorTrackChannel::TrimEnd(keys));
            }
        }
        if let Some(ref o_prop) = tm.o {
            trim.offset = static_f32(o_prop).unwrap_or(0.0) / 360.0;
            if let Some(keys) = anim_keys(o_prop, ctx, |v| Some(v.first()? / 360.0)) {
                push_lottie_track(ctx, &shape_id, VectorTrackChannel::TrimOffset(keys));
            }
        }
    }

    Some(VectorShape {
        id: Some(shape_id),
        path,
        fill,
        fill_rule: VectorFillRule::NonZero,
        fill_opacity,
        stroke,
        trim,
        transform: Affine2d::IDENTITY,
        opacity: 1.0,
    })
}

fn extract_transform(
    anchor_p: Option<&LottieValueProp>,
    pos_p: Option<&LottieValueProp>,
    scale_p: Option<&LottieValueProp>,
    rot_p: Option<&LottieValueProp>,
    op_p: Option<&LottieValueProp>,
    target_id: &str,
    ctx: &mut LottieBuildCtx,
) -> (Affine2d, f32) {
    let anchor = anchor_p
        .and_then(|a| static_vec2(a, 0.0))
        .unwrap_or([0.0, 0.0]);
    let pos0 = pos_p
        .and_then(|p| static_vec2(p, 0.0))
        .unwrap_or([0.0, 0.0]);
    let scale0 = scale_p
        .and_then(|s| static_vec2(s, 100.0))
        .map_or([1.0, 1.0], |s| [s[0] * 0.01, s[1] * 0.01]);
    let rot0 = rot_p.and_then(static_f32).unwrap_or(0.0);
    let op0 = (op_p.and_then(static_f32).unwrap_or(100.0) * 0.01).clamp(0.0, 1.0);

    if let Some(mut keys) = pos_p.and_then(|p| anim_keys(p, ctx, |v| v.as_vec2(0.0))) {
        for k in &mut keys {
            k.value[0] -= pos0[0];
            k.value[1] -= pos0[1];
        }
        push_lottie_track(ctx, target_id, VectorTrackChannel::Translate(keys));
    }

    let has_rot_anim = rot_p
        .and_then(|r| anim_keys(r, ctx, ScalarOrVec::first))
        .map(|keys| {
            push_lottie_track(
                ctx,
                target_id,
                VectorTrackChannel::Rotate {
                    pivot: anchor,
                    keys,
                },
            );
        })
        .is_some();

    let has_scale_anim = scale_p
        .and_then(|s| {
            anim_keys(s, ctx, |v| {
                v.as_vec2(100.0).map(|p| [p[0] * 0.01, p[1] * 0.01])
            })
        })
        .map(|keys| {
            push_lottie_track(
                ctx,
                target_id,
                VectorTrackChannel::Scale {
                    pivot: anchor,
                    keys,
                },
            );
        })
        .is_some();

    if let Some(op_keys) =
        op_p.and_then(|o| anim_keys(o, ctx, |v| Some((v.first()? * 0.01).clamp(0.0, 1.0))))
    {
        push_lottie_track(ctx, target_id, VectorTrackChannel::Opacity(op_keys));
    }

    // Compose static base: translate(pos0 - anchor) * [static rot around anchor] * [static scale around anchor].
    let mut tf = Affine2d::translate(pos0[0] - anchor[0], pos0[1] - anchor[1]);
    if !has_rot_anim && rot0.abs() > 1.0e-5 {
        tf = tf.pre_concat(Affine2d::rotate_around_deg(rot0, anchor[0], anchor[1]));
    }
    if !has_scale_anim && ((scale0[0] - 1.0).abs() > 1.0e-5 || (scale0[1] - 1.0).abs() > 1.0e-5) {
        tf = tf.pre_concat(Affine2d::scale_around(
            scale0[0], scale0[1], anchor[0], anchor[1],
        ));
    }
    (tf, op0)
}

fn push_lottie_track(ctx: &mut LottieBuildCtx, target_id: &str, channel: VectorTrackChannel) {
    ctx.tracks.push(
        VectorTrack::new(target_id, ctx.duration_secs, channel).with_repeat(TrackRepeat::Once),
    );
}

fn handle_ease(out_h: Option<&LottieHandle>, in_h: Option<&LottieHandle>, hold: u8) -> EaseCurve {
    if hold != 0 {
        return EaseCurve::Step;
    }
    let (Some(o), Some(i)) = (out_h, in_h) else {
        return EaseCurve::Linear;
    };
    let (Some(x1), Some(y1), Some(x2), Some(y2)) =
        (o.x.first(), o.y.first(), i.x.first(), i.y.first())
    else {
        return EaseCurve::Linear;
    };
    EaseCurve::Bezier(CubicBezier::new(
        x1.clamp(0.0, 1.0),
        y1,
        x2.clamp(0.0, 1.0),
        y2,
    ))
}

fn static_f32(prop: &LottieValueProp) -> Option<f32> {
    match &prop.k {
        LottiePropData::Static(v) => v.first(),
        LottiePropData::Keyframes(kfs) => kfs.first()?.s.as_ref()?.first(),
    }
}

fn static_vec2(prop: &LottieValueProp, default_y: f32) -> Option<[f32; 2]> {
    match &prop.k {
        LottiePropData::Static(v) => v.as_vec2(default_y),
        LottiePropData::Keyframes(kfs) => kfs.first()?.s.as_ref()?.as_vec2(default_y),
    }
}

fn static_rgba(prop: &LottieValueProp) -> Option<RgbaColor> {
    match &prop.k {
        LottiePropData::Static(v) => v.as_rgba(),
        LottiePropData::Keyframes(kfs) => kfs.first()?.s.as_ref()?.as_rgba(),
    }
}

fn anim_keys<T: Clone>(
    prop: &LottieValueProp,
    ctx: &LottieBuildCtx,
    extract: impl Fn(&ScalarOrVec) -> Option<T>,
) -> Option<Vec<VectorKeyframe<T>>> {
    if prop.a == 0 {
        return None;
    }
    let LottiePropData::Keyframes(kfs) = &prop.k else {
        return None;
    };
    let mut out = Vec::with_capacity(kfs.len());
    let mut pending_end: Option<T> = None;
    for kf in kfs {
        let val =
            kf.s.as_ref()
                .and_then(&extract)
                .or_else(|| pending_end.take());
        if let Some(ref e) = kf.e {
            pending_end = extract(e);
        }
        if let Some(v) = val {
            out.push(VectorKeyframe {
                offset: ctx.frame_to_offset(kf.t),
                value: v,
                ease: handle_ease(kf.o.as_ref(), kf.i.as_ref(), kf.h),
            });
        }
    }
    (out.len() >= 2).then_some(out)
}

fn extract_morph_keys(
    kfs: &[LottieShapeKeyframe],
    ctx: &LottieBuildCtx,
) -> Vec<VectorKeyframe<VectorPath>> {
    let mut out = Vec::with_capacity(kfs.len());
    let mut pending_end: Option<VectorPath> = None;
    for kf in kfs {
        let val =
            kf.s.as_ref()
                .and_then(OneOrManyBezier::first_path)
                .or_else(|| pending_end.take());
        if let Some(ref e) = kf.e {
            pending_end = e.first_path();
        }
        if let Some(path) = val {
            out.push(VectorKeyframe {
                offset: ctx.frame_to_offset(kf.t),
                value: path,
                ease: handle_ease(kf.o.as_ref(), kf.i.as_ref(), kf.h),
            });
        }
    }
    out
}
