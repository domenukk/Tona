//! High-DPI supersampled vector/SVG icon renderer and cache for Bevy UI controls.
//!
//! Rasterizes clean 24×24 SVG vector geometry at 6×6 supersampling into cached
//! `32×32` RGBA8 `Image` handles stored in [`SvgIconAtlas`](crate::ui::widgets::svg_icons::SvgIconAtlas),
//! and attaches tinted [`ImageNode`] components to any UI entity carrying
//! [`SvgIcon`](crate::ui::widgets::svg_icons::SvgIcon).

use std::collections::HashMap;

use bevy::{
    asset::RenderAssetUsages,
    prelude::*,
    render::render_resource::{Extent3d, TextureDimension, TextureFormat},
    ui::FocusPolicy,
};

/// Canonical vector icon kinds used across Tona toolbars, nodes, and HUD controls.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq, Hash, Reflect)]
#[reflect(Component)]
pub enum SvgIconKind {
    /// Piano keyboard icon (white & black keys) for the virtual keyboard toggle button.
    PianoKeys,
    /// IEC standby power symbol (`⏻`) for per-node bypass buttons.
    PowerBypass,
    /// 5-pip die icon for deterministic `[Seed]` parameter randomization.
    DiceSeed,
    /// Horseshoe magnet / quantize grid icon for `[Snap]` parameter quantization.
    MagnetSnap,
    /// Project document / file sheet icon for the `File` menu button.
    DocumentFile,
    /// Undo / edit curved arrow icon for the `Edit` menu button.
    UndoEdit,
    /// Audio folder icon for the `Files` browser toggle button.
    FolderFiles,
    /// Plus-in-rounded-square icon for `+ Module`.
    PlusModule,
    /// Three mixing sliders icon for `Presets`.
    SlidersPresets,
    /// Left chevron arrow (`<`) for BPM decrement.
    ChevronLeft,
    /// Right chevron arrow (`>`) for BPM increment.
    ChevronRight,
    /// Downward chevron arrow for dropdown preset selectors.
    ChevronDown,
    /// Collapse minus/chevron-up icon for expanded node headers.
    CollapseMinus,
    /// Expand plus/chevron-down icon for collapsed node headers.
    ExpandPlus,
    /// Play triangle icon for transport/sequencer play buttons.
    PlayTriangle,
    /// Dual vertical pause bars icon for active transport playback.
    PauseBars,
    /// Solid rounded square icon for transport/sequencer stop state.
    StopSquare,
    /// Rounded dual-arrow loop cycle icon for transport loop toggle.
    LoopArrows,
    /// Crescent moon icon for activating Dark Mode.
    ThemeMoon,
    /// Technical sun icon for returning to Light Mode.
    ThemeSun,
    /// Patch-cable S-curve with dual 3.5mm jack ends for toggling cable view mode.
    CableRoute,
    /// Corner-bracketed marquee selection square for multi-node box select tool.
    SelectBox,
    /// Overlapping module pair icon for node grouping.
    GroupCluster,
    /// Rounded diagonal cross (`×`) for closing drawers, modals, groups, and selection toolbars.
    CloseX,
    /// Magnifying glass icon for search input bars.
    SearchGlass,
    /// Tray and upward arrow icon for uploading local audio or patch files.
    UploadArrow,
    /// Tray and downward arrow icon for downloading presets or audio bounces.
    DownloadArrow,
    /// Vertical 2×3 dot grip icon for drag-resizable drawer edges.
    GripVertical,
    /// Crisp horizontal right arrow (`→`) for signal/conversion indicators (e.g. `Note → Hz`).
    ArrowRight,
    /// Minimal 5-bar audio waveform glyph for sample rows.
    AudioWave,
    /// Question mark inside a clean circle (`?`) for the quick guide & shortcuts modal.
    HelpQuestion,
    /// Outward diagonal corner arrows (`⤢`) for expanding modals or full-stage live keyboard.
    ExpandCorners,
    /// Inward diagonal corner arrows (`⤡`) for restoring default modal or keyboard size.
    ShrinkCorners,
    /// Diagonal corner resize grip for drag-resizable modal windows.
    ResizeCorner,
    /// Smooth 1-cycle sine waveform (`∿`) for oscillators, LFOs, and pad presets.
    WaveSine,
    /// Symmetric triangle waveform for oscillators, LFOs, and pluck presets.
    WaveTriangle,
    /// Rising ramp sawtooth waveform for oscillators, LFOs, and bass/Reese presets.
    WaveSaw,
    /// Bipolar pulse / square waveform for oscillators, LFOs, and lead presets.
    WaveSquare,
    /// Stochastic multi-peak noise / sample-and-hold waveform.
    WaveNoise,
    /// Low-pass filter frequency-response curve with resonant knee.
    FilterLowPass,
    /// Band-pass filter bell frequency-response curve.
    FilterBandPass,
    /// High-pass filter frequency-response curve with resonant knee.
    FilterHighPass,
    /// Band-reject / notch filter frequency-response curve.
    FilterNotch,
    /// Bass kick drum shell and beater icon for drum pads.
    DrumKick,
    /// Snare drum cylinder with snare-wire diagonal for drum pads.
    DrumSnare,
    /// Closed hi-hat twin cymbals on rod for drum pads.
    DrumHatClosed,
    /// Open hi-hat parted cymbals on rod for drum pads.
    DrumHatOpen,
    /// Handclap transient burst icon for drum pads.
    DrumClap,
    /// Rack/floor tom drum shell icon for drum pads.
    DrumTom,
    /// Crash/ride cymbal dome on stand for drum pads.
    DrumCymbal,
    /// Percussion / cowbell / shaker trapezoid icon for drum pads.
    DrumPerc,
    /// 4-point synth / FX accent star for performance pads.
    DrumFx,
    /// Outline 5-point star icon for unfavorited items in the `Files` browser.
    StarOutline,
    /// Solid 5-point star icon for favorited items in the `Files` browser.
    StarFilled,
    /// Rounded diskette / save icon for saving patches and presets.
    SaveFloppy,
    /// Right-curving redo arrow mirroring [`Self::UndoEdit`].
    RedoEdit,
    /// Overlapping dual-card icon for duplicating a module.
    CopyDuplicate,
    /// Opposing horizontal arrows (`⇄`) for replacing a module while preserving wires.
    SwapReplace,
    /// Minimal trash bin icon for deleting modules, wires, or selections.
    TrashDelete,
    /// Four-corner viewfinder frame with center target dot for `Fit Patch` / zoom-to-fit.
    FitFrame,
    /// Two separated module cards for ungrouping a module cluster.
    UngroupCluster,
    /// Padlock / latch silhouette for hands-free keyboard `Hold`.
    PinHold,
    /// Tactile 2×2 rounded-square drum-pad grid icon for `Pads` / `Grid` keyboard modes.
    PadsGrid,
}

