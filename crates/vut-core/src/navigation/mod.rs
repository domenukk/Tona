//! Pure `#![no_std]` + `alloc` screen navigation state machine and transition solver.
//!
//! Includes forward/redo & multi-tab history stacks, adaptive master-detail breakpoints,
//! URI deep-link codecs, and inline-start edge-swipe back recognition.

pub mod stack;

use alloc::string::String;

use serde::{Deserialize, Serialize};
pub use stack::{MultiTabStacks, RouteEntry, RouteStack, SavedRouteMetadata, StackTransition};

use crate::{
    gestures::{PointerIdKey, SwipeDismissState},
    i18n::TextDirection,
    motion::{OpacityEnvelope, SpringSpec},
};

/// Default maximum route stack depth (including the root entry).
pub const DEFAULT_MAX_STACK_DEPTH: usize = 64;
/// Default inline-start screen edge capture width (`28 dp`) for back-swipe gestures.
pub const DEFAULT_EDGE_SWIPE_ZONE_PX: f32 = 28.0;
/// Fallback logical container width (`420 px`) before initial layout pass completes.
pub const DEFAULT_FALLBACK_NAV_WIDTH_PX: f32 = 420.0;
/// Fallback logical container height (`640 px`) before initial layout pass completes.
pub const DEFAULT_FALLBACK_NAV_HEIGHT_PX: f32 = 640.0;
/// Default container width breakpoint (`720 dp`) at which [`SplitLayoutMode`] expands to [`SplitLayoutMode::SideBySide`].
pub const DEFAULT_SPLIT_BREAKPOINT_PX: f32 = 720.0;
/// Hysteresis deadband (`8 dp`) around [`DEFAULT_SPLIT_BREAKPOINT_PX`] preventing resize chatter.
pub const DEFAULT_SPLIT_HYSTERESIS_PX: f32 = 8.0;

pub(crate) const MIN_MAX_DEPTH: usize = 2;

const HORIZONTAL_ENTER_FRACTION: f32 = 1.0;
const HORIZONTAL_ENTER_MIN_PX: f32 = 120.0;
const HORIZONTAL_ENTER_MAX_PX: f32 = 1600.0;
const HORIZONTAL_PARALLAX_FRACTION: f32 = 0.22;
const HORIZONTAL_PARALLAX_MIN_PX: f32 = 28.0;
const HORIZONTAL_PARALLAX_MAX_PX: f32 = 140.0;

const VERTICAL_SHEET_FRACTION: f32 = 0.38;
const VERTICAL_SHEET_MIN_PX: f32 = 72.0;
const VERTICAL_SHEET_MAX_PX: f32 = 360.0;
const VERTICAL_SHEET_COVERED_SCALE: f32 = 0.96;

const SHARED_AXIS_ENTER_SCALE: f32 = 0.94;
const SHARED_AXIS_COVERED_SCALE: f32 = 1.04;
const FADE_THROUGH_ENTER_SCALE: f32 = 0.96;
const SHARED_AXIS_X_DISTANCE_PX: f32 = 34.0;
const SHARED_AXIS_Y_DISTANCE_PX: f32 = 24.0;
const HORIZONTAL_UNDERLAY_MIN_ALPHA: f32 = 0.58;
const VERTICAL_UNDERLAY_MIN_ALPHA: f32 = 0.62;
const IDENTITY_SCALE: f32 = 1.0;

/// `#![no_std]` URI segment codec enabling lossless deep-link & browser-history serialization of [`RouteStack`].
pub trait RouteCodec: Sized {
    /// Formats this single route into a URL-safe path segment (without `/` separators).
    fn to_route_segment(&self) -> String;

    /// Appends this route's URL-safe path segment directly into `out` without `/` separators.
    ///
    /// Override this method to format directly into `out` (`core::fmt::Write`) with zero intermediate `String` allocations.
    fn write_route_segment(&self, out: &mut String) {
        let seg = self.to_route_segment();
        out.push_str(seg.trim_matches('/'));
    }

    /// Parses a single URL path segment back into `Self`.
    fn from_route_segment(segment: &str) -> Option<Self>;
}

/// Responsive layout topology for an adaptive Master–Detail navigator.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum SplitLayoutMode {
    /// Narrow/mobile single-pane stack (master unmounts when detail is pushed above it).
    #[default]
    Stacked,
    /// Wide/desktop two-pane split (`[Master Pane | Detail Pane]` mounted side-by-side).
    SideBySide,
}

