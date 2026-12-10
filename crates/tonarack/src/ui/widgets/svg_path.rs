//! Zero-dependency SVG path (`d="..."`) parser and high-resolution rasterizer.
//!
//! Renders per-module vector icons for the module browser list and minimap.

use std::{collections::HashMap, fmt};

use bevy::{
    asset::RenderAssetUsages,
    prelude::*,
    render::render_resource::{Extent3d, TextureDimension, TextureFormat},
    ui::FocusPolicy,
};

/// Standard square SVG viewBox side length (`0 0 24 24`) used by all node module icons.
pub const MODULE_ICON_VIEWBOX: f32 = 24.0;
/// High-resolution texture dimension (`128×128` RGBA8) keeping module icons crisp at 2× `HiDPI` and 4× zoom.
pub const MODULE_ICON_TEX_SIZE: u32 = 128;
/// Stroke width in `24×24` viewBox coordinates for crisp legibility at both list (`24–32 px`) and minimap (`10–18 px`) sizes.
pub const MODULE_ICON_STROKE_WIDTH: f32 = 1.7;
/// Maximum newly rasterized module SVG textures per frame to guarantee zero hitching when opening the full module list.
pub const MAX_MODULE_ICONS_PER_FRAME: usize = 24;
/// Subdivisions used when flattening cubic/quadratic Bézier segments into polylines.
const CURVE_SUBDIVISIONS: usize = 14;
/// Subdivisions per quarter-turn when flattening elliptical arcs into polylines.
const ARC_SUBDIVISIONS_PER_QUADRANT: usize = 8;
/// Minimum radius threshold below which an SVG arc degenerates to a straight line segment.
const ARC_MIN_RADIUS_EPS: f32 = 1e-4;
/// Margin (in viewBox units) added around segment AABBs during analytical SDF rasterization.
const AABB_AA_PAD_PX: f32 = 1.5;

/// Flattened line segment in `0..=24` SVG viewBox coordinates.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SvgSegment {
    pub start: Vec2,
    pub end: Vec2,
}

/// Errors returned when parsing or validating an SVG path `d` attribute string.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SvgPathError {
    EmptyPath,
    UnknownCommand(char),
    UnexpectedEndOfInput,
    InvalidNumber(String),
    InvalidArcFlag(char),
    MissingInitialMove,
    NonFiniteCoordinate,
}

impl fmt::Display for SvgPathError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyPath => write!(f, "SVG path produced zero drawable segments"),
            Self::UnknownCommand(ch) => write!(f, "Unsupported SVG path command '{ch}'"),
            Self::UnexpectedEndOfInput => write!(f, "Unexpected end of SVG path parameters"),
            Self::InvalidNumber(tok) => write!(f, "Invalid SVG coordinate number '{tok}'"),
            Self::InvalidArcFlag(ch) => write!(f, "Expected SVG arc flag '0' or '1', found '{ch}'"),
            Self::MissingInitialMove => write!(f, "SVG path must begin with an 'M'/'m' command"),
            Self::NonFiniteCoordinate => write!(f, "SVG path contains non-finite coordinate"),
        }
    }
}

impl std::error::Error for SvgPathError {}

