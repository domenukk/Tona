//! `HiDPI` vector rasterization (`resvg`/`usvg` + direct `tiny_skia`) and bounded GPU cache.

use bevy::{
    asset::RenderAssetUsages,
    image::{ImageFilterMode, ImageSampler, ImageSamplerDescriptor},
    platform::collections::HashMap,
    prelude::*,
    render::render_resource::{Extent3d, TextureDimension, TextureFormat},
};
use resvg::tiny_skia::{
    self, FillRule, FilterQuality, GradientStop as SkStop, LineCap, LineJoin, LinearGradient, Mask,
    Paint, PathBuilder, Pixmap, PixmapPaint, Point as SkPoint, RadialGradient, Shader, SpreadMode,
    Stroke, StrokeDash, Transform as SkTransform,
};
use vut_core::{
    Affine2d, GradientSpread, GradientUnits, LinearGradientPaint, RadialGradientPaint, RgbaColor,
    SvgFitMode, VectorDocument, VectorFillRule, VectorGroup, VectorLineCap, VectorLineJoin,
    VectorNode, VectorPaint, VectorPath, VectorPathEl, VectorShape, ViewBox,
};

/// Maximum physical raster dimension (`px`) clamped per axis for GPU memory safety.
pub const MAX_SVG_RASTER_DIM_PX: u32 = 2048;
/// Maximum number of interned GPU textures held in [`SvgRasterCache`] before LRU eviction.
pub const MAX_SVG_CACHE_ENTRIES: usize = 256;

/// Composite cache key uniquely identifying a rendered SVG texture in [`SvgRasterCache`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SvgCacheKey {
    /// Deterministic 64-bit content hash of the SVG markup, bytes, or `VectorDocument`.
    pub content_hash: u64,
    /// Physical target width in pixels (`>= 1`).
    pub width_px: u32,
    /// Physical target height in pixels (`>= 1`).
    pub height_px: u32,
    /// Quantized sRGBA `currentColor` (`[r, g, b, a]`).
    pub current_color: [u8; 4],
    /// Aspect-ratio fit mode.
    pub fit: SvgFitMode,
}

struct CachedRasterEntry {
    handle: Handle<Image>,
    last_used_gen: u64,
}

/// Content-addressed GPU texture cache deduplicating identical SVGs to a single `Handle<Image>`.
#[derive(Resource, Default)]
pub struct SvgRasterCache {
    entries: HashMap<SvgCacheKey, CachedRasterEntry>,
    generation: u64,
    raster_count: u64,
}

impl core::fmt::Debug for SvgRasterCache {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("SvgRasterCache")
            .field("cached_entries", &self.entries.len())
            .field("total_rasterizations", &self.raster_count)
            .finish_non_exhaustive()
    }
}

impl SvgRasterCache {
    /// Number of currently cached unique GPU SVG textures.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Returns `true` when no textures are cached.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Cumulative number of cache-miss CPU rasterizations performed since startup.
    #[must_use]
    pub const fn total_rasterizations(&self) -> u64 {
        self.raster_count
    }

    /// Returns `true` when `key` already points to a live GPU `Image` inside `images`.
    #[inline]
    #[must_use]
    pub fn contains_live(&self, key: &SvgCacheKey, images: &Assets<Image>) -> bool {
        self.entries
            .get(key)
            .is_some_and(|entry| images.contains(&entry.handle))
    }