/// Hysteresis-stabilized responsive breakpoint solver for Master–Detail split navigation.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SplitBreakpointState {
    /// Container logical width (`px`) at which layout switches between `Stacked` and `SideBySide`.
    pub breakpoint_px: f32,
    /// Half-width deadband (`px`) around `breakpoint_px` suppressing oscillation during live resize.
    pub hysteresis_px: f32,
    /// Currently resolved layout mode.
    pub mode: SplitLayoutMode,
}

impl Default for SplitBreakpointState {
    fn default() -> Self {
        Self::new(DEFAULT_SPLIT_BREAKPOINT_PX)
    }
}

impl SplitBreakpointState {
    /// Creates a new split-breakpoint tracker centered at `breakpoint_px`.
    #[must_use]
    pub const fn new(breakpoint_px: f32) -> Self {
        let bp = if breakpoint_px.is_finite() && breakpoint_px > 120.0 {
            breakpoint_px
        } else {
            DEFAULT_SPLIT_BREAKPOINT_PX
        };
        Self {
            breakpoint_px: bp,
            hysteresis_px: DEFAULT_SPLIT_HYSTERESIS_PX,
            mode: SplitLayoutMode::Stacked,
        }
    }

    /// Updates `self.mode` from `container_width_px`, returning `Some(new_mode)` strictly when the mode flips.
    pub fn update(&mut self, container_width_px: f32) -> Option<SplitLayoutMode> {
        if !container_width_px.is_finite() || container_width_px <= 1.0 {
            return None;
        }
        let hyst = if self.hysteresis_px.is_finite() && self.hysteresis_px >= 0.0 {
            self.hysteresis_px
        } else {
            0.0
        };
        let next = match self.mode {
            SplitLayoutMode::Stacked => {
                if container_width_px >= self.breakpoint_px + hyst {
                    SplitLayoutMode::SideBySide
                } else {
                    SplitLayoutMode::Stacked
                }
            }
            SplitLayoutMode::SideBySide => {
                if container_width_px <= self.breakpoint_px - hyst {
                    SplitLayoutMode::Stacked
                } else {
                    SplitLayoutMode::SideBySide
                }
            }
        };
        if next == self.mode {
            None
        } else {
            self.mode = next;
            Some(next)
        }
    }
}

/// Semantic visual transition style between consecutive routes in a [`RouteStack`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum PageTransitionKind {
    /// Lateral push/pop slide with subtle parallax + gentle dim on the covered screen (mirrors in RTL).
    #[default]
    HorizontalSlide,
    /// Upward modal/sheet entrance with subtle `0.96` scale-down + dim on the covered background screen.
    VerticalSheet,
    /// Two-phase non-overlapping fade-through (`out 1->0`, then `in 0->1` with `0.96 -> 1.0` settle)
    /// — eliminates ghosted double-text when switching tabs, destinations, or peer views.
    FadeThrough,
    /// Directional inline horizontal glide (`±34 px`, RTL-aware) paired with clean fade-through opacity
    /// (ideal for tabs, onboarding steps, wizards, and horizontal pagers).
    SharedAxisX,
    /// Directional vertical glide (`±24 px`) paired with clean fade-through opacity
    /// (ideal for vertical navigation rails, master-detail switches, and step lists).
    SharedAxisY,
    /// Z-axis depth scale (`0.94 -> 1.0` enter, `1.0 -> 1.04` covered) with fade-through opacity.
    SharedAxisScale,
    /// Pure opacity crossfade with zero spatial translation or scale shift.
    Crossfade,
    /// Immediate swap with zero spatial motion and single-tick outgoing cleanup.
    Instant,
}

/// High-level navigation mutation kind driving transition directionality.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NavigationActionKind {
    /// Initial root mount when the navigator is first spawned.
    Initial,
    /// Forward push onto the route stack.
    Push,
    /// Backward pop (single step, `pop_until`, or `pop_to_root`).
    Pop,
    /// Forward redo step onto a previously popped entry (`go_forward`).
    Forward,
    /// In-place replacement of the active top route.
    Replace,
    /// Full stack reset to a new root route.
    Reset,
    /// Cross-tab destination switch (`MultiTabStacks::select_tab`).
    TabSwitch,
}