struct PathCursor<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> PathCursor<'a> {
    const fn new(src: &'a str) -> Self {
        Self {
            bytes: src.as_bytes(),
            pos: 0,
        }
    }

    const fn skip_separators(&mut self) {
        while self.pos < self.bytes.len()
            && matches!(self.bytes[self.pos], b' ' | b'\t' | b'\n' | b'\r' | b',')
        {
            self.pos += 1;
        }
    }

    fn peek(&mut self) -> Option<u8> {
        self.skip_separators();
        self.bytes.get(self.pos).copied()
    }

    fn next_is_number(&mut self) -> bool {
        self.peek()
            .is_some_and(|b| b.is_ascii_digit() || matches!(b, b'+' | b'-' | b'.'))
    }

    fn read_number(&mut self) -> Result<f32, SvgPathError> {
        self.skip_separators();
        let start = self.pos;
        if start >= self.bytes.len() {
            return Err(SvgPathError::UnexpectedEndOfInput);
        }
        if matches!(self.bytes[self.pos], b'+' | b'-') {
            self.pos += 1;
        }
        let mut saw_digit = false;
        while self.pos < self.bytes.len() && self.bytes[self.pos].is_ascii_digit() {
            saw_digit = true;
            self.pos += 1;
        }
        if self.pos < self.bytes.len() && self.bytes[self.pos] == b'.' {
            self.pos += 1;
            while self.pos < self.bytes.len() && self.bytes[self.pos].is_ascii_digit() {
                saw_digit = true;
                self.pos += 1;
            }
        }
        if !saw_digit {
            let bad = String::from_utf8_lossy(&self.bytes[start..self.pos.min(start + 8)]);
            return Err(SvgPathError::InvalidNumber(bad.into_owned()));
        }
        if self.pos < self.bytes.len() && matches!(self.bytes[self.pos], b'e' | b'E') {
            let exp_start = self.pos;
            self.pos += 1;
            if self.pos < self.bytes.len() && matches!(self.bytes[self.pos], b'+' | b'-') {
                self.pos += 1;
            }
            let mut exp_digits = false;
            while self.pos < self.bytes.len() && self.bytes[self.pos].is_ascii_digit() {
                exp_digits = true;
                self.pos += 1;
            }
            if !exp_digits {
                self.pos = exp_start;
            }
        }
        let token = std::str::from_utf8(&self.bytes[start..self.pos])
            .map_err(|err| SvgPathError::InvalidNumber(format!("<non-utf8: {err}>")))?;
        let val: f32 = token.parse().map_err(|err| {
            bevy::log::trace!("Invalid SVG path number '{token}': {err}");
            SvgPathError::InvalidNumber(token.to_string())
        })?;
        if !val.is_finite() {
            return Err(SvgPathError::NonFiniteCoordinate);
        }
        Ok(val)
    }

    fn read_flag(&mut self) -> Result<bool, SvgPathError> {
        self.skip_separators();
        let Some(&b) = self.bytes.get(self.pos) else {
            return Err(SvgPathError::UnexpectedEndOfInput);
        };
        self.pos += 1;
        match b {
            b'0' => Ok(false),
            b'1' => Ok(true),
            other => Err(SvgPathError::InvalidArcFlag(other as char)),
        }
    }

    fn read_pair(&mut self) -> Result<Vec2, SvgPathError> {
        let x = self.read_number()?;
        let y = self.read_number()?;
        Ok(Vec2::new(x, y))
    }
}

fn push_cubic(out: &mut Vec<SvgSegment>, p0: Vec2, p1: Vec2, p2: Vec2, p3: Vec2) {
    let mut prev = p0;
    for i in 1..=CURVE_SUBDIVISIONS {
        let t = i as f32 / CURVE_SUBDIVISIONS as f32;
        let mt = 1.0 - t;
        let pt = p0 * (mt * mt * mt)
            + p1 * (3.0 * mt * mt * t)
            + p2 * (3.0 * mt * t * t)
            + p3 * (t * t * t);
        out.push(SvgSegment {
            start: prev,
            end: pt,
        });
        prev = pt;
    }
}

fn push_quadratic(out: &mut Vec<SvgSegment>, p0: Vec2, p1: Vec2, p2: Vec2) {
    let mut prev = p0;
    for i in 1..=CURVE_SUBDIVISIONS {
        let t = i as f32 / CURVE_SUBDIVISIONS as f32;
        let mt = 1.0 - t;
        let pt = p0 * (mt * mt) + p1 * (2.0 * mt * t) + p2 * (t * t);
        out.push(SvgSegment {
            start: prev,
            end: pt,
        });
        prev = pt;
    }
}

fn signed_vec_angle(u: Vec2, v: Vec2) -> f32 {
    let dot = u.dot(v);
    let denom = (u.length() * v.length()).max(1e-8);
    let cos_val = (dot / denom).clamp(-1.0, 1.0);
    let sign = if u.x * v.y - u.y * v.x < 0.0 {
        -1.0
    } else {
        1.0
    };
    sign * cos_val.acos()
}