impl SvgIconKind {
    /// All icon variants for pre-warming and testing the atlas.
    pub const ALL: [Self; 63] = [
        Self::PianoKeys,
        Self::PowerBypass,
        Self::DiceSeed,
        Self::MagnetSnap,
        Self::DocumentFile,
        Self::UndoEdit,
        Self::FolderFiles,
        Self::PlusModule,
        Self::SlidersPresets,
        Self::ChevronLeft,
        Self::ChevronRight,
        Self::ChevronDown,
        Self::CollapseMinus,
        Self::ExpandPlus,
        Self::PlayTriangle,
        Self::PauseBars,
        Self::StopSquare,
        Self::LoopArrows,
        Self::ThemeMoon,
        Self::ThemeSun,
        Self::CableRoute,
        Self::SelectBox,
        Self::GroupCluster,
        Self::CloseX,
        Self::SearchGlass,
        Self::UploadArrow,
        Self::DownloadArrow,
        Self::GripVertical,
        Self::ArrowRight,
        Self::AudioWave,
        Self::HelpQuestion,
        Self::ExpandCorners,
        Self::ShrinkCorners,
        Self::ResizeCorner,
        Self::WaveSine,
        Self::WaveTriangle,
        Self::WaveSaw,
        Self::WaveSquare,
        Self::WaveNoise,
        Self::FilterLowPass,
        Self::FilterBandPass,
        Self::FilterHighPass,
        Self::FilterNotch,
        Self::DrumKick,
        Self::DrumSnare,
        Self::DrumHatClosed,
        Self::DrumHatOpen,
        Self::DrumClap,
        Self::DrumTom,
        Self::DrumCymbal,
        Self::DrumPerc,
        Self::DrumFx,
        Self::StarOutline,
        Self::StarFilled,
        Self::SaveFloppy,
        Self::RedoEdit,
        Self::CopyDuplicate,
        Self::SwapReplace,
        Self::TrashDelete,
        Self::FitFrame,
        Self::UngroupCluster,
        Self::PinHold,
        Self::PadsGrid,
    ];

    /// Infers a canonical DSP vector icon for common module radio/mode labels (`sine`, `lp`, `oneshot`, etc.).
    #[must_use]
    pub fn from_dsp_option_label(raw: &str) -> Option<Self> {
        let s = raw.trim();
        if s.eq_ignore_ascii_case("sine") || s.eq_ignore_ascii_case("sin") {
            Some(Self::WaveSine)
        } else if s.eq_ignore_ascii_case("triangle") || s.eq_ignore_ascii_case("tri") {
            Some(Self::WaveTriangle)
        } else if s.eq_ignore_ascii_case("saw")
            || s.eq_ignore_ascii_case("sawtooth")
            || s.eq_ignore_ascii_case("ramp")
        {
            Some(Self::WaveSaw)
        } else if s.eq_ignore_ascii_case("square")
            || s.eq_ignore_ascii_case("sqr")
            || s.eq_ignore_ascii_case("pulse")
        {
            Some(Self::WaveSquare)
        } else if s.eq_ignore_ascii_case("noise")
            || s.eq_ignore_ascii_case("s&h")
            || s.eq_ignore_ascii_case("random")
        {
            Some(Self::WaveNoise)
        } else if s.eq_ignore_ascii_case("lp")
            || s.eq_ignore_ascii_case("lowpass")
            || s.eq_ignore_ascii_case("lpf")
        {
            Some(Self::FilterLowPass)
        } else if s.eq_ignore_ascii_case("bp")
            || s.eq_ignore_ascii_case("bandpass")
            || s.eq_ignore_ascii_case("bpf")
        {
            Some(Self::FilterBandPass)
        } else if s.eq_ignore_ascii_case("hp")
            || s.eq_ignore_ascii_case("highpass")
            || s.eq_ignore_ascii_case("hpf")
        {
            Some(Self::FilterHighPass)
        } else if s.eq_ignore_ascii_case("notch") || s.eq_ignore_ascii_case("brf") {
            Some(Self::FilterNotch)
        } else if s.eq_ignore_ascii_case("oneshot") {
            Some(Self::ArrowRight)
        } else if s.eq_ignore_ascii_case("loop") || s.eq_ignore_ascii_case("ahd") {
            Some(Self::LoopArrows)
        } else {
            None
        }
    }
}

/// Component attached to a UI [`Node`] to display a tinted vector icon.
#[derive(Component, Debug, Clone, Copy, Reflect)]
#[reflect(Component)]
pub struct SvgIcon {
    /// Which vector icon to render.
    pub kind: SvgIconKind,
    /// Tint color applied to the icon's `ImageNode`.
    pub color: Color,
}

/// Cached `Handle<Image>` textures for each [`SvgIconKind`].
#[derive(Resource, Default, Debug)]
pub struct SvgIconAtlas {
    pub handles: HashMap<SvgIconKind, Handle<Image>>,
}

/// Texture dimension in pixels for rasterized SVG icons (`64×64`, crisp on 2× `HiDPI` and zoomed UI).
const ICON_TEX_SIZE: u32 = 64;
/// Supersampling grid per pixel (`2 × 2 = 4` subsamples per pixel at 64×64).
const SUPERSAMPLE: u32 = 2;

/// Distance from point `p` to line segment `a..b`.
#[inline]
fn sd_segment(p: Vec2, a: Vec2, b: Vec2) -> f32 {
    let pa = p - a;
    let ba = b - a;
    let h = (pa.dot(ba) / ba.length_squared().max(1e-6)).clamp(0.0, 1.0);
    (pa - ba * h).length()
}

/// Signed distance from point `p` to an axis-aligned rounded box centered at `center` with `half_size` and corner radius `r`.
#[inline]
fn sd_rounded_box(p: Vec2, center: Vec2, half_size: Vec2, r: f32) -> f32 {
    let q = (p - center).abs() - (half_size - Vec2::splat(r));
    q.max(Vec2::ZERO).length() + q.x.max(q.y).min(0.0) - r
}