/// Solved incoming and outgoing motion offsets/scales for a single navigation transition.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RouteMotionVectors {
    /// Initial spatial offset `[dx, dy]` (logical px) from which the incoming screen springs to `[0, 0]`.
    pub incoming_offset: [f32; 2],
    /// Initial uniform scale from which the incoming screen springs to `1.0`.
    pub incoming_scale: f32,
    /// Target spatial offset `[dx, dy]` (logical px) toward which the outgoing screen springs before despawn.
    pub outgoing_offset: [f32; 2],
    /// Target uniform scale toward which the outgoing screen springs before despawn.
    pub outgoing_scale: f32,
    /// Opacity choreography curve for the entering screen.
    pub incoming_envelope: OpacityEnvelope,
    /// Opacity choreography curve for the exiting/covered screen.
    pub outgoing_envelope: OpacityEnvelope,
    /// Analytical spring dynamics governing both incoming and outgoing [`Presence`](crate::PresencePhase) curves.
    pub spring: SpringSpec,
    /// `true` when the transition should settle immediately without multi-frame interpolation.
    pub instant: bool,
}

impl RouteMotionVectors {
    /// Settled identity vectors with zero spatial motion.
    pub const IDENTITY: Self = Self {
        incoming_offset: [0.0, 0.0],
        incoming_scale: IDENTITY_SCALE,
        outgoing_offset: [0.0, 0.0],
        outgoing_scale: IDENTITY_SCALE,
        incoming_envelope: OpacityEnvelope::Standard,
        outgoing_envelope: OpacityEnvelope::Standard,
        spring: SpringSpec::SMOOTH,
        instant: true,
    };
}

/// Complete transition specification pairing a [`PageTransitionKind`] with a [`SpringSpec`].
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PageTransitionSpec {
    /// Spatial choreography style.
    pub kind: PageTransitionKind,
    /// Perceptual damped-harmonic spring specification.
    pub spring: SpringSpec,
    /// When `true` (e.g. [`Self::modal_sheet`]), keeps the dimmed, inert parent screen mounted
    /// underneath a translucent modal route and springs it back in place on `Pop`.
    #[serde(default)]
    pub keeps_underlay: bool,
}

impl Default for PageTransitionSpec {
    fn default() -> Self {
        Self::horizontal_slide()
    }
}

impl PageTransitionSpec {
    /// Default RTL-aware lateral push/pop transition (`SpringSpec::SMOOTH`).
    #[must_use]
    pub const fn horizontal_slide() -> Self {
        Self {
            kind: PageTransitionKind::HorizontalSlide,
            spring: SpringSpec::SMOOTH,
            keeps_underlay: false,
        }
    }

    /// Upward full-screen sheet transition (`SpringSpec::GENTLE`, unmounts parent once settled).
    #[must_use]
    pub const fn vertical_sheet() -> Self {
        Self {
            kind: PageTransitionKind::VerticalSheet,
            spring: SpringSpec::GENTLE,
            keeps_underlay: false,
        }
    }

    /// Upward modal sheet transition keeping the scaled (`0.96`), dimmed parent route visible
    /// underneath a translucent sheet route and restoring it smoothly in place on `Pop`.
    #[must_use]
    pub const fn modal_sheet() -> Self {
        Self {
            kind: PageTransitionKind::VerticalSheet,
            spring: SpringSpec::GENTLE,
            keeps_underlay: true,
        }
    }

    /// Clean two-phase non-overlapping fade-through (`SpringSpec::SMOOTH`), default for tab switches.
    #[must_use]
    pub const fn fade_through() -> Self {
        Self {
            kind: PageTransitionKind::FadeThrough,
            spring: SpringSpec::SMOOTH,
            keeps_underlay: false,
        }
    }

    /// Directional inline horizontal shared-axis transition (`SpringSpec::SMOOTH`, mirrors in RTL).
    #[must_use]
    pub const fn shared_axis_x() -> Self {
        Self {
            kind: PageTransitionKind::SharedAxisX,
            spring: SpringSpec::SMOOTH,
            keeps_underlay: false,
        }
    }

    /// Directional vertical shared-axis transition (`SpringSpec::SMOOTH`, ideal for rails & lists).
    #[must_use]
    pub const fn shared_axis_y() -> Self {
        Self {
            kind: PageTransitionKind::SharedAxisY,
            spring: SpringSpec::SMOOTH,
            keeps_underlay: false,
        }
    }