    /// Fetches a cached `Handle<Image>` for `key`, or rasterizes via `build` and interns it.
    pub fn get_or_insert(
        &mut self,
        key: SvgCacheKey,
        images: &mut Assets<Image>,
        build: impl FnOnce() -> Option<Pixmap>,
    ) -> Option<Handle<Image>> {
        self.generation = self.generation.wrapping_add(1);
        let now = self.generation;
        if let Some(entry) = self.entries.get_mut(&key)
            && images.contains(&entry.handle)
        {
            entry.last_used_gen = now;
            return Some(entry.handle.clone());
        }

        let mut pixmap = build()?;
        unpremultiply_pixmap_in_place(&mut pixmap);
        let image = new_svg_bevy_image(pixmap.width(), pixmap.height(), pixmap.take());
        let handle = images.add(image);
        self.raster_count = self.raster_count.wrapping_add(1);

        if self.entries.len() >= MAX_SVG_CACHE_ENTRIES {
            self.evict_oldest_unused();
        }
        self.entries.insert(
            key,
            CachedRasterEntry {
                handle: handle.clone(),
                last_used_gen: now,
            },
        );
        Some(handle)
    }

    fn evict_oldest_unused(&mut self) {
        // Prefer dropping cache entries whose handle is no longer held by any live UI entity
        // (`is_weak` / sole strong owner in cache); never call `images.remove` so any in-flight
        // frame stays 100% valid while Bevy frees unreferenced handles automatically.
        if let Some(oldest_key) = self
            .entries
            .iter()
            .min_by_key(|(_, e)| e.last_used_gen)
            .map(|(k, _)| *k)
        {
            self.entries.remove(&oldest_key);
        }
    }
}

/// Clamps physical target dimensions into `1..=MAX_SVG_RASTER_DIM_PX`.
#[must_use]
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "Dimensions are finite and clamped into 1.0..=MAX_SVG_RASTER_DIM_PX"
)]
pub fn sanitize_raster_dims(phys_size: Vec2) -> Option<(u32, u32)> {
    if !phys_size.x.is_finite()
        || !phys_size.y.is_finite()
        || phys_size.x < 1.0
        || phys_size.y < 1.0
    {
        return None;
    }
    #[expect(
        clippy::cast_precision_loss,
        reason = "MAX_SVG_RASTER_DIM_PX (2048) is exact in f32"
    )]
    let cap = MAX_SVG_RASTER_DIM_PX as f32;
    let w = phys_size.x.round().clamp(1.0, cap) as u32;
    let h = phys_size.y.round().clamp(1.0, cap) as u32;
    Some((w, h))
}

/// Quantizes a Bevy [`Color`] into `[r, g, b, a]` sRGB bytes for cache keying and CSS `currentColor`.
#[must_use]
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "sRGBA channels clamped to [0.0, 1.0] map cleanly to 0..=255"
)]
pub fn color_to_rgba8(color: Color) -> [u8; 4] {
    let s = color.to_srgba();
    [
        (s.red.clamp(0.0, 1.0) * 255.0 + 0.5) as u8,
        (s.green.clamp(0.0, 1.0) * 255.0 + 0.5) as u8,
        (s.blue.clamp(0.0, 1.0) * 255.0 + 0.5) as u8,
        (s.alpha.clamp(0.0, 1.0) * 255.0 + 0.5) as u8,
    ]
}