/// Flattens an SVG 1.1 elliptical arc (`A`/`a`) using the standard Appendix F.6.5 parameterization.
fn push_arc(
    out: &mut Vec<SvgSegment>,
    p0: Vec2,
    radii: Vec2,
    x_rot_deg: f32,
    large_arc: bool,
    sweep: bool,
    p1: Vec2,
) {
    if (p0 - p1).length_squared() < 1e-8 {
        return;
    }
    let mut rx = radii.x.abs();
    let mut ry = radii.y.abs();
    if rx < ARC_MIN_RADIUS_EPS || ry < ARC_MIN_RADIUS_EPS {
        out.push(SvgSegment { start: p0, end: p1 });
        return;
    }

    let phi = x_rot_deg.to_radians();
    let (sin_phi, cos_phi) = phi.sin_cos();
    let mid = (p0 - p1) * 0.5;
    let x1p = cos_phi * mid.x + sin_phi * mid.y;
    let y1p = -sin_phi * mid.x + cos_phi * mid.y;

    let lambda = (x1p * x1p) / (rx * rx) + (y1p * y1p) / (ry * ry);
    if lambda > 1.0 {
        let s = lambda.sqrt();
        rx *= s;
        ry *= s;
    }

    let rx2 = rx * rx;
    let ry2 = ry * ry;
    let x1p2 = x1p * x1p;
    let y1p2 = y1p * y1p;
    let num = (rx2 * ry2 - rx2 * y1p2 - ry2 * x1p2).max(0.0);
    let den = (rx2 * y1p2 + ry2 * x1p2).max(1e-8);
    let coef = (num / den).sqrt() * if large_arc == sweep { -1.0 } else { 1.0 };
    let cxp = coef * (rx * y1p / ry);
    let cyp = coef * (-ry * x1p / rx);

    let center_mid = (p0 + p1) * 0.5;
    let cx = cos_phi * cxp - sin_phi * cyp + center_mid.x;
    let cy = sin_phi * cxp + cos_phi * cyp + center_mid.y;

    let v0 = Vec2::new((x1p - cxp) / rx, (y1p - cyp) / ry);
    let v1 = Vec2::new((-x1p - cxp) / rx, (-y1p - cyp) / ry);
    let theta1 = signed_vec_angle(Vec2::X, v0);
    let mut delta_theta = signed_vec_angle(v0, v1);
    if !sweep && delta_theta > 0.0 {
        delta_theta -= std::f32::consts::TAU;
    } else if sweep && delta_theta < 0.0 {
        delta_theta += std::f32::consts::TAU;
    }

    let steps = ((delta_theta.abs() / std::f32::consts::FRAC_PI_2).ceil() as usize
        * ARC_SUBDIVISIONS_PER_QUADRANT)
        .max(4);
    let mut prev = p0;
    for i in 1..=steps {
        let t = i as f32 / steps as f32;
        let angle = theta1 + delta_theta * t;
        let (sa, ca) = angle.sin_cos();
        let ex = rx * ca;
        let ey = ry * sa;
        let pt = Vec2::new(
            cos_phi * ex - sin_phi * ey + cx,
            sin_phi * ex + cos_phi * ey + cy,
        );
        out.push(SvgSegment {
            start: prev,
            end: pt,
        });
        prev = pt;
    }
}