    /// Depth shared-axis scale + fade-through transition (`SpringSpec::SMOOTH`).
    #[must_use]
    pub const fn shared_axis_scale() -> Self {
        Self {
            kind: PageTransitionKind::SharedAxisScale,
            spring: SpringSpec::SMOOTH,
            keeps_underlay: false,
        }
    }

    /// Calm opacity-only crossfade (`SpringSpec::SMOOTH`).
    #[must_use]
    pub const fn crossfade() -> Self {
        Self {
            kind: PageTransitionKind::Crossfade,
            spring: SpringSpec::SMOOTH,
            keeps_underlay: false,
        }
    }

    /// Instantaneous screen swap with zero animation frames.
    #[must_use]
    pub const fn instant() -> Self {
        Self {
            kind: PageTransitionKind::Instant,
            spring: SpringSpec::SNAPPY,
            keeps_underlay: false,
        }
    }

    /// Overrides the spring tuning for this transition.
    #[must_use]
    pub const fn with_spring(mut self, spring: SpringSpec) -> Self {
        self.spring = spring;
        self
    }

    /// Configures whether the covered route stays visibly mounted underneath as a dimmed underlay.
    #[must_use]
    pub const fn with_keeps_underlay(mut self, keeps_underlay: bool) -> Self {
        self.keeps_underlay = keeps_underlay;
        self
    }

    /// Solves directional incoming/outgoing motion vectors for `(action, direction, viewport_size)`.
    #[must_use]
    pub fn solve(
        self,
        action: NavigationActionKind,
        direction: TextDirection,
        viewport_size: [f32; 2],
    ) -> RouteMotionVectors {
        self.solve_with_tab_delta(action, 0, direction, viewport_size)
    }

    /// Solves directional incoming/outgoing motion + opacity envelopes, including signed `tab_delta`
    /// (`new_tab - old_tab`) so peer tab transitions slide along the actual switch direction.
    #[must_use]
    pub fn solve_with_tab_delta(
        self,
        action: NavigationActionKind,
        tab_delta: i32,
        direction: TextDirection,
        viewport_size: [f32; 2],
    ) -> RouteMotionVectors {
        if matches!(action, NavigationActionKind::Initial)
            || matches!(self.kind, PageTransitionKind::Instant)
        {
            return RouteMotionVectors {
                spring: self.spring,
                ..RouteMotionVectors::IDENTITY
            };
        }

        let width = sanitize_extent(viewport_size[0], DEFAULT_FALLBACK_NAV_WIDTH_PX);
        let height = sanitize_extent(viewport_size[1], DEFAULT_FALLBACK_NAV_HEIGHT_PX);
        let inline_sign = direction.inline_sign();
        let step_sign = directional_step_sign(action, tab_delta);

        match self.kind {
            PageTransitionKind::HorizontalSlide => {
                solve_horizontal_slide(self.spring, action, tab_delta, inline_sign, width)
            }
            PageTransitionKind::VerticalSheet => solve_vertical_sheet(self.spring, action, height),
            PageTransitionKind::FadeThrough => RouteMotionVectors {
                incoming_offset: [0.0, 0.0],
                incoming_scale: FADE_THROUGH_ENTER_SCALE,
                outgoing_offset: [0.0, 0.0],
                outgoing_scale: IDENTITY_SCALE,
                incoming_envelope: OpacityEnvelope::FadeThroughIn,
                outgoing_envelope: OpacityEnvelope::FadeThroughOut,
                spring: self.spring,
                instant: false,
            },
            PageTransitionKind::SharedAxisX => {
                let dx = SHARED_AXIS_X_DISTANCE_PX.min(width * 0.22) * inline_sign * step_sign;
                RouteMotionVectors {
                    incoming_offset: [dx, 0.0],
                    incoming_scale: IDENTITY_SCALE,
                    outgoing_offset: [-dx, 0.0],
                    outgoing_scale: IDENTITY_SCALE,
                    incoming_envelope: OpacityEnvelope::FadeThroughIn,
                    outgoing_envelope: OpacityEnvelope::FadeThroughOut,
                    spring: self.spring,
                    instant: false,
                }
            }
            PageTransitionKind::SharedAxisY => {
                let dy = SHARED_AXIS_Y_DISTANCE_PX.min(height * 0.18) * step_sign;
                RouteMotionVectors {
                    incoming_offset: [0.0, dy],
                    incoming_scale: IDENTITY_SCALE,
                    outgoing_offset: [0.0, -dy],
                    outgoing_scale: IDENTITY_SCALE,
                    incoming_envelope: OpacityEnvelope::FadeThroughIn,
                    outgoing_envelope: OpacityEnvelope::FadeThroughOut,
                    spring: self.spring,
                    instant: false,
                }
            }
            PageTransitionKind::SharedAxisScale => {
                let (in_sc, out_sc) = if step_sign < 0.0 {
                    (SHARED_AXIS_COVERED_SCALE, SHARED_AXIS_ENTER_SCALE)
                } else {
                    (SHARED_AXIS_ENTER_SCALE, SHARED_AXIS_COVERED_SCALE)
                };
                RouteMotionVectors {
                    incoming_offset: [0.0, 0.0],
                    incoming_scale: in_sc,
                    outgoing_offset: [0.0, 0.0],
                    outgoing_scale: out_sc,
                    incoming_envelope: OpacityEnvelope::FadeThroughIn,
                    outgoing_envelope: OpacityEnvelope::FadeThroughOut,
                    spring: self.spring,
                    instant: false,
                }
            }
            PageTransitionKind::Crossfade => RouteMotionVectors {
                incoming_offset: [0.0, 0.0],
                incoming_scale: IDENTITY_SCALE,
                outgoing_offset: [0.0, 0.0],
                outgoing_scale: IDENTITY_SCALE,
                incoming_envelope: OpacityEnvelope::Standard,
                outgoing_envelope: OpacityEnvelope::Standard,
                spring: self.spring,
                instant: false,
            },
            PageTransitionKind::Instant => RouteMotionVectors {
                spring: self.spring,
                ..RouteMotionVectors::IDENTITY
            },
        }
    }
}