/// Evaluates the signed distance (negative = inside shape, positive = outside) in `24×24` SVG viewBox coordinates.
#[must_use]
pub fn eval_icon_sdf(kind: SvgIconKind, p: Vec2) -> f32 {
    match kind {
        SvgIconKind::PianoKeys => {
            // Outer rounded keyboard frame (x: 2.2..21.8, y: 4.2..19.8)
            let outer_frame =
                sd_rounded_box(p, Vec2::new(12.0, 12.0), Vec2::new(9.6, 7.6), 2.2).abs() - 1.15;
            // White key dividers at x = 8.6 and x = 15.4
            let div1 = sd_segment(p, Vec2::new(8.6, 11.5), Vec2::new(8.6, 19.2)) - 0.85;
            let div2 = sd_segment(p, Vec2::new(15.4, 11.5), Vec2::new(15.4, 19.2)) - 0.85;
            // Two solid black sharp keys at x = 8.6 and x = 15.4
            let sharp1 = sd_rounded_box(p, Vec2::new(8.6, 8.4), Vec2::new(2.0, 4.0), 0.7);
            let sharp2 = sd_rounded_box(p, Vec2::new(15.4, 8.4), Vec2::new(2.0, 4.0), 0.7);
            outer_frame.min(div1).min(div2).min(sharp1).min(sharp2)
        }
        SvgIconKind::PowerBypass => {
            let center = Vec2::new(12.0, 13.0);
            let rel = p - center;
            let ring = (rel.length() - 6.8).abs() - 1.3;
            let gap_cut = if rel.y < -3.0 && rel.x.abs() < 3.2 {
                3.2 - rel.x.abs()
            } else {
                -10.0
            };
            let arc = ring.max(gap_cut);
            let bar = sd_segment(p, Vec2::new(12.0, 3.5), Vec2::new(12.0, 11.8)) - 1.35;
            arc.min(bar)
        }
        SvgIconKind::DiceSeed => {
            let outline =
                sd_rounded_box(p, Vec2::new(12.0, 12.0), Vec2::new(8.4, 8.4), 2.5).abs() - 1.2;
            let pips = [
                Vec2::new(7.6, 7.6),
                Vec2::new(16.4, 7.6),
                Vec2::new(12.0, 12.0),
                Vec2::new(7.6, 16.4),
                Vec2::new(16.4, 16.4),
            ];
            let mut d = outline;
            for pip in pips {
                d = d.min((p - pip).length() - 1.5);
            }
            d
        }
        SvgIconKind::MagnetSnap => {
            let center = Vec2::new(12.0, 13.5);
            let rel = p - center;
            let u_arc = if rel.y >= 0.0 {
                (rel.length() - 6.2).abs() - 1.4
            } else {
                let left_leg = sd_segment(p, Vec2::new(5.8, 5.2), Vec2::new(5.8, 13.5)) - 1.4;
                let right_leg = sd_segment(p, Vec2::new(18.2, 5.2), Vec2::new(18.2, 13.5)) - 1.4;
                left_leg.min(right_leg)
            };
            let cap_gap = sd_segment(p, Vec2::new(3.5, 8.5), Vec2::new(20.5, 8.5)) - 0.65;
            u_arc.max(-cap_gap)
        }
        SvgIconKind::DocumentFile => {
            let sheet =
                sd_rounded_box(p, Vec2::new(12.0, 12.0), Vec2::new(6.8, 8.4), 1.8).abs() - 1.2;
            let line1 = sd_segment(p, Vec2::new(8.4, 9.0), Vec2::new(14.2, 9.0)) - 1.05;
            let line2 = sd_segment(p, Vec2::new(8.4, 13.2), Vec2::new(15.6, 13.2)) - 1.05;
            let line3 = sd_segment(p, Vec2::new(8.4, 17.0), Vec2::new(13.0, 17.0)) - 1.05;
            sheet.min(line1).min(line2).min(line3)
        }
        SvgIconKind::UndoEdit => {
            // Crisp undo / edit curved arrow
            let top_bar = sd_segment(p, Vec2::new(6.0, 9.0), Vec2::new(15.0, 9.0)) - 1.25;
            let bot_bar = sd_segment(p, Vec2::new(8.0, 17.5), Vec2::new(15.0, 17.5)) - 1.25;
            let right_arc = if p.x >= 15.0 {
                ((p - Vec2::new(15.0, 13.25)).length() - 4.25).abs() - 1.25
            } else {
                10.0
            };
            let arrow_up = sd_segment(p, Vec2::new(5.5, 9.0), Vec2::new(9.5, 5.2)) - 1.25;
            let arrow_dn = sd_segment(p, Vec2::new(5.5, 9.0), Vec2::new(9.5, 12.8)) - 1.25;
            top_bar
                .min(bot_bar)
                .min(right_arc)
                .min(arrow_up)
                .min(arrow_dn)
        }
        SvgIconKind::FolderFiles => {
            let body =
                sd_rounded_box(p, Vec2::new(12.0, 13.5), Vec2::new(8.6, 5.6), 1.8).abs() - 1.2;
            let tab_top = sd_segment(p, Vec2::new(4.2, 6.2), Vec2::new(9.8, 6.2)) - 1.2;
            let tab_slope = sd_segment(p, Vec2::new(9.8, 6.2), Vec2::new(11.4, 7.9)) - 1.2;
            let tab_left = sd_segment(p, Vec2::new(4.2, 6.2), Vec2::new(4.2, 8.2)) - 1.2;
            body.min(tab_top).min(tab_slope).min(tab_left)
        }
        SvgIconKind::PlusModule => {
            let frame =
                sd_rounded_box(p, Vec2::new(12.0, 12.0), Vec2::new(8.4, 8.4), 2.8).abs() - 1.2;
            let h = sd_segment(p, Vec2::new(7.8, 12.0), Vec2::new(16.2, 12.0)) - 1.3;
            let v = sd_segment(p, Vec2::new(12.0, 7.8), Vec2::new(12.0, 16.2)) - 1.3;
            frame.min(h).min(v)
        }
        SvgIconKind::SlidersPresets => {
            let s1 = sd_segment(p, Vec2::new(4.5, 6.5), Vec2::new(19.5, 6.5)) - 1.1;
            let k1 = (p - Vec2::new(9.2, 6.5)).length() - 2.35;
            let s2 = sd_segment(p, Vec2::new(4.5, 12.0), Vec2::new(19.5, 12.0)) - 1.1;
            let k2 = (p - Vec2::new(15.2, 12.0)).length() - 2.35;
            let s3 = sd_segment(p, Vec2::new(4.5, 17.5), Vec2::new(19.5, 17.5)) - 1.1;
            let k3 = (p - Vec2::new(10.8, 17.5)).length() - 2.35;
            s1.min(k1).min(s2).min(k2).min(s3).min(k3)
        }
        SvgIconKind::ChevronLeft => {
            let top = sd_segment(p, Vec2::new(14.8, 6.0), Vec2::new(8.8, 12.0)) - 1.4;
            let bot = sd_segment(p, Vec2::new(8.8, 12.0), Vec2::new(14.8, 18.0)) - 1.4;
            top.min(bot)
        }
        SvgIconKind::ChevronRight => {
            let top = sd_segment(p, Vec2::new(9.2, 6.0), Vec2::new(15.2, 12.0)) - 1.4;
            let bot = sd_segment(p, Vec2::new(15.2, 12.0), Vec2::new(9.2, 18.0)) - 1.4;
            top.min(bot)
        }
        SvgIconKind::ChevronDown => {
            let left = sd_segment(p, Vec2::new(6.0, 9.2), Vec2::new(12.0, 15.2)) - 1.4;
            let right = sd_segment(p, Vec2::new(12.0, 15.2), Vec2::new(18.0, 9.2)) - 1.4;
            left.min(right)
        }
        SvgIconKind::CollapseMinus => {
            sd_segment(p, Vec2::new(5.8, 12.0), Vec2::new(18.2, 12.0)) - 1.90
        }
        SvgIconKind::ExpandPlus => {
            let h = sd_segment(p, Vec2::new(5.8, 12.0), Vec2::new(18.2, 12.0)) - 1.90;
            let v = sd_segment(p, Vec2::new(12.0, 5.8), Vec2::new(12.0, 18.2)) - 1.90;
            h.min(v)
        }
        SvgIconKind::PlayTriangle => {
            let e1 = sd_segment(p, Vec2::new(7.5, 5.5), Vec2::new(18.0, 12.0)) - 1.25;
            let e2 = sd_segment(p, Vec2::new(18.0, 12.0), Vec2::new(7.5, 18.5)) - 1.25;
            let e3 = sd_segment(p, Vec2::new(7.5, 18.5), Vec2::new(7.5, 5.5)) - 1.25;
            e1.min(e2).min(e3)
        }
        SvgIconKind::PauseBars => {
            let left = sd_rounded_box(p, Vec2::new(8.5, 12.0), Vec2::new(1.9, 6.2), 0.9);
            let right = sd_rounded_box(p, Vec2::new(15.5, 12.0), Vec2::new(1.9, 6.2), 0.9);
            left.min(right)
        }
        SvgIconKind::StopSquare => {
            sd_rounded_box(p, Vec2::new(12.0, 12.0), Vec2::new(5.6, 5.6), 1.2)
        }
        SvgIconKind::LoopArrows => {
            let top_run = sd_segment(p, Vec2::new(6.8, 7.2), Vec2::new(17.2, 7.2)) - 1.15;
            let bot_run = sd_segment(p, Vec2::new(6.8, 16.8), Vec2::new(17.2, 16.8)) - 1.15;
            let left_side = sd_segment(p, Vec2::new(5.2, 8.8), Vec2::new(5.2, 13.4)) - 1.15;
            let right_side = sd_segment(p, Vec2::new(18.8, 10.6), Vec2::new(18.8, 15.2)) - 1.15;
            let top_head_up = sd_segment(p, Vec2::new(14.5, 4.4), Vec2::new(17.8, 7.2)) - 1.15;
            let top_head_dn = sd_segment(p, Vec2::new(14.5, 10.0), Vec2::new(17.8, 7.2)) - 1.15;
            let bot_head_up = sd_segment(p, Vec2::new(9.5, 14.0), Vec2::new(6.2, 16.8)) - 1.15;
            let bot_head_dn = sd_segment(p, Vec2::new(9.5, 19.6), Vec2::new(6.2, 16.8)) - 1.15;
            top_run
                .min(bot_run)
                .min(left_side)
                .min(right_side)
                .min(top_head_up)
                .min(top_head_dn)
                .min(bot_head_up)
                .min(bot_head_dn)
        }
        SvgIconKind::ThemeMoon => {
            let outer = (p - Vec2::new(11.6, 12.4)).length() - 6.8;
            let cutout = (p - Vec2::new(15.2, 9.0)).length() - 5.6;
            outer.max(-cutout)
        }
        SvgIconKind::ThemeSun => {
            let core = ((p - Vec2::new(12.0, 12.0)).length() - 4.0).abs() - 1.25;
            let r_n = sd_segment(p, Vec2::new(12.0, 3.3), Vec2::new(12.0, 5.4)) - 1.1;
            let r_s = sd_segment(p, Vec2::new(12.0, 18.6), Vec2::new(12.0, 20.7)) - 1.1;
            let r_w = sd_segment(p, Vec2::new(3.3, 12.0), Vec2::new(5.4, 12.0)) - 1.1;
            let r_e = sd_segment(p, Vec2::new(18.6, 12.0), Vec2::new(20.7, 12.0)) - 1.1;
            let r_nw = sd_segment(p, Vec2::new(5.8, 5.8), Vec2::new(7.3, 7.3)) - 1.05;
            let r_ne = sd_segment(p, Vec2::new(18.2, 5.8), Vec2::new(16.7, 7.3)) - 1.05;
            let r_sw = sd_segment(p, Vec2::new(5.8, 18.2), Vec2::new(7.3, 16.7)) - 1.05;
            let r_se = sd_segment(p, Vec2::new(18.2, 18.2), Vec2::new(16.7, 16.7)) - 1.05;
            core.min(r_n)
                .min(r_s)
                .min(r_w)
                .min(r_e)
                .min(r_nw)
                .min(r_ne)
                .min(r_sw)
                .min(r_se)
        }
        SvgIconKind::CableRoute => {
            let jack_a = ((p - Vec2::new(6.2, 7.2)).length() - 2.3).abs() - 1.15;
            let jack_b = ((p - Vec2::new(17.8, 16.8)).length() - 2.3).abs() - 1.15;
            let seg1 = sd_segment(p, Vec2::new(8.6, 7.2), Vec2::new(13.2, 7.2)) - 1.15;
            let seg2 = sd_segment(p, Vec2::new(13.2, 7.2), Vec2::new(10.8, 16.8)) - 1.15;
            let seg3 = sd_segment(p, Vec2::new(10.8, 16.8), Vec2::new(15.4, 16.8)) - 1.15;
            jack_a.min(jack_b).min(seg1).min(seg2).min(seg3)
        }
        SvgIconKind::SelectBox => {
            let tl_h = sd_segment(p, Vec2::new(4.5, 4.5), Vec2::new(9.2, 4.5)) - 1.25;
            let tl_v = sd_segment(p, Vec2::new(4.5, 4.5), Vec2::new(4.5, 9.2)) - 1.25;
            let tr_h = sd_segment(p, Vec2::new(14.8, 4.5), Vec2::new(19.5, 4.5)) - 1.25;
            let tr_v = sd_segment(p, Vec2::new(19.5, 4.5), Vec2::new(19.5, 9.2)) - 1.25;
            let bl_h = sd_segment(p, Vec2::new(4.5, 19.5), Vec2::new(9.2, 19.5)) - 1.25;
            let bl_v = sd_segment(p, Vec2::new(4.5, 14.8), Vec2::new(4.5, 19.5)) - 1.25;
            let br_h = sd_segment(p, Vec2::new(14.8, 19.5), Vec2::new(19.5, 19.5)) - 1.25;
            let br_v = sd_segment(p, Vec2::new(19.5, 14.8), Vec2::new(19.5, 19.5)) - 1.25;
            let ch = sd_segment(p, Vec2::new(9.8, 12.0), Vec2::new(14.2, 12.0)) - 1.05;
            let cv = sd_segment(p, Vec2::new(12.0, 9.8), Vec2::new(12.0, 14.2)) - 1.05;
            tl_h.min(tl_v)
                .min(tr_h)
                .min(tr_v)
                .min(bl_h)
                .min(bl_v)
                .min(br_h)
                .min(br_v)
                .min(ch)
                .min(cv)
        }
        SvgIconKind::GroupCluster => {
            let back =
                sd_rounded_box(p, Vec2::new(9.6, 9.6), Vec2::new(5.0, 5.0), 1.4).abs() - 1.15;
            let front =
                sd_rounded_box(p, Vec2::new(14.4, 14.4), Vec2::new(5.0, 5.0), 1.4).abs() - 1.15;
            back.min(front)
        }
        SvgIconKind::CloseX => {
            let d1 = sd_segment(p, Vec2::new(6.0, 6.0), Vec2::new(18.0, 18.0)) - 1.55;
            let d2 = sd_segment(p, Vec2::new(18.0, 6.0), Vec2::new(6.0, 18.0)) - 1.55;
            d1.min(d2)
        }
        SvgIconKind::SearchGlass => {
            let ring = ((p - Vec2::new(10.5, 10.5)).length() - 5.6).abs() - 1.35;
            let handle = sd_segment(p, Vec2::new(14.6, 14.6), Vec2::new(19.6, 19.6)) - 1.45;
            ring.min(handle)
        }
        SvgIconKind::UploadArrow => {
            let shaft = sd_segment(p, Vec2::new(12.0, 5.0), Vec2::new(12.0, 15.2)) - 1.3;
            let left_wing = sd_segment(p, Vec2::new(7.4, 9.6), Vec2::new(12.0, 5.0)) - 1.3;
            let right_wing = sd_segment(p, Vec2::new(16.6, 9.6), Vec2::new(12.0, 5.0)) - 1.3;
            let tray_l = sd_segment(p, Vec2::new(4.8, 15.2), Vec2::new(4.8, 19.0)) - 1.25;
            let tray_b = sd_segment(p, Vec2::new(4.8, 19.0), Vec2::new(19.2, 19.0)) - 1.25;
            let tray_r = sd_segment(p, Vec2::new(19.2, 15.2), Vec2::new(19.2, 19.0)) - 1.25;
            shaft
                .min(left_wing)
                .min(right_wing)
                .min(tray_l)
                .min(tray_b)
                .min(tray_r)
        }
        SvgIconKind::DownloadArrow => {
            let shaft = sd_segment(p, Vec2::new(12.0, 4.8), Vec2::new(12.0, 14.8)) - 1.3;
            let left_wing = sd_segment(p, Vec2::new(7.4, 10.2), Vec2::new(12.0, 14.8)) - 1.3;
            let right_wing = sd_segment(p, Vec2::new(16.6, 10.2), Vec2::new(12.0, 14.8)) - 1.3;
            let tray_l = sd_segment(p, Vec2::new(4.8, 15.6), Vec2::new(4.8, 19.0)) - 1.25;
            let tray_b = sd_segment(p, Vec2::new(4.8, 19.0), Vec2::new(19.2, 19.0)) - 1.25;
            let tray_r = sd_segment(p, Vec2::new(19.2, 15.6), Vec2::new(19.2, 19.0)) - 1.25;
            shaft
                .min(left_wing)
                .min(right_wing)
                .min(tray_l)
                .min(tray_b)
                .min(tray_r)
        }
        SvgIconKind::GripVertical => {
            let dot_r = 1.55;
            let mut d = f32::MAX;
            for x in [9.2_f32, 14.8] {
                for y in [6.0_f32, 12.0, 18.0] {
                    d = d.min((p - Vec2::new(x, y)).length() - dot_r);
                }
            }
            d
        }
        SvgIconKind::ArrowRight => {
            let shaft = sd_segment(p, Vec2::new(4.5, 12.0), Vec2::new(18.5, 12.0)) - 1.3;
            let top = sd_segment(p, Vec2::new(13.8, 7.3), Vec2::new(18.8, 12.0)) - 1.3;
            let bot = sd_segment(p, Vec2::new(13.8, 16.7), Vec2::new(18.8, 12.0)) - 1.3;
            shaft.min(top).min(bot)
        }
        SvgIconKind::AudioWave => {
            let b1 = sd_segment(p, Vec2::new(4.5, 10.0), Vec2::new(4.5, 14.0)) - 1.2;
            let b2 = sd_segment(p, Vec2::new(8.2, 6.8), Vec2::new(8.2, 17.2)) - 1.2;
            let b3 = sd_segment(p, Vec2::new(12.0, 4.5), Vec2::new(12.0, 19.5)) - 1.2;
            let b4 = sd_segment(p, Vec2::new(15.8, 7.8), Vec2::new(15.8, 16.2)) - 1.2;
            let b5 = sd_segment(p, Vec2::new(19.5, 10.0), Vec2::new(19.5, 14.0)) - 1.2;
            b1.min(b2).min(b3).min(b4).min(b5)
        }
        SvgIconKind::HelpQuestion => {
            let ring = ((p - Vec2::new(12.0, 12.0)).length() - 8.4).abs() - 1.1;
            let qc = Vec2::new(12.0, 9.5);
            let rel = p - qc;
            let arc_ring = (rel.length() - 2.4).abs() - 1.05;
            let open_cut = (-(rel.x + rel.y * 0.65) - 0.8).max(rel.y - 1.8);
            let hook = arc_ring.max(-open_cut);
            let stem = sd_segment(p, Vec2::new(13.3, 11.2), Vec2::new(12.0, 13.4)) - 1.05;
            let dot = (p - Vec2::new(12.0, 16.7)).length() - 1.25;
            ring.min(hook).min(stem).min(dot)
        }
        SvgIconKind::ExpandCorners => {
            let tr_h = sd_segment(p, Vec2::new(14.0, 5.0), Vec2::new(19.0, 5.0)) - 1.2;
            let tr_v = sd_segment(p, Vec2::new(19.0, 5.0), Vec2::new(19.0, 10.0)) - 1.2;
            let tr_d = sd_segment(p, Vec2::new(13.5, 10.5), Vec2::new(18.8, 5.2)) - 1.2;
            let bl_h = sd_segment(p, Vec2::new(5.0, 19.0), Vec2::new(10.0, 19.0)) - 1.2;
            let bl_v = sd_segment(p, Vec2::new(5.0, 14.0), Vec2::new(5.0, 19.0)) - 1.2;
            let bl_d = sd_segment(p, Vec2::new(5.2, 18.8), Vec2::new(10.5, 13.5)) - 1.2;
            tr_h.min(tr_v).min(tr_d).min(bl_h).min(bl_v).min(bl_d)
        }
        SvgIconKind::ShrinkCorners => {
            let tr_h = sd_segment(p, Vec2::new(14.0, 10.0), Vec2::new(19.0, 10.0)) - 1.2;
            let tr_v = sd_segment(p, Vec2::new(14.0, 5.0), Vec2::new(14.0, 10.0)) - 1.2;
            let tr_d = sd_segment(p, Vec2::new(14.2, 9.8), Vec2::new(19.2, 4.8)) - 1.2;
            let bl_h = sd_segment(p, Vec2::new(5.0, 14.0), Vec2::new(10.0, 14.0)) - 1.2;
            let bl_v = sd_segment(p, Vec2::new(10.0, 14.0), Vec2::new(10.0, 19.0)) - 1.2;
            let bl_d = sd_segment(p, Vec2::new(4.8, 19.2), Vec2::new(9.8, 14.2)) - 1.2;
            tr_h.min(tr_v).min(tr_d).min(bl_h).min(bl_v).min(bl_d)
        }
        SvgIconKind::ResizeCorner => {
            let l1 = sd_segment(p, Vec2::new(8.0, 19.2), Vec2::new(19.2, 8.0)) - 1.15;
            let l2 = sd_segment(p, Vec2::new(13.5, 19.2), Vec2::new(19.2, 13.5)) - 1.15;
            l1.min(l2)
        }
        SvgIconKind::WaveSine => {
            let mut d = f32::MAX;
            let steps = 12;
            for i in 0..steps {
                let t0 = i as f32 / steps as f32;
                let t1 = (i + 1) as f32 / steps as f32;
                let a = Vec2::new(
                    3.0 + 18.0 * t0,
                    12.0 - 6.0 * (std::f32::consts::TAU * t0).sin(),
                );
                let b = Vec2::new(
                    3.0 + 18.0 * t1,
                    12.0 - 6.0 * (std::f32::consts::TAU * t1).sin(),
                );
                d = d.min(sd_segment(p, a, b) - 1.25);
            }
            d
        }
        SvgIconKind::WaveTriangle => {
            let s1 = sd_segment(p, Vec2::new(3.0, 12.0), Vec2::new(7.5, 5.5)) - 1.25;
            let s2 = sd_segment(p, Vec2::new(7.5, 5.5), Vec2::new(16.5, 18.5)) - 1.25;
            let s3 = sd_segment(p, Vec2::new(16.5, 18.5), Vec2::new(21.0, 12.0)) - 1.25;
            s1.min(s2).min(s3)
        }
        SvgIconKind::WaveSaw => {
            let s1 = sd_segment(p, Vec2::new(3.2, 17.8), Vec2::new(12.0, 6.2)) - 1.25;
            let s2 = sd_segment(p, Vec2::new(12.0, 6.2), Vec2::new(12.0, 17.8)) - 1.15;
            let s3 = sd_segment(p, Vec2::new(12.0, 17.8), Vec2::new(20.8, 6.2)) - 1.25;
            let s4 = sd_segment(p, Vec2::new(20.8, 6.2), Vec2::new(20.8, 17.8)) - 1.15;
            s1.min(s2).min(s3).min(s4)
        }
        SvgIconKind::WaveSquare => {
            let s1 = sd_segment(p, Vec2::new(3.2, 16.5), Vec2::new(3.2, 7.2)) - 1.2;
            let s2 = sd_segment(p, Vec2::new(3.2, 7.2), Vec2::new(12.0, 7.2)) - 1.25;
            let s3 = sd_segment(p, Vec2::new(12.0, 7.2), Vec2::new(12.0, 16.8)) - 1.2;
            let s4 = sd_segment(p, Vec2::new(12.0, 16.8), Vec2::new(20.8, 16.8)) - 1.25;
            let s5 = sd_segment(p, Vec2::new(20.8, 16.8), Vec2::new(20.8, 11.5)) - 1.2;
            s1.min(s2).min(s3).min(s4).min(s5)
        }
        SvgIconKind::WaveNoise => {
            let pts = [
                Vec2::new(3.0, 13.0),
                Vec2::new(6.2, 6.2),
                Vec2::new(9.2, 17.5),
                Vec2::new(12.2, 5.2),
                Vec2::new(15.2, 18.2),
                Vec2::new(18.0, 8.5),
                Vec2::new(21.0, 14.2),
            ];
            let mut d = f32::MAX;
            for w in pts.windows(2) {
                d = d.min(sd_segment(p, w[0], w[1]) - 1.15);
            }
            d
        }
        SvgIconKind::FilterLowPass => {
            let s1 = sd_segment(p, Vec2::new(3.0, 8.8), Vec2::new(11.2, 8.8)) - 1.3;
            let s2 = sd_segment(p, Vec2::new(11.2, 8.8), Vec2::new(13.8, 6.2)) - 1.3;
            let s3 = sd_segment(p, Vec2::new(13.8, 6.2), Vec2::new(19.8, 18.5)) - 1.3;
            s1.min(s2).min(s3)
        }
        SvgIconKind::FilterBandPass => {
            let s1 = sd_segment(p, Vec2::new(3.5, 18.2), Vec2::new(10.2, 6.5)) - 1.3;
            let s2 = sd_segment(p, Vec2::new(10.2, 6.5), Vec2::new(13.8, 6.5)) - 1.3;
            let s3 = sd_segment(p, Vec2::new(13.8, 6.5), Vec2::new(20.5, 18.2)) - 1.3;
            s1.min(s2).min(s3)
        }
        SvgIconKind::FilterHighPass => {
            let s1 = sd_segment(p, Vec2::new(4.2, 18.5), Vec2::new(10.2, 6.2)) - 1.3;
            let s2 = sd_segment(p, Vec2::new(10.2, 6.2), Vec2::new(12.8, 8.8)) - 1.3;
            let s3 = sd_segment(p, Vec2::new(12.8, 8.8), Vec2::new(21.0, 8.8)) - 1.3;
            s1.min(s2).min(s3)
        }
        SvgIconKind::FilterNotch => {
            let s1 = sd_segment(p, Vec2::new(3.0, 7.8), Vec2::new(9.2, 7.8)) - 1.25;
            let s2 = sd_segment(p, Vec2::new(9.2, 7.8), Vec2::new(12.0, 18.2)) - 1.25;
            let s3 = sd_segment(p, Vec2::new(12.0, 18.2), Vec2::new(14.8, 7.8)) - 1.25;
            let s4 = sd_segment(p, Vec2::new(14.8, 7.8), Vec2::new(21.0, 7.8)) - 1.25;
            s1.min(s2).min(s3).min(s4)
        }
        SvgIconKind::DrumKick => {
            let outer = ((p - Vec2::new(12.0, 12.0)).length() - 7.8).abs() - 1.3;
            let beater = (p - Vec2::new(12.0, 12.0)).length() - 2.6;
            let pedal = sd_segment(p, Vec2::new(12.0, 14.5), Vec2::new(12.0, 20.2)) - 1.2;
            outer.min(beater).min(pedal)
        }
        SvgIconKind::DrumSnare => {
            let shell =
                sd_rounded_box(p, Vec2::new(12.0, 13.5), Vec2::new(7.8, 4.4), 1.4).abs() - 1.2;
            let wire = sd_segment(p, Vec2::new(5.5, 13.5), Vec2::new(18.5, 13.5)) - 0.95;
            let stick1 = sd_segment(p, Vec2::new(6.0, 5.2), Vec2::new(14.5, 9.2)) - 1.1;
            let stick2 = sd_segment(p, Vec2::new(18.0, 5.2), Vec2::new(9.5, 9.2)) - 1.1;
            shell.min(wire).min(stick1).min(stick2)
        }
        SvgIconKind::DrumHatClosed => {
            let rod = sd_segment(p, Vec2::new(12.0, 4.5), Vec2::new(12.0, 19.5)) - 1.05;
            let top = sd_segment(p, Vec2::new(4.2, 10.6), Vec2::new(19.8, 10.6)) - 1.25;
            let bot = sd_segment(p, Vec2::new(4.8, 13.4), Vec2::new(19.2, 13.4)) - 1.15;
            rod.min(top).min(bot)
        }
        SvgIconKind::DrumHatOpen => {
            let rod = sd_segment(p, Vec2::new(12.0, 4.2), Vec2::new(12.0, 19.8)) - 1.05;
            let top_l = sd_segment(p, Vec2::new(4.2, 9.8), Vec2::new(12.0, 7.6)) - 1.2;
            let top_r = sd_segment(p, Vec2::new(12.0, 7.6), Vec2::new(19.8, 9.8)) - 1.2;
            let bot_l = sd_segment(p, Vec2::new(4.5, 14.2), Vec2::new(12.0, 16.0)) - 1.2;
            let bot_r = sd_segment(p, Vec2::new(12.0, 16.0), Vec2::new(19.5, 14.2)) - 1.2;
            rod.min(top_l).min(top_r).min(bot_l).min(bot_r)
        }
        SvgIconKind::DrumClap => {
            let r1 = sd_segment(p, Vec2::new(12.0, 16.5), Vec2::new(6.0, 7.5)) - 1.25;
            let r2 = sd_segment(p, Vec2::new(12.0, 16.5), Vec2::new(12.0, 5.2)) - 1.25;
            let r3 = sd_segment(p, Vec2::new(12.0, 16.5), Vec2::new(18.0, 7.5)) - 1.25;
            let base = (p - Vec2::new(12.0, 17.2)).length() - 2.1;
            r1.min(r2).min(r3).min(base)
        }
        SvgIconKind::DrumTom => {
            let body =
                sd_rounded_box(p, Vec2::new(12.0, 12.8), Vec2::new(6.8, 5.6), 1.6).abs() - 1.2;
            let rim = sd_segment(p, Vec2::new(4.2, 7.2), Vec2::new(19.8, 7.2)) - 1.35;
            body.min(rim)
        }
        SvgIconKind::DrumCymbal => {
            let wing_l = sd_segment(p, Vec2::new(3.8, 11.2), Vec2::new(12.0, 8.0)) - 1.3;
            let wing_r = sd_segment(p, Vec2::new(12.0, 8.0), Vec2::new(20.2, 11.2)) - 1.3;
            let bell = (p - Vec2::new(12.0, 7.6)).length() - 1.9;
            let stand = sd_segment(p, Vec2::new(12.0, 10.5), Vec2::new(12.0, 19.5)) - 1.1;
            wing_l.min(wing_r).min(bell).min(stand)
        }
        SvgIconKind::DrumPerc => {
            let top = sd_segment(p, Vec2::new(8.2, 6.2), Vec2::new(15.8, 6.2)) - 1.25;
            let bot = sd_segment(p, Vec2::new(5.8, 18.2), Vec2::new(18.2, 18.2)) - 1.25;
            let side_l = sd_segment(p, Vec2::new(8.2, 6.2), Vec2::new(5.8, 18.2)) - 1.25;
            let side_r = sd_segment(p, Vec2::new(15.8, 6.2), Vec2::new(18.2, 18.2)) - 1.25;
            top.min(bot).min(side_l).min(side_r)
        }
        SvgIconKind::DrumFx => {
            let v = sd_segment(p, Vec2::new(12.0, 4.2), Vec2::new(12.0, 19.8)) - 1.2;
            let h = sd_segment(p, Vec2::new(4.2, 12.0), Vec2::new(19.8, 12.0)) - 1.2;
            let d1 = sd_segment(p, Vec2::new(7.2, 7.2), Vec2::new(16.8, 16.8)) - 1.05;
            let d2 = sd_segment(p, Vec2::new(16.8, 7.2), Vec2::new(7.2, 16.8)) - 1.05;
            v.min(h).min(d1).min(d2)
        }
        SvgIconKind::StarOutline | SvgIconKind::StarFilled => {
            const OUTER_R: f32 = 8.4;
            const INNER_R: f32 = 3.7;
            const STROKE_HALF: f32 = 1.05;
            let center = Vec2::new(12.0, 12.3);
            let mut verts = [Vec2::ZERO; 10];
            for (i, vert) in verts.iter_mut().enumerate() {
                let angle = -std::f32::consts::FRAC_PI_2 + (i as f32) * std::f32::consts::PI / 5.0;
                let r = if i % 2 == 0 { OUTER_R } else { INNER_R };
                *vert = center + Vec2::new(angle.cos() * r, angle.sin() * r);
            }
            let mut min_dist = f32::MAX;
            let mut inside = false;
            for i in 0..10 {
                let a = verts[i];
                let b = verts[(i + 1) % 10];
                min_dist = min_dist.min(sd_segment(p, a, b));
                let cond_y = (a.y > p.y) != (b.y > p.y);
                if cond_y {
                    let x_int = (b.x - a.x) * (p.y - a.y) / (b.y - a.y) + a.x;
                    if p.x < x_int {
                        inside = !inside;
                    }
                }
            }
            if matches!(kind, SvgIconKind::StarFilled) {
                if inside { -min_dist } else { min_dist }
            } else {
                min_dist - STROKE_HALF
            }
        }
        SvgIconKind::SaveFloppy => {
            let outer =
                sd_rounded_box(p, Vec2::new(12.0, 12.0), Vec2::new(8.0, 8.0), 1.8).abs() - 1.15;
            let shutter =
                sd_rounded_box(p, Vec2::new(11.4, 6.8), Vec2::new(3.8, 2.6), 0.7).abs() - 1.0;
            let label =
                sd_rounded_box(p, Vec2::new(12.0, 16.0), Vec2::new(4.6, 3.4), 0.9).abs() - 1.0;
            outer.min(shutter).min(label)
        }
        SvgIconKind::RedoEdit => eval_icon_sdf(SvgIconKind::UndoEdit, Vec2::new(24.0 - p.x, p.y)),
        SvgIconKind::CopyDuplicate => {
            let front =
                sd_rounded_box(p, Vec2::new(14.4, 14.4), Vec2::new(5.6, 5.6), 1.5).abs() - 1.15;
            let back_top = sd_segment(p, Vec2::new(4.5, 4.5), Vec2::new(14.5, 4.5)) - 1.15;
            let back_left = sd_segment(p, Vec2::new(4.5, 4.5), Vec2::new(4.5, 14.5)) - 1.15;
            let back_stub_r = sd_segment(p, Vec2::new(14.5, 4.5), Vec2::new(14.5, 6.8)) - 1.15;
            let back_stub_b = sd_segment(p, Vec2::new(4.5, 14.5), Vec2::new(6.8, 14.5)) - 1.15;
            front
                .min(back_top)
                .min(back_left)
                .min(back_stub_r)
                .min(back_stub_b)
        }
        SvgIconKind::SwapReplace => {
            let top = sd_segment(p, Vec2::new(5.0, 8.2), Vec2::new(18.6, 8.2)) - 1.2;
            let top_a = sd_segment(p, Vec2::new(18.8, 8.2), Vec2::new(15.2, 4.8)) - 1.2;
            let top_b = sd_segment(p, Vec2::new(18.8, 8.2), Vec2::new(15.2, 11.6)) - 1.2;
            let bot = sd_segment(p, Vec2::new(5.4, 15.8), Vec2::new(19.0, 15.8)) - 1.2;
            let bot_a = sd_segment(p, Vec2::new(5.2, 15.8), Vec2::new(8.8, 12.4)) - 1.2;
            let bot_b = sd_segment(p, Vec2::new(5.2, 15.8), Vec2::new(8.8, 19.2)) - 1.2;
            top.min(top_a).min(top_b).min(bot).min(bot_a).min(bot_b)
        }
        SvgIconKind::TrashDelete => {
            let lid = sd_segment(p, Vec2::new(4.8, 7.0), Vec2::new(19.2, 7.0)) - 1.2;
            let handle =
                sd_rounded_box(p, Vec2::new(12.0, 5.2), Vec2::new(2.6, 1.4), 0.8).abs() - 1.0;
            let body =
                sd_rounded_box(p, Vec2::new(12.0, 13.8), Vec2::new(5.6, 6.2), 1.4).abs() - 1.15;
            let slat_l = sd_segment(p, Vec2::new(10.0, 10.6), Vec2::new(10.0, 16.8)) - 0.95;
            let slat_r = sd_segment(p, Vec2::new(14.0, 10.6), Vec2::new(14.0, 16.8)) - 0.95;
            lid.min(handle).min(body).min(slat_l).min(slat_r)
        }
        SvgIconKind::FitFrame => {
            let tl = sd_segment(p, Vec2::new(4.4, 4.4), Vec2::new(9.2, 4.4)).min(sd_segment(
                p,
                Vec2::new(4.4, 4.4),
                Vec2::new(4.4, 9.2),
            )) - 1.25;
            let tr = sd_segment(p, Vec2::new(19.6, 4.4), Vec2::new(14.8, 4.4)).min(sd_segment(
                p,
                Vec2::new(19.6, 4.4),
                Vec2::new(19.6, 9.2),
            )) - 1.25;
            let bl = sd_segment(p, Vec2::new(4.4, 19.6), Vec2::new(9.2, 19.6)).min(sd_segment(
                p,
                Vec2::new(4.4, 19.6),
                Vec2::new(4.4, 14.8),
            )) - 1.25;
            let br = sd_segment(p, Vec2::new(19.6, 19.6), Vec2::new(14.8, 19.6)).min(sd_segment(
                p,
                Vec2::new(19.6, 19.6),
                Vec2::new(19.6, 14.8),
            )) - 1.25;
            let dot = (p - Vec2::new(12.0, 12.0)).length() - 2.2;
            tl.min(tr).min(bl).min(br).min(dot)
        }
        SvgIconKind::UngroupCluster => {
            let a = sd_rounded_box(p, Vec2::new(7.4, 7.4), Vec2::new(3.6, 3.6), 1.0).abs() - 1.1;
            let b = sd_rounded_box(p, Vec2::new(16.6, 16.6), Vec2::new(3.6, 3.6), 1.0).abs() - 1.1;
            let cut = sd_segment(p, Vec2::new(5.5, 18.5), Vec2::new(18.5, 5.5)) - 1.1;
            a.min(b).min(cut)
        }
        SvgIconKind::PinHold => {
            let body =
                sd_rounded_box(p, Vec2::new(12.0, 15.2), Vec2::new(6.6, 4.8), 1.6).abs() - 1.2;
            let rel = p - Vec2::new(12.0, 9.2);
            let shackle = if rel.y <= 0.0 {
                (rel.length() - 4.0).abs() - 1.2
            } else {
                let l = sd_segment(p, Vec2::new(8.0, 9.2), Vec2::new(8.0, 10.6)) - 1.2;
                let r = sd_segment(p, Vec2::new(16.0, 9.2), Vec2::new(16.0, 10.6)) - 1.2;
                l.min(r)
            };
            let keyhole = (p - Vec2::new(12.0, 15.2)).length() - 1.5;
            body.min(shackle).min(keyhole)
        }
        SvgIconKind::PadsGrid => {
            let p00 = sd_rounded_box(p, Vec2::new(7.4, 7.4), Vec2::new(3.3, 3.3), 1.1);
            let p10 = sd_rounded_box(p, Vec2::new(16.6, 7.4), Vec2::new(3.3, 3.3), 1.1);
            let p01 = sd_rounded_box(p, Vec2::new(7.4, 16.6), Vec2::new(3.3, 3.3), 1.1);
            let p11 = sd_rounded_box(p, Vec2::new(16.6, 16.6), Vec2::new(3.3, 3.3), 1.1);
            p00.min(p10).min(p01).min(p11)
        }
    }
}