/// Parses a standard SVG path `d` string (`M/m/L/l/H/h/V/v/C/c/S/s/Q/q/T/t/A/a/Z/z`)
/// into flattened line segments.
///
/// # Errors
/// Returns [`SvgPathError`] if the path is empty, starts without a move command,
/// uses an unsupported command, or contains invalid/non-finite numeric tokens.
pub fn parse_svg_path(d: &str) -> Result<Vec<SvgSegment>, SvgPathError> {
    let mut cur = PathCursor::new(d);
    let mut segments = Vec::new();
    let mut current = Vec2::ZERO;
    let mut subpath_start = Vec2::ZERO;
    let mut last_cubic_ctrl: Option<Vec2> = None;
    let mut last_quad_ctrl: Option<Vec2> = None;
    let mut active_cmd: Option<u8> = None;

    while let Some(b) = cur.peek() {
        let cmd = if b.is_ascii_alphabetic() {
            cur.pos += 1;
            b
        } else if let Some(prev) = active_cmd {
            match prev {
                b'M' => b'L',
                b'm' => b'l',
                other => other,
            }
        } else {
            return Err(SvgPathError::MissingInitialMove);
        };
        active_cmd = Some(cmd);

        match cmd {
            b'M' | b'm' => {
                let rel = cmd == b'm';
                let pt = cur.read_pair()?;
                current = if rel { current + pt } else { pt };
                subpath_start = current;
                last_cubic_ctrl = None;
                last_quad_ctrl = None;
                // Per SVG spec, additional coordinate pairs after M/m are treated as L/l.
                while cur.next_is_number() {
                    let next_pt = cur.read_pair()?;
                    let target = if rel { current + next_pt } else { next_pt };
                    segments.push(SvgSegment {
                        start: current,
                        end: target,
                    });
                    current = target;
                }
            }
            b'L' | b'l' => {
                let rel = cmd == b'l';
                let pt = cur.read_pair()?;
                let target = if rel { current + pt } else { pt };
                segments.push(SvgSegment {
                    start: current,
                    end: target,
                });
                current = target;
                last_cubic_ctrl = None;
                last_quad_ctrl = None;
            }
            b'H' | b'h' => {
                let x = cur.read_number()?;
                let target = Vec2::new(if cmd == b'h' { current.x + x } else { x }, current.y);
                segments.push(SvgSegment {
                    start: current,
                    end: target,
                });
                current = target;
                last_cubic_ctrl = None;
                last_quad_ctrl = None;
            }
            b'V' | b'v' => {
                let y = cur.read_number()?;
                let target = Vec2::new(current.x, if cmd == b'v' { current.y + y } else { y });
                segments.push(SvgSegment {
                    start: current,
                    end: target,
                });
                current = target;
                last_cubic_ctrl = None;
                last_quad_ctrl = None;
            }
            b'C' | b'c' => {
                let rel = cmd == b'c';
                let mut c1 = cur.read_pair()?;
                let mut c2 = cur.read_pair()?;
                let mut end = cur.read_pair()?;
                if rel {
                    c1 += current;
                    c2 += current;
                    end += current;
                }
                push_cubic(&mut segments, current, c1, c2, end);
                current = end;
                last_cubic_ctrl = Some(c2);
                last_quad_ctrl = None;
            }
            b'S' | b's' => {
                let rel = cmd == b's';
                let c1 = last_cubic_ctrl.map_or(current, |prev| current * 2.0 - prev);
                let mut c2 = cur.read_pair()?;
                let mut end = cur.read_pair()?;
                if rel {
                    c2 += current;
                    end += current;
                }
                push_cubic(&mut segments, current, c1, c2, end);
                current = end;
                last_cubic_ctrl = Some(c2);
                last_quad_ctrl = None;
            }
            b'Q' | b'q' => {
                let rel = cmd == b'q';
                let mut ctrl = cur.read_pair()?;
                let mut end = cur.read_pair()?;
                if rel {
                    ctrl += current;
                    end += current;
                }
                push_quadratic(&mut segments, current, ctrl, end);
                current = end;
                last_quad_ctrl = Some(ctrl);
                last_cubic_ctrl = None;
            }
            b'T' | b't' => {
                let rel = cmd == b't';
                let ctrl = last_quad_ctrl.map_or(current, |prev| current * 2.0 - prev);
                let mut end = cur.read_pair()?;
                if rel {
                    end += current;
                }
                push_quadratic(&mut segments, current, ctrl, end);
                current = end;
                last_quad_ctrl = Some(ctrl);
                last_cubic_ctrl = None;
            }
            b'A' | b'a' => {
                let rel = cmd == b'a';
                let radii = cur.read_pair()?;
                let x_rot = cur.read_number()?;
                let large_arc = cur.read_flag()?;
                let sweep = cur.read_flag()?;
                let mut end = cur.read_pair()?;
                if rel {
                    end += current;
                }
                push_arc(&mut segments, current, radii, x_rot, large_arc, sweep, end);
                current = end;
                last_cubic_ctrl = None;
                last_quad_ctrl = None;
            }
            b'Z' | b'z' => {
                if (current - subpath_start).length_squared() > 1e-8 {
                    segments.push(SvgSegment {
                        start: current,
                        end: subpath_start,
                    });
                }
                current = subpath_start;
                last_cubic_ctrl = None;
                last_quad_ctrl = None;
            }
            other => return Err(SvgPathError::UnknownCommand(other as char)),
        }
    }

    if segments.is_empty() {
        return Err(SvgPathError::EmptyPath);
    }
    Ok(segments)
}