const fn directional_step_sign(action: NavigationActionKind, tab_delta: i32) -> f32 {
    match action {
        NavigationActionKind::Pop => -1.0,
        NavigationActionKind::TabSwitch if tab_delta < 0 => -1.0,
        NavigationActionKind::Initial
        | NavigationActionKind::Push
        | NavigationActionKind::Forward
        | NavigationActionKind::Replace
        | NavigationActionKind::Reset
        | NavigationActionKind::TabSwitch => 1.0,
    }
}

fn solve_horizontal_slide(
    spring: SpringSpec,
    action: NavigationActionKind,
    tab_delta: i32,
    inline_sign: f32,
    width: f32,
) -> RouteMotionVectors {
    let enter_x = (width * HORIZONTAL_ENTER_FRACTION)
        .clamp(HORIZONTAL_ENTER_MIN_PX, HORIZONTAL_ENTER_MAX_PX)
        * inline_sign;
    let parallax_x = (width * HORIZONTAL_PARALLAX_FRACTION)
        .clamp(HORIZONTAL_PARALLAX_MIN_PX, HORIZONTAL_PARALLAX_MAX_PX)
        * inline_sign;
    let underlay = OpacityEnvelope::CoveredUnderlay {
        min_alpha: HORIZONTAL_UNDERLAY_MIN_ALPHA,
    };

    match action {
        NavigationActionKind::Push | NavigationActionKind::Forward => RouteMotionVectors {
            incoming_offset: [enter_x, 0.0],
            incoming_scale: IDENTITY_SCALE,
            outgoing_offset: [-parallax_x, 0.0],
            outgoing_scale: IDENTITY_SCALE,
            incoming_envelope: OpacityEnvelope::CoverIncoming,
            outgoing_envelope: underlay,
            spring,
            instant: false,
        },
        NavigationActionKind::Pop => RouteMotionVectors {
            incoming_offset: [-parallax_x, 0.0],
            incoming_scale: IDENTITY_SCALE,
            outgoing_offset: [enter_x, 0.0],
            outgoing_scale: IDENTITY_SCALE,
            incoming_envelope: underlay,
            outgoing_envelope: OpacityEnvelope::CoverIncoming,
            spring,
            instant: false,
        },
        NavigationActionKind::Replace | NavigationActionKind::Reset => RouteMotionVectors {
            incoming_offset: [
                SHARED_AXIS_X_DISTANCE_PX.min(width * 0.2) * inline_sign,
                0.0,
            ],
            incoming_scale: IDENTITY_SCALE,
            outgoing_offset: [
                -SHARED_AXIS_X_DISTANCE_PX.min(width * 0.2) * inline_sign,
                0.0,
            ],
            outgoing_scale: IDENTITY_SCALE,
            incoming_envelope: OpacityEnvelope::FadeThroughIn,
            outgoing_envelope: OpacityEnvelope::FadeThroughOut,
            spring,
            instant: false,
        },
        NavigationActionKind::TabSwitch => {
            let tab_shift = if tab_delta == 0 {
                0.0
            } else {
                SHARED_AXIS_X_DISTANCE_PX.min(width * 0.2)
                    * inline_sign
                    * if tab_delta < 0 { -1.0 } else { 1.0 }
            };
            RouteMotionVectors {
                incoming_offset: [tab_shift, 0.0],
                incoming_scale: if tab_delta == 0 {
                    FADE_THROUGH_ENTER_SCALE
                } else {
                    IDENTITY_SCALE
                },
                outgoing_offset: [-tab_shift, 0.0],
                outgoing_scale: IDENTITY_SCALE,
                incoming_envelope: OpacityEnvelope::FadeThroughIn,
                outgoing_envelope: OpacityEnvelope::FadeThroughOut,
                spring,
                instant: false,
            }
        }
        NavigationActionKind::Initial => RouteMotionVectors::IDENTITY,
    }
}