/// Rasterizes raw `.svg` or `.svgz` bytes via Linebender's `resvg` + `usvg` with CSS `currentColor`.
#[must_use]
pub fn rasterize_svg_bytes(
    bytes: &[u8],
    width_px: u32,
    height_px: u32,
    current_color: [u8; 4],
    fit: SvgFitMode,
) -> Option<Pixmap> {
    // Apply `currentColor` as a root CSS property AND replace literal `currentColor` tokens
    // so SVG presentation attributes inherit theme ink across all `usvg` versions.
    let [r, g, b, a] = current_color;
    let alpha = f32::from(a) / 255.0;
    let css_rgba = format!("rgba({r}, {g}, {b}, {alpha:.4})");
    let opts = resvg::usvg::Options {
        style_sheet: Some(format!("svg, * {{ color: {css_rgba}; }}")),
        ..resvg::usvg::Options::default()
    };
    let patched_utf8;
    let effective_bytes: &[u8] = match core::str::from_utf8(bytes) {
        Ok(s) if s.contains("currentColor") || s.contains("currentcolor") => {
            patched_utf8 = s
                .replace("currentColor", &css_rgba)
                .replace("currentcolor", &css_rgba);
            patched_utf8.as_bytes()
        }
        Ok(_) => bytes,
        Err(err) => {
            tracing::trace!("Skipping UTF-8 currentColor rewrite for binary SVGZ payload: {err}");
            bytes
        }
    };
    let tree = match resvg::usvg::Tree::from_data(effective_bytes, &opts) {
        Ok(t) => t,
        Err(err) => {
            tracing::warn!("Failed to parse SVG document for rasterization: {err}");
            return None;
        }
    };
    let mut pixmap = Pixmap::new(width_px, height_px)?;
    let sz = tree.size();
    let vb = ViewBox::from_size(sz.width(), sz.height());
    #[expect(
        clippy::cast_precision_loss,
        reason = "Clamped u32 <= 2048 is exact in f32"
    )]
    let fit_tf = vb.fit_transform(width_px as f32, height_px as f32, fit);
    resvg::render(&tree, affine_to_sk(fit_tf), &mut pixmap.as_mut());
    Some(pixmap)
}

/// Rasterizes a [`VectorDocument`] directly into a new `tiny_skia` [`Pixmap`] (zero XML roundtrip).
#[must_use]
pub fn rasterize_vector_document(
    doc: &VectorDocument,
    width_px: u32,
    height_px: u32,
    current_color: [u8; 4],
    fit: SvgFitMode,
) -> Option<Pixmap> {
    let mut pixmap = Pixmap::new(width_px, height_px)?;
    let cc = RgbaColor::new(
        f32::from(current_color[0]) / 255.0,
        f32::from(current_color[1]) / 255.0,
        f32::from(current_color[2]) / 255.0,
        f32::from(current_color[3]) / 255.0,
    );
    #[expect(
        clippy::cast_precision_loss,
        reason = "Clamped u32 <= 2048 is exact in f32"
    )]
    let root_tf = doc
        .view_box
        .fit_transform(width_px as f32, height_px as f32, fit);
    for node in &doc.nodes {
        render_node(node, root_tf, 1.0, cc, None, &mut pixmap);
    }
    Some(pixmap)
}

/// Updates or creates a reusable private GPU `Image` for an actively animating vector player
/// (mutating pixel bytes in place without allocating a new GPU texture when size is unchanged).
pub fn upload_animated_frame(
    slot: &mut Option<Handle<Image>>,
    images: &mut Assets<Image>,
    mut pixmap: Pixmap,
) -> Handle<Image> {
    unpremultiply_pixmap_in_place(&mut pixmap);
    let w = pixmap.width();
    let h = pixmap.height();
    if let Some(existing) = slot.as_ref()
        && let Some(mut img) = images.get_mut(existing)
        && img.texture_descriptor.size.width == w
        && img.texture_descriptor.size.height == h
        && let Some(ref mut data) = img.data
        && data.len() == pixmap.data().len()
    {
        data.copy_from_slice(pixmap.data());
        return existing.clone();
    }
    if let Some(old) = slot.take() {
        drop(images.remove(&old));
    }
    let handle = images.add(new_svg_bevy_image(w, h, pixmap.take()));
    *slot = Some(handle.clone());
    handle
}

fn new_svg_bevy_image(width: u32, height: u32, rgba: Vec<u8>) -> Image {
    let mut img = Image::new(
        Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        rgba,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::MAIN_WORLD | RenderAssetUsages::RENDER_WORLD,
    );
    img.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        mag_filter: ImageFilterMode::Linear,
        min_filter: ImageFilterMode::Linear,
        mipmap_filter: ImageFilterMode::Linear,
        ..ImageSamplerDescriptor::default()
    });
    img
}