#[derive(Clone, Copy)]
struct BakedSegment {
    a: Vec2,
    ba: Vec2,
    inv_ba_len_sq: f32,
    min_x: f32,
    max_x: f32,
    min_y: f32,
    max_y: f32,
}

/// Rasterizes a standard `0 0 24 24` SVG path string into a crisp high-resolution RGBA8 [`Image`]
/// using exact analytical signed-distance anti-aliasing and per-segment AABB rejection.
///
/// # Errors
/// Propagates [`SvgPathError`] if `d` cannot be parsed.
pub fn rasterize_svg_path(
    d: &str,
    tex_size: u32,
    stroke_width: f32,
) -> Result<Image, SvgPathError> {
    let raw_segments = parse_svg_path(d)?;
    let size = tex_size.max(8);
    let px_per_unit = size as f32 / MODULE_ICON_VIEWBOX;
    let unit_per_px = MODULE_ICON_VIEWBOX / size as f32;
    let half_stroke = stroke_width * 0.5;
    let margin = half_stroke + AABB_AA_PAD_PX * unit_per_px;

    let mut global_min = Vec2::splat(f32::MAX);
    let mut global_max = Vec2::splat(f32::MIN);
    let mut baked = Vec::with_capacity(raw_segments.len());

    for seg in raw_segments {
        let ba = seg.end - seg.start;
        let ba_len_sq = ba.length_squared();
        let inv_ba_len_sq = if ba_len_sq > 1e-8 {
            1.0 / ba_len_sq
        } else {
            0.0
        };
        let min_x = seg.start.x.min(seg.end.x) - margin;
        let max_x = seg.start.x.max(seg.end.x) + margin;
        let min_y = seg.start.y.min(seg.end.y) - margin;
        let max_y = seg.start.y.max(seg.end.y) + margin;
        global_min = global_min.min(Vec2::new(min_x, min_y));
        global_max = global_max.max(Vec2::new(max_x, max_y));
        baked.push(BakedSegment {
            a: seg.start,
            ba,
            inv_ba_len_sq,
            min_x,
            max_x,
            min_y,
            max_y,
        });
    }

    let mut bytes = vec![0u8; (size * size * 4) as usize];
    let y_start = ((global_min.y * px_per_unit).floor() as i32).clamp(0, size as i32) as u32;
    let y_end = ((global_max.y * px_per_unit).ceil() as i32).clamp(0, size as i32) as u32;
    let x_start = ((global_min.x * px_per_unit).floor() as i32).clamp(0, size as i32) as u32;
    let x_end = ((global_max.x * px_per_unit).ceil() as i32).clamp(0, size as i32) as u32;

    let cull_dist_sq = margin * margin;

    for py in y_start..y_end {
        let vy = (py as f32 + 0.5) * unit_per_px;
        let row_base = (py * size) as usize;
        for px in x_start..x_end {
            let vx = (px as f32 + 0.5) * unit_per_px;
            let mut min_dist_sq = cull_dist_sq;

            for seg in &baked {
                if vx < seg.min_x || vx > seg.max_x || vy < seg.min_y || vy > seg.max_y {
                    continue;
                }
                let pax = vx - seg.a.x;
                let pay = vy - seg.a.y;
                let h = if seg.inv_ba_len_sq > 0.0 {
                    ((pax * seg.ba.x + pay * seg.ba.y) * seg.inv_ba_len_sq).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let dx = pax - seg.ba.x * h;
                let dy = pay - seg.ba.y * h;
                let d_sq = dx * dx + dy * dy;
                if d_sq < min_dist_sq {
                    min_dist_sq = d_sq;
                }
            }

            if min_dist_sq < cull_dist_sq {
                let sd = min_dist_sq.sqrt() - half_stroke;
                let alpha = (0.5 - sd * px_per_unit).clamp(0.0, 1.0);
                if alpha > 0.0 {
                    let idx = (row_base + px as usize) * 4;
                    bytes[idx] = 255;
                    bytes[idx + 1] = 255;
                    bytes[idx + 2] = 255;
                    bytes[idx + 3] = (alpha * 255.0).round() as u8;
                }
            }
        }
    }

    Ok(Image::new(
        Extent3d {
            width: size,
            height: size,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        bytes,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::default(),
    ))
}

/// Priority hint controlling whether a [`ModuleSvgIcon`] should bypass per-frame raster budgeting.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ModuleSvgIconPriority {
    /// Normal lazy rasterization (budgeted at `MAX_MODULE_ICONS_PER_FRAME` for large module grids).
    #[default]
    Normal,
    /// Hydrate immediately on the current frame (used for compact HUD surfaces like the minimap).
    Immediate,
}

/// Component attached to a UI [`Node`] to display a tinted high-resolution node SVG path icon.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct ModuleSvgIcon {
    /// Standard `0 0 24 24` SVG path (`d="..."`) owned by a [`crate::core::module::TonaRackModule`].
    pub path: &'static str,
    /// Tint color applied to the icon's [`ImageNode`].
    pub color: Color,
    /// Rasterization priority.
    pub priority: ModuleSvgIconPriority,
}