fn solve_vertical_sheet(
    spring: SpringSpec,
    action: NavigationActionKind,
    height: f32,
) -> RouteMotionVectors {
    let sheet_y =
        (height * VERTICAL_SHEET_FRACTION).clamp(VERTICAL_SHEET_MIN_PX, VERTICAL_SHEET_MAX_PX);
    let underlay = OpacityEnvelope::CoveredUnderlay {
        min_alpha: VERTICAL_UNDERLAY_MIN_ALPHA,
    };
    match action {
        NavigationActionKind::Push
        | NavigationActionKind::Forward
        | NavigationActionKind::Replace => RouteMotionVectors {
            incoming_offset: [0.0, sheet_y],
            incoming_scale: IDENTITY_SCALE,
            outgoing_offset: [0.0, 0.0],
            outgoing_scale: VERTICAL_SHEET_COVERED_SCALE,
            incoming_envelope: OpacityEnvelope::CoverIncoming,
            outgoing_envelope: underlay,
            spring,
            instant: false,
        },
        NavigationActionKind::Pop => RouteMotionVectors {
            incoming_offset: [0.0, 0.0],
            incoming_scale: VERTICAL_SHEET_COVERED_SCALE,
            outgoing_offset: [0.0, sheet_y],
            outgoing_scale: IDENTITY_SCALE,
            incoming_envelope: underlay,
            outgoing_envelope: OpacityEnvelope::CoverIncoming,
            spring,
            instant: false,
        },
        NavigationActionKind::Reset | NavigationActionKind::TabSwitch => RouteMotionVectors {
            incoming_offset: [0.0, 0.0],
            incoming_scale: FADE_THROUGH_ENTER_SCALE,
            outgoing_offset: [0.0, 0.0],
            outgoing_scale: IDENTITY_SCALE,
            incoming_envelope: OpacityEnvelope::FadeThroughIn,
            outgoing_envelope: OpacityEnvelope::FadeThroughOut,
            spring,
            instant: false,
        },
        NavigationActionKind::Initial => RouteMotionVectors::IDENTITY,
    }
}

#[inline]
const fn sanitize_extent(value: f32, fallback: f32) -> f32 {
    if value.is_finite() && value > 1.0 {
        value
    } else {
        fallback
    }
}

/// Resolution emitted when an interactive edge-swipe back gesture ends.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum EdgeSwipeOutcome {
    /// User crossed distance or fling-velocity threshold; commit `pop()` with release velocity (`px/s`).
    CommitPop {
        /// Normalized progress `[0.0, 1.0]` reached at finger release.
        progress: f32,
        /// Signed release velocity along dismiss direction (`px/s`).
        velocity_px_per_sec: f32,
    },
    /// Swipe fell short of commit threshold; spring current screen back to rest and despawn preview.
    Cancel {
        /// Normalized progress `[0.0, 1.0]` reached before cancellation.
        progress: f32,
    },
}

/// RTL-aware inline-start edge-swipe back recognizer built on [`SwipeDismissState`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EdgeBackSwipeRecognizer {
    /// Edge capture zone width in logical px (`28 dp` default).
    pub edge_zone_px: f32,
    /// Currently tracked pointer, if an edge swipe is in progress.
    pub active_pointer: Option<PointerIdKey>,
    /// Underlying distance + velocity dismiss solver.
    pub dismiss: SwipeDismissState,
}