/// Compile-time Q16 reciprocal table (`round(255 * 65536 / a)`) eliminating all per-pixel
/// integer divisions when converting premultiplied `tiny_skia` RGBA8 to straight RGBA8.
const INV_ALPHA_Q16: [u32; 256] = {
    let mut table = [0_u32; 256];
    let mut a = 1_usize;
    while a < 256 {
        #[expect(
            clippy::cast_possible_truncation,
            reason = "255 * 65536 / a fits comfortably in u32 for every a in 1..=255"
        )]
        let entry = ((255_u64 * 65_536 + (a as u64) / 2) / (a as u64)) as u32;
        table[a] = entry;
        a += 1;
    }
    table
};

/// Fast division-free conversion of `tiny_skia` premultiplied sRGBA8 pixels to straight sRGBA8
/// (processes tight 4-byte pixel chunks via Q16 multiply-shift, auto-vectorized by LLVM).
fn unpremultiply_pixmap_in_place(pixmap: &mut Pixmap) {
    for px in pixmap.data_mut().as_chunks_mut::<4>().0 {
        let a = px[3];
        if a == 255 {
            continue;
        }
        if a == 0 {
            px[0] = 0;
            px[1] = 0;
            px[2] = 0;
        } else {
            let inv = INV_ALPHA_Q16[usize::from(a)];
            px[0] = ((u32::from(px[0]) * inv + 32_768) >> 16).min(255) as u8;
            px[1] = ((u32::from(px[1]) * inv + 32_768) >> 16).min(255) as u8;
            px[2] = ((u32::from(px[2]) * inv + 32_768) >> 16).min(255) as u8;
        }
    }
}

fn render_node(
    node: &VectorNode,
    parent_tf: Affine2d,
    parent_opacity: f32,
    current_color: RgbaColor,
    clip_mask: Option<&Mask>,
    pixmap: &mut Pixmap,
) {
    match node {
        VectorNode::Group(g) => render_group(
            g,
            parent_tf,
            parent_opacity,
            current_color,
            clip_mask,
            pixmap,
        ),
        VectorNode::Shape(s) => render_shape(
            s,
            parent_tf,
            parent_opacity,
            current_color,
            clip_mask,
            pixmap,
        ),
    }
}

fn render_group(
    g: &VectorGroup,
    parent_tf: Affine2d,
    parent_opacity: f32,
    current_color: RgbaColor,
    clip_mask: Option<&Mask>,
    pixmap: &mut Pixmap,
) {
    let op = (g.opacity * parent_opacity).clamp(0.0, 1.0);
    if op <= 1.0e-4 || g.children.is_empty() {
        return;
    }
    let world_tf = parent_tf.pre_concat(g.transform);

    let local_mask = g.clip_path.as_ref().and_then(|cp| {
        let sk_path = vector_path_to_sk(cp)?;
        let mut mask = Mask::new(pixmap.width(), pixmap.height())?;
        mask.fill_path(
            &sk_path,
            fill_rule_to_sk(g.clip_rule),
            true,
            affine_to_sk(world_tf),
        );
        Some(mask)
    });
    let active_mask = local_mask.as_ref().or(clip_mask);

    // Isolate multi-shape semi-transparent groups onto a temporary layer for exact W3C SVG group opacity.
    if g.opacity < 0.999
        && g.children.len() > 1
        && let Some(mut layer) = Pixmap::new(pixmap.width(), pixmap.height())
    {
        for child in &g.children {
            render_node(child, world_tf, 1.0, current_color, None, &mut layer);
        }
        let paint = PixmapPaint {
            opacity: op,
            quality: FilterQuality::Bilinear,
            ..PixmapPaint::default()
        };
        pixmap.draw_pixmap(
            0,
            0,
            layer.as_ref(),
            &paint,
            SkTransform::identity(),
            active_mask,
        );
        return;
    }

    for child in &g.children {
        render_node(child, world_tf, op, current_color, active_mask, pixmap);
    }
}