/// Rasterizes `kind` into a `32×32` RGBA8 [`Image`] with 6×6 supersampled anti-aliasing.
#[must_use]
pub fn rasterize_svg_icon(kind: SvgIconKind) -> Image {
    let mut bytes = vec![0u8; (ICON_TEX_SIZE * ICON_TEX_SIZE * 4) as usize];
    let scale = 24.0 / ICON_TEX_SIZE as f32;
    let sub_step = 1.0 / SUPERSAMPLE as f32;

    for py in 0..ICON_TEX_SIZE {
        for px in 0..ICON_TEX_SIZE {
            let mut cov = 0.0_f32;
            for sy in 0..SUPERSAMPLE {
                for sx in 0..SUPERSAMPLE {
                    let vx = (px as f32 + (sx as f32 + 0.5) * sub_step) * scale;
                    let vy = (py as f32 + (sy as f32 + 0.5) * sub_step) * scale;
                    let d = eval_icon_sdf(kind, Vec2::new(vx, vy));
                    let sample_alpha = (0.5 - d * 1.6).clamp(0.0, 1.0);
                    cov += sample_alpha;
                }
            }
            let alpha = (cov / (SUPERSAMPLE * SUPERSAMPLE) as f32).clamp(0.0, 1.0);
            let idx = ((py * ICON_TEX_SIZE + px) * 4) as usize;
            bytes[idx] = 255;
            bytes[idx + 1] = 255;
            bytes[idx + 2] = 255;
            bytes[idx + 3] = (alpha * 255.0).round() as u8;
        }
    }

    Image::new(
        Extent3d {
            width: ICON_TEX_SIZE,
            height: ICON_TEX_SIZE,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        bytes,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::default(),
    )
}

/// Spawns a UI child node configured to display an [`SvgIcon`].
pub fn spawn_svg_icon(
    parent: &mut ChildSpawnerCommands,
    kind: SvgIconKind,
    size_px: f32,
    color: Color,
) -> Entity {
    parent
        .spawn((
            Node {
                width: Val::Px(size_px),
                height: Val::Px(size_px),
                flex_shrink: 0.0,
                ..default()
            },
            SvgIcon { kind, color },
            Pickable::IGNORE,
            FocusPolicy::Pass,
            Transform::default(),
            GlobalTransform::default(),
        ))
        .id()
}

/// Attaches or updates [`ImageNode`] on entities carrying [`SvgIcon`].
pub fn hydrate_and_sync_svg_icons(
    mut commands: Commands,
    mut atlas: ResMut<SvgIconAtlas>,
    images: Option<ResMut<Assets<Image>>>,
    q_unhydrated: Query<(Entity, &SvgIcon), Without<ImageNode>>,
    mut q_changed: Query<(&SvgIcon, &mut ImageNode), Changed<SvgIcon>>,
) {
    let Some(mut images) = images else {
        return;
    };

    for (entity, icon) in &q_unhydrated {
        let handle = atlas
            .handles
            .entry(icon.kind)
            .or_insert_with(|| images.add(rasterize_svg_icon(icon.kind)))
            .clone();
        commands
            .entity(entity)
            .try_insert(ImageNode::new(handle).with_color(icon.color));
    }

    for (icon, mut img_node) in &mut q_changed {
        let handle = atlas
            .handles
            .entry(icon.kind)
            .or_insert_with(|| images.add(rasterize_svg_icon(icon.kind)))
            .clone();
        if img_node.image != handle {
            img_node.image = handle;
        }
        if img_node.color != icon.color {
            img_node.color = icon.color;
        }
    }
}

/// Plugin registering the [`SvgIconAtlas`] and automatic [`SvgIcon`] hydration system.
#[derive(Debug, Default)]
pub struct SvgIconsPlugin;

impl Plugin for SvgIconsPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<SvgIconAtlas>()
            .init_resource::<super::svg_path::ModuleSvgIconAtlas>()
            .register_type::<SvgIconKind>()
            .register_type::<SvgIcon>()
            .add_systems(
                Update,
                (
                    hydrate_and_sync_svg_icons
                        .after(crate::ui::widgets::node::sync_node_collapse_button_text),
                    super::svg_path::hydrate_and_sync_module_svg_icons,
                ),
            );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_all_svg_icons_rasterize_with_non_empty_coverage() {
        for kind in SvgIconKind::ALL {
            let img = rasterize_svg_icon(kind);
            let data = img.data.as_ref().expect("icon pixel data");
            let active_pixels = data
                .as_chunks::<4>()
                .0
                .iter()
                .filter(|px| px[3] > 32)
                .count();
            assert!(
                active_pixels > 40 && active_pixels < (ICON_TEX_SIZE * ICON_TEX_SIZE) as usize,
                "Icon {kind:?} should have crisp non-empty coverage, got {active_pixels} active pixels"
            );
        }
    }

    #[test]
    fn test_svg_icons_plugin_hydrates_icon_into_image_node() {
        let mut app = App::new();
        app.init_resource::<Assets<Image>>();
        app.add_plugins(SvgIconsPlugin);

        let entity = app
            .world_mut()
            .spawn((
                Node::default(),
                SvgIcon {
                    kind: SvgIconKind::PlayTriangle,
                    color: Color::WHITE,
                },
            ))
            .id();

        app.update();

        let img_node = app
            .world()
            .get::<ImageNode>(entity)
            .expect("SvgIconsPlugin must attach ImageNode to SvgIcon entity");
        assert_eq!(img_node.color, Color::WHITE);
    }
}