impl Default for EdgeBackSwipeRecognizer {
    fn default() -> Self {
        Self::new(DEFAULT_EDGE_SWIPE_ZONE_PX)
    }
}

impl EdgeBackSwipeRecognizer {
    /// Creates an idle edge-swipe recognizer with `edge_zone_px` capture width.
    #[must_use]
    pub const fn new(edge_zone_px: f32) -> Self {
        let zone = if edge_zone_px.is_finite() && edge_zone_px > 1.0 {
            edge_zone_px
        } else {
            DEFAULT_EDGE_SWIPE_ZONE_PX
        };
        Self {
            edge_zone_px: zone,
            active_pointer: None,
            dismiss: SwipeDismissState::new(DEFAULT_FALLBACK_NAV_WIDTH_PX),
        }
    }

    /// Returns `true` when an interactive edge-swipe back gesture is actively scrubbing.
    #[must_use]
    pub const fn is_active(&self) -> bool {
        self.active_pointer.is_some()
    }

    /// Attempts to start an edge-swipe back gesture from `start_pos` inside `viewport_rect` (`[x, y, w, h]`).
    pub fn try_begin(
        &mut self,
        pointer: PointerIdKey,
        start_pos: [f32; 2],
        viewport_rect: [f32; 4],
        direction: TextDirection,
        can_pop: bool,
    ) -> bool {
        if !can_pop || self.active_pointer.is_some() {
            return false;
        }
        let [vx, vy, vw, vh] = viewport_rect;
        let width = sanitize_extent(vw, DEFAULT_FALLBACK_NAV_WIDTH_PX);
        let height = sanitize_extent(vh, DEFAULT_FALLBACK_NAV_HEIGHT_PX);
        if start_pos[0] < vx
            || start_pos[0] > vx + width
            || start_pos[1] < vy
            || start_pos[1] > vy + height
        {
            return false;
        }
        let dist_from_start_edge = match direction {
            TextDirection::Ltr => start_pos[0] - vx,
            TextDirection::Rtl => (vx + width) - start_pos[0],
        };
        if dist_from_start_edge <= self.edge_zone_px {
            self.active_pointer = Some(pointer);
            self.dismiss = SwipeDismissState::new(width);
            true
        } else {
            false
        }
    }

    /// Feeds incremental horizontal drag motion, returning normalized back-scrub progress in `[0.0, 1.0]`.
    pub fn update_drag(
        &mut self,
        pointer: PointerIdKey,
        delta: [f32; 2],
        dt_secs: f32,
        direction: TextDirection,
    ) -> Option<f32> {
        if self.active_pointer != Some(pointer) {
            return None;
        }
        let signed_dx = delta[0] * direction.inline_sign();
        self.dismiss.drag(signed_dx, dt_secs);
        Some(self.dismiss.progress())
    }

    /// Finishes an active edge-swipe back gesture on finger release.
    pub fn end_drag(&mut self, pointer: PointerIdKey) -> Option<EdgeSwipeOutcome> {
        if self.active_pointer != Some(pointer) {
            return None;
        }
        self.active_pointer = None;
        let progress = self.dismiss.progress();
        if self.dismiss.should_dismiss() {
            Some(EdgeSwipeOutcome::CommitPop {
                progress,
                velocity_px_per_sec: self.dismiss.velocity_px_per_sec,
            })
        } else {
            Some(EdgeSwipeOutcome::Cancel { progress })
        }
    }

    /// Aborts any active swipe without committing.
    pub const fn cancel(&mut self) {
        self.active_pointer = None;
    }
}

#[cfg(test)]
mod tests {
    use alloc::format;

    use super::*;

    #[derive(Debug, Clone, PartialEq, Eq)]
    enum TestRoute {
        Home,
        Catalog,
        Detail(u32),
        ModalFilter,
    }

    impl RouteCodec for TestRoute {
        fn to_route_segment(&self) -> String {
            match *self {
                Self::Home => String::from("root"),
                Self::Catalog => String::from("catalog"),
                Self::Detail(id) => format!("detail:{id}"),
                Self::ModalFilter => String::from("filter"),
            }
        }

        fn from_route_segment(segment: &str) -> Option<Self> {
            match segment {
                "root" => Some(Self::Home),
                "catalog" => Some(Self::Catalog),
                "filter" => Some(Self::ModalFilter),
                rest => rest
                    .strip_prefix("detail:")
                    .and_then(|s| match s.parse::<u32>() {
                        Ok(id) => Some(Self::Detail(id)),
                        Err(_parse_err) => None,
                    }),
            }
        }
    }