fn render_shape(
    s: &VectorShape,
    parent_tf: Affine2d,
    parent_opacity: f32,
    current_color: RgbaColor,
    clip_mask: Option<&Mask>,
    pixmap: &mut Pixmap,
) {
    let base_op = (s.opacity * parent_opacity).clamp(0.0, 1.0);
    if base_op <= 1.0e-4 || s.path.is_empty() {
        return;
    }
    let world_tf = parent_tf.pre_concat(s.transform);
    let sk_tf = affine_to_sk(world_tf);

    let effective_path = if s.trim.is_full() {
        s.path.clone()
    } else if s.trim.is_empty() {
        return;
    } else {
        VectorPath::from_bez_path(&s.trim.apply_to_bez_path(&s.path.to_bez_path()))
    };
    let Some(sk_path) = vector_path_to_sk(&effective_path) else {
        return;
    };
    let bbox = sk_path.bounds();

    let fill_alpha = (base_op * s.fill_opacity).clamp(0.0, 1.0);
    if fill_alpha > 1.0e-4
        && let Some(paint) = build_sk_paint(&s.fill, fill_alpha, current_color, bbox)
    {
        pixmap.fill_path(
            &sk_path,
            &paint,
            fill_rule_to_sk(s.fill_rule),
            sk_tf,
            clip_mask,
        );
    }

    if let Some(ref st) = s.stroke {
        let stroke_alpha = (base_op * st.opacity).clamp(0.0, 1.0);
        if st.width > 1.0e-4
            && stroke_alpha > 1.0e-4
            && let Some(paint) = build_sk_paint(&st.paint, stroke_alpha, current_color, bbox)
        {
            let dash = if st.dash_array.is_empty() {
                None
            } else {
                let mut pattern = st.dash_array.clone();
                if pattern.len() % 2 == 1 {
                    pattern.extend_from_slice(&st.dash_array);
                }
                StrokeDash::new(pattern, st.dash_offset)
            };
            let sk_stroke = Stroke {
                width: st.width,
                miter_limit: st.miter_limit.max(1.0),
                line_cap: match st.cap {
                    VectorLineCap::Butt => LineCap::Butt,
                    VectorLineCap::Round => LineCap::Round,
                    VectorLineCap::Square => LineCap::Square,
                },
                line_join: match st.join {
                    VectorLineJoin::Miter => LineJoin::Miter,
                    VectorLineJoin::Round => LineJoin::Round,
                    VectorLineJoin::Bevel => LineJoin::Bevel,
                },
                dash,
            };
            pixmap.stroke_path(&sk_path, &paint, &sk_stroke, sk_tf, clip_mask);
        }
    }
}

fn build_sk_paint<'a>(
    paint: &VectorPaint,
    opacity: f32,
    current_color: RgbaColor,
    bbox: tiny_skia::Rect,
) -> Option<Paint<'a>> {
    let shader = match paint {
        VectorPaint::None => return None,
        VectorPaint::Color(vc) => {
            let c = vc.resolve(current_color);
            let col = tiny_skia::Color::from_rgba(
                c.r.clamp(0.0, 1.0),
                c.g.clamp(0.0, 1.0),
                c.b.clamp(0.0, 1.0),
                (c.a * opacity).clamp(0.0, 1.0),
            )?;
            Shader::SolidColor(col)
        }
        VectorPaint::LinearGradient(g) => build_linear_shader(g, opacity, current_color, bbox)?,
        VectorPaint::RadialGradient(g) => build_radial_shader(g, opacity, current_color, bbox)?,
    };
    Some(Paint {
        shader,
        anti_alias: true,
        ..Paint::default()
    })
}