/// Cached `128×128` `Handle<Image>` textures keyed by SVG path string.
#[derive(Resource, Default, Debug)]
pub struct ModuleSvgIconAtlas {
    pub handles: HashMap<&'static str, Handle<Image>>,
}

/// Spawns a UI child node configured to render a high-resolution [`ModuleSvgIcon`].
pub fn spawn_module_svg_icon(
    parent: &mut ChildSpawnerCommands,
    path: &'static str,
    size_px: f32,
    color: Color,
    priority: ModuleSvgIconPriority,
) -> Entity {
    parent
        .spawn((
            Node {
                width: Val::Px(size_px),
                height: Val::Px(size_px),
                flex_shrink: 0.0,
                ..default()
            },
            ModuleSvgIcon {
                path,
                color,
                priority,
            },
            Pickable::IGNORE,
            FocusPolicy::Pass,
        ))
        .id()
}

fn get_or_rasterize_module_icon(
    atlas: &mut ModuleSvgIconAtlas,
    images: &mut Assets<Image>,
    path: &'static str,
    rasterized_this_frame: &mut usize,
    priority: ModuleSvgIconPriority,
) -> Option<Handle<Image>> {
    if let Some(existing) = atlas.handles.get(path) {
        return Some(existing.clone());
    }
    if priority != ModuleSvgIconPriority::Immediate
        && *rasterized_this_frame >= MAX_MODULE_ICONS_PER_FRAME
    {
        return None;
    }
    match rasterize_svg_path(path, MODULE_ICON_TEX_SIZE, MODULE_ICON_STROKE_WIDTH) {
        Ok(img) => {
            *rasterized_this_frame += 1;
            let handle = images.add(img);
            atlas.handles.insert(path, handle.clone());
            Some(handle)
        }
        Err(err) => {
            error!("Failed to rasterize module SVG path '{path}': {err}");
            None
        }
    }
}