    #[test]
    fn route_stack_push_pop_forward_uri_codec_and_multi_tab() {
        let mut stack = RouteStack::new(TestRoute::Home);
        stack.current_mut().saved = SavedRouteMetadata {
            scroll_offset_y: 184.5,
            focused_child_ordinal: Some(2),
        };

        stack.push(TestRoute::Catalog);
        stack.current_mut().saved = SavedRouteMetadata {
            scroll_offset_y: 92.0,
            focused_child_ordinal: Some(1),
        };
        stack.push_with_transition(TestRoute::ModalFilter, PageTransitionSpec::vertical_sheet());

        let uri = stack.encode_uri_path();
        assert_eq!(uri, "/root/catalog/filter");
        let decoded = RouteStack::<TestRoute>::decode_uri_path(&uri).expect("decode uri");
        assert_eq!(decoded.depth(), 3);
        assert_eq!(*decoded.current_route(), TestRoute::ModalFilter);

        // Pop ModalFilter -> forward stack now has ModalFilter with its VerticalSheet override!
        let pop_modal = stack.pop().expect("pop modal");
        assert_eq!(
            pop_modal.transition_override,
            Some(PageTransitionSpec::vertical_sheet())
        );
        assert!(stack.can_go_forward());
        assert_eq!(stack.forward_route(), Some(&TestRoute::ModalFilter));

        // Go forward -> restores ModalFilter AND its VerticalSheet override!
        let fwd = stack.go_forward().expect("go forward");
        assert_eq!(fwd.action, NavigationActionKind::Forward);
        assert_eq!(fwd.active.route, TestRoute::ModalFilter);
        assert_eq!(
            fwd.transition_override,
            Some(PageTransitionSpec::vertical_sheet())
        );
        assert!(!stack.can_go_forward());

        // Pop twice, then push a new branch -> forward stack clears!
        stack.pop().expect("pop 1");
        stack.pop().expect("pop 2");
        assert_eq!(stack.forward_len(), 2);
        stack.push(TestRoute::Detail(7));
        assert!(!stack.can_go_forward());

        // Multi-tab stacks preserve independent histories and reselect pops to root.
        let mut tabs = MultiTabStacks::new(TestRoute::Home, [TestRoute::Catalog]);
        tabs.active_stack_mut().push(TestRoute::Detail(11));
        assert_eq!(tabs.active_stack().depth(), 2);

        let sw = tabs.select_tab(1, true).expect("switch to tab 1");
        assert_eq!(sw.action, NavigationActionKind::TabSwitch);
        assert_eq!(sw.active.route, TestRoute::Catalog);
        assert_eq!(tabs.active_stack().depth(), 1);

        let sw_back = tabs.select_tab(0, true).expect("switch back to tab 0");
        assert_eq!(sw_back.active.route, TestRoute::Detail(11));
        assert_eq!(tabs.active_stack().depth(), 2);

        // Re-selecting already active tab 0 pops it back to root!
        let reselect = tabs.select_tab(0, true).expect("reselect pops tab 0");
        assert_eq!(reselect.action, NavigationActionKind::Pop);
        assert_eq!(reselect.active.route, TestRoute::Home);
    }

    #[test]
    fn split_breakpoint_hysteresis_and_rtl_swipe() {
        let mut bp = SplitBreakpointState::new(720.0);
        assert_eq!(bp.mode, SplitLayoutMode::Stacked);
        assert!(
            bp.update(725.0).is_none(),
            "within +8px hysteresis deadband"
        );
        assert_eq!(bp.update(730.0), Some(SplitLayoutMode::SideBySide));
        assert!(
            bp.update(715.0).is_none(),
            "within -8px hysteresis deadband"
        );
        assert_eq!(bp.update(710.0), Some(SplitLayoutMode::Stacked));

        let spec = PageTransitionSpec::horizontal_slide();
        let ltr_push = spec.solve(
            NavigationActionKind::Push,
            TextDirection::Ltr,
            [400.0, 800.0],
        );
        let rtl_push = spec.solve(
            NavigationActionKind::Push,
            TextDirection::Rtl,
            [400.0, 800.0],
        );
        assert!((rtl_push.incoming_offset[0] + ltr_push.incoming_offset[0]).abs() < 1e-4);
    }
}