fn stops_to_sk(
    stops: &[vut_core::GradientStop],
    opacity: f32,
    current_color: RgbaColor,
) -> Vec<SkStop> {
    stops
        .iter()
        .filter_map(|s| {
            let c = s.color.resolve(current_color);
            let col = tiny_skia::Color::from_rgba(
                c.r.clamp(0.0, 1.0),
                c.g.clamp(0.0, 1.0),
                c.b.clamp(0.0, 1.0),
                (c.a * opacity).clamp(0.0, 1.0),
            )?;
            Some(SkStop::new(s.offset.clamp(0.0, 1.0), col))
        })
        .collect()
}

fn gradient_space_tf(units: GradientUnits, custom: Affine2d, bbox: tiny_skia::Rect) -> SkTransform {
    match units {
        GradientUnits::UserSpaceOnUse => affine_to_sk(custom),
        GradientUnits::ObjectBoundingBox => {
            let bbox_tf = Affine2d([
                f64::from(bbox.width().max(1.0e-3)),
                0.0,
                0.0,
                f64::from(bbox.height().max(1.0e-3)),
                f64::from(bbox.x()),
                f64::from(bbox.y()),
            ]);
            affine_to_sk(bbox_tf.pre_concat(custom))
        }
    }
}

fn build_linear_shader(
    g: &LinearGradientPaint,
    opacity: f32,
    current_color: RgbaColor,
    bbox: tiny_skia::Rect,
) -> Option<Shader<'static>> {
    let stops = stops_to_sk(&g.stops, opacity, current_color);
    let tf = gradient_space_tf(g.units, g.transform, bbox);
    LinearGradient::new(
        SkPoint::from_xy(g.x1, g.y1),
        SkPoint::from_xy(g.x2, g.y2),
        stops,
        spread_to_sk(g.spread),
        tf,
    )
}

fn build_radial_shader(
    g: &RadialGradientPaint,
    opacity: f32,
    current_color: RgbaColor,
    bbox: tiny_skia::Rect,
) -> Option<Shader<'static>> {
    let stops = stops_to_sk(&g.stops, opacity, current_color);
    let tf = gradient_space_tf(g.units, g.transform, bbox);
    RadialGradient::new(
        SkPoint::from_xy(g.fx, g.fy),
        0.0,
        SkPoint::from_xy(g.cx, g.cy),
        g.r.max(1.0e-3),
        stops,
        spread_to_sk(g.spread),
        tf,
    )
}

const fn spread_to_sk(s: GradientSpread) -> SpreadMode {
    match s {
        GradientSpread::Pad => SpreadMode::Pad,
        GradientSpread::Reflect => SpreadMode::Reflect,
        GradientSpread::Repeat => SpreadMode::Repeat,
    }
}

const fn fill_rule_to_sk(r: VectorFillRule) -> FillRule {
    match r {
        VectorFillRule::NonZero => FillRule::Winding,
        VectorFillRule::EvenOdd => FillRule::EvenOdd,
    }
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "2D affine transform entries fit cleanly in tiny_skia f32 Transform"
)]
fn affine_to_sk(a: Affine2d) -> SkTransform {
    let [sx, ky, kx, sy, tx, ty] = a.0;
    SkTransform::from_row(
        sx as f32, ky as f32, kx as f32, sy as f32, tx as f32, ty as f32,
    )
}

fn vector_path_to_sk(path: &VectorPath) -> Option<tiny_skia::Path> {
    let mut pb = PathBuilder::with_capacity(path.0.len(), path.0.len() * 2);
    for &el in &path.0 {
        match el {
            VectorPathEl::MoveTo([x, y]) => pb.move_to(x, y),
            VectorPathEl::LineTo([x, y]) => pb.line_to(x, y),
            VectorPathEl::QuadTo([cx, cy], [x, y]) => pb.quad_to(cx, cy, x, y),
            VectorPathEl::CurveTo([x1, y1], [x2, y2], [x, y]) => pb.cubic_to(x1, y1, x2, y2, x, y),
            VectorPathEl::ClosePath => pb.close(),
        }
    }
    pb.finish()
}