fn is_entity_hidden_by_display_none(
    mut entity: Entity,
    q_nodes: &Query<&Node>,
    q_parents: &Query<&ChildOf>,
) -> bool {
    const MAX_ANCESTOR_HOPS: usize = 8;
    for _ in 0..MAX_ANCESTOR_HOPS {
        if let Ok(node) = q_nodes.get(entity)
            && node.display == Display::None
        {
            return true;
        }
        let Ok(parent) = q_parents.get(entity) else {
            break;
        };
        entity = parent.parent();
    }
    false
}

/// Hydrates and synchronizes [`ModuleSvgIcon`] entities into cached high-resolution [`ImageNode`]s.
///
/// Prioritizes visible icons (not nested under a `Display::None` filtered-out card) so filtered
/// module search results always display crisp icons immediately within the per-frame budget.
pub fn hydrate_and_sync_module_svg_icons(
    mut commands: Commands,
    mut atlas: ResMut<ModuleSvgIconAtlas>,
    images: Option<ResMut<Assets<Image>>>,
    q_unhydrated: Query<(Entity, &ModuleSvgIcon), Without<ImageNode>>,
    mut q_changed: Query<(&ModuleSvgIcon, &mut ImageNode), Changed<ModuleSvgIcon>>,
    q_nodes: Query<&Node>,
    q_parents: Query<&ChildOf>,
) {
    let Some(mut images) = images else {
        return;
    };
    let mut rasterized_this_frame = 0usize;

    // First pass: immediate-priority icons (e.g. minimap tiles) and already-cached icons.
    for (entity, icon) in &q_unhydrated {
        if icon.priority != ModuleSvgIconPriority::Immediate
            && !atlas.handles.contains_key(icon.path)
        {
            continue;
        }
        if let Some(handle) = get_or_rasterize_module_icon(
            &mut atlas,
            &mut images,
            icon.path,
            &mut rasterized_this_frame,
            icon.priority,
        ) {
            commands
                .entity(entity)
                .try_insert(ImageNode::new(handle).with_color(icon.color));
        }
    }

    // Second pass: budgeted lazy rasterization strictly for visible (not `Display::None`) icons first.
    for (entity, icon) in &q_unhydrated {
        if icon.priority == ModuleSvgIconPriority::Immediate
            || atlas.handles.contains_key(icon.path)
            || is_entity_hidden_by_display_none(entity, &q_nodes, &q_parents)
        {
            continue;
        }
        if let Some(handle) = get_or_rasterize_module_icon(
            &mut atlas,
            &mut images,
            icon.path,
            &mut rasterized_this_frame,
            icon.priority,
        ) {
            commands
                .entity(entity)
                .try_insert(ImageNode::new(handle).with_color(icon.color));
        } else if rasterized_this_frame >= MAX_MODULE_ICONS_PER_FRAME {
            break;
        }
    }

    // Third pass: fill any remaining frame budget with off-filter icons so clearing search is instant.
    if rasterized_this_frame < MAX_MODULE_ICONS_PER_FRAME {
        for (entity, icon) in &q_unhydrated {
            if icon.priority == ModuleSvgIconPriority::Immediate
                || atlas.handles.contains_key(icon.path)
                || !is_entity_hidden_by_display_none(entity, &q_nodes, &q_parents)
            {
                continue;
            }
            if let Some(handle) = get_or_rasterize_module_icon(
                &mut atlas,
                &mut images,
                icon.path,
                &mut rasterized_this_frame,
                icon.priority,
            ) {
                commands
                    .entity(entity)
                    .try_insert(ImageNode::new(handle).with_color(icon.color));
            } else if rasterized_this_frame >= MAX_MODULE_ICONS_PER_FRAME {
                break;
            }
        }
    }

    for (icon, mut img_node) in &mut q_changed {
        if let Some(handle) = get_or_rasterize_module_icon(
            &mut atlas,
            &mut images,
            icon.path,
            &mut rasterized_this_frame,
            ModuleSvgIconPriority::Immediate,
        ) {
            if img_node.image != handle {
                img_node.image = handle;
            }
            if img_node.color != icon.color {
                img_node.color = icon.color;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_svg_path_supports_all_commands_and_arc_flag_shorthand() {
        let d = "M3 12 L7 6 H11 V18 l2-4 h2 v-2 C16 8 18 8 19 12 S21 16 21 12 Q18 18 14 16 T10 18 A4 4 0 1112 6 a3 3 0 00-4 4 Z";
        let segs = parse_svg_path(d).expect("valid full-feature SVG path must parse");
        assert!(segs.len() > 40, "curves & arcs must flatten into segments");
        for seg in segs {
            assert!(seg.start.is_finite() && seg.end.is_finite());
        }
    }

    #[test]
    fn test_parse_svg_path_rejects_empty_and_malformed_inputs() {
        assert_eq!(parse_svg_path(""), Err(SvgPathError::EmptyPath));
        assert_eq!(parse_svg_path("   "), Err(SvgPathError::EmptyPath));
        assert!(matches!(
            parse_svg_path("10 10"),
            Err(SvgPathError::MissingInitialMove)
        ));
        assert!(matches!(
            parse_svg_path("M 2 2 X 5 5"),
            Err(SvgPathError::UnknownCommand('X'))
        ));
        assert!(matches!(
            parse_svg_path("M 2"),
            Err(SvgPathError::UnexpectedEndOfInput)
        ));
    }

    #[test]
    fn test_rasterize_svg_path_produces_crisp_128px_antialiased_image() {
        let img = rasterize_svg_path(
            "M3 12 C6 4 9 4 12 12 C15 20 18 20 21 12",
            MODULE_ICON_TEX_SIZE,
            MODULE_ICON_STROKE_WIDTH,
        )
        .expect("rasterize sine wave");
        assert_eq!(img.texture_descriptor.size.width, MODULE_ICON_TEX_SIZE);
        assert_eq!(img.texture_descriptor.size.height, MODULE_ICON_TEX_SIZE);

        let data = img.data.as_ref().expect("image pixel buffer");
        let mut solid = 0usize;
        let mut aa_edge = 0usize;
        for px in data.as_chunks::<4>().0 {
            if px[3] >= 240 {
                solid += 1;
            } else if px[3] > 0 {
                aa_edge += 1;
            }
        }
        assert!(solid > 400, "expected substantial stroke fill, got {solid}");
        assert!(
            aa_edge > 100,
            "expected smooth anti-aliased edge pixels, got {aa_edge}"
        );
    }

    #[test]
    fn test_hydrate_and_sync_module_svg_icons_caches_handles_and_respects_budget() {
        let mut app = App::new();
        app.init_resource::<Assets<Image>>();
        app.init_resource::<ModuleSvgIconAtlas>();
        app.add_systems(Update, hydrate_and_sync_module_svg_icons);

        let path = "M4 18 L12 6 L20 18 Z";
        let e1 = app
            .world_mut()
            .spawn((
                Node::default(),
                ModuleSvgIcon {
                    path,
                    color: Color::WHITE,
                    priority: ModuleSvgIconPriority::Immediate,
                },
            ))
            .id();
        let e2 = app
            .world_mut()
            .spawn((
                Node::default(),
                ModuleSvgIcon {
                    path,
                    color: Color::srgb(1.0, 0.3, 0.0),
                    priority: ModuleSvgIconPriority::Normal,
                },
            ))
            .id();

        app.update();

        let img1 = app.world().get::<ImageNode>(e1).expect("e1 hydrated");
        let img2 = app.world().get::<ImageNode>(e2).expect("e2 hydrated");
        assert_eq!(
            img1.image, img2.image,
            "Identical SVG paths must share one cached GPU Image handle"
        );
        assert_eq!(img1.color, Color::WHITE);
        assert_eq!(img2.color, Color::srgb(1.0, 0.3, 0.0));
        assert_eq!(
            app.world().resource::<ModuleSvgIconAtlas>().handles.len(),
            1
        );
    }
}
