//! Pure `#![no_std]` focus scope stack (modal traps + return-focus restoration),
//! WAI-ARIA roving tabindex helper, and 2D spatial directional navigation solver.

use alloc::vec::Vec;

use serde::{Deserialize, Serialize};

const ORTHOGONAL_PENALTY: f32 = 3.0;
const MIN_ADVANCE_PX: f32 = 1.0;

/// Cardinal focus traversal direction (arrow keys, D-pad, thumbstick).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum FocusDirection {
    /// Negative Y in UI screen coordinates.
    Up,
    /// Positive Y in UI screen coordinates.
    Down,
    /// Negative X in UI screen coordinates.
    Left,
    /// Positive X in UI screen coordinates.
    Right,
}

impl FocusDirection {
    /// Converts a thumbstick vector `(x, y)` (`+Y` up) into a cardinal direction beyond `deadzone`.
    #[must_use]
    pub fn from_stick(x: f32, y: f32, deadzone: f32) -> Option<Self> {
        let dz = if deadzone.is_finite() {
            deadzone.clamp(0.05, 0.95)
        } else {
            0.45
        };
        if !x.is_finite() || !y.is_finite() || (x * x + y * y) < dz * dz {
            return None;
        }
        if x.abs() >= y.abs() {
            Some(if x > 0.0 { Self::Right } else { Self::Left })
        } else {
            Some(if y > 0.0 { Self::Up } else { Self::Down })
        }
    }
}

/// Axis captured by a focused continuous/stepped control instead of moving focus away.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum FocusAxisCapture {
    /// Does not capture directional navigation.
    #[default]
    None,
    /// Captures Left (`-1`) / Right (`+1`) for horizontal sliders, tabs, and filter bars.
    Horizontal,
    /// Captures Down (`-1`) / Up (`+1`) for vertical sliders, faders, and encoders.
    Vertical,
    /// Captures both axes (e.g., 2D XY pads).
    Both,
}

impl FocusAxisCapture {
    /// Returns the signed step (`-1.0` or `+1.0`) if `dir` is captured on this control.
    #[must_use]
    pub const fn step_sign(self, dir: FocusDirection, is_rtl: bool) -> Option<f32> {
        let horiz = match dir {
            FocusDirection::Left => Some(if is_rtl { 1.0 } else { -1.0 }),
            FocusDirection::Right => Some(if is_rtl { -1.0 } else { 1.0 }),
            FocusDirection::Up | FocusDirection::Down => None,
        };
        let vert = match dir {
            FocusDirection::Down => Some(-1.0),
            FocusDirection::Up => Some(1.0),
            FocusDirection::Left | FocusDirection::Right => None,
        };
        match self {
            Self::None => None,
            Self::Horizontal => horiz,
            Self::Vertical => vert,
            Self::Both => {
                if horiz.is_some() {
                    horiz
                } else {
                    vert
                }
            }
        }
    }
}

/// One frame on [`FocusScopeStack`] representing an active modal/drawer/popover/screen scope.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct FocusScopeFrame {
    /// Application-defined scope ID.
    pub scope_id: u32,
    /// Opaque entity bits to restore focus to when this scope closes.
    pub return_focus_id: Option<u64>,
    /// When `true`, `Tab`/`Shift+Tab` wrap cyclically inside this scope and background scopes are inert.
    pub trap: bool,
}

/// LIFO stack managing nested modal focus traps and automatic return-focus restoration.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FocusScopeStack {
    frames: Vec<FocusScopeFrame>,
}

impl FocusScopeStack {
    /// Pushes a new scope frame, recording `return_focus_id` for restoration upon close.
    pub fn push(&mut self, scope_id: u32, return_focus_id: Option<u64>, trap: bool) {
        if let Some(pos) = self.frames.iter().position(|f| f.scope_id == scope_id) {
            self.frames.remove(pos);
        }
        self.frames.push(FocusScopeFrame {
            scope_id,
            return_focus_id,
            trap,
        });
    }

    /// Pops the top scope and returns its saved `return_focus_id`.
    pub fn pop(&mut self) -> Option<FocusScopeFrame> {
        self.frames.pop()
    }

    /// Removes a specific scope by ID (even if non-top) and returns its frame.
    pub fn remove_scope(&mut self, scope_id: u32) -> Option<FocusScopeFrame> {
        let pos = self.frames.iter().position(|f| f.scope_id == scope_id)?;
        Some(self.frames.remove(pos))
    }

    /// Currently active top scope ID, if any.
    #[must_use]
    pub fn active_scope(&self) -> Option<u32> {
        self.frames.last().map(|f| f.scope_id)
    }

    /// Returns `true` if a trapping modal/dialog is currently active.
    #[must_use]
    pub fn is_trapped(&self) -> bool {
        self.frames.last().is_some_and(|f| f.trap)
    }

    /// Returns `true` when `candidate_scope` is permitted under the active stack.
    #[must_use]
    pub fn allows(&self, candidate_scope: Option<u32>) -> bool {
        match self.frames.last() {
            None => true,
            Some(top) => candidate_scope == Some(top.scope_id),
        }
    }

    /// Number of active nested scopes.
    #[must_use]
    pub const fn depth(&self) -> usize {
        self.frames.len()
    }
}

/// Orientation of a WAI-ARIA APG roving-tabindex composite group (`Tabs`, `RadioGroup`, `Menu`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum RovingOrientation {
    /// Left/Right arrows navigate (`Tabs`, `FilterBar`, `Toolbar`).
    #[default]
    Horizontal,
    /// Up/Down arrows navigate (`Menu`, `ListBox`, `Tree`).
    Vertical,
    /// Both axes navigate (`RadioGroup` grid).
    Both,
}

/// Pure roving-tabindex state for composite widgets (`1` tab stop per widget group).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct RovingGroup {
    /// Active item index within `0..count`.
    pub active_index: usize,
    /// Total items in the composite group.
    pub count: usize,
    /// Axis orientation.
    pub orientation: RovingOrientation,
    /// Whether stepping past ends wraps around.
    pub wrap: bool,
}

impl RovingGroup {
    /// Steps `active_index` according to `dir` (respecting RTL for horizontal groups).
    pub const fn step(&mut self, dir: FocusDirection, is_rtl: bool) -> Option<usize> {
        if self.count == 0 {
            return None;
        }
        let delta: i32 = match (self.orientation, dir) {
            (RovingOrientation::Horizontal | RovingOrientation::Both, FocusDirection::Right) => {
                if is_rtl {
                    -1
                } else {
                    1
                }
            }
            (RovingOrientation::Horizontal | RovingOrientation::Both, FocusDirection::Left) => {
                if is_rtl {
                    1
                } else {
                    -1
                }
            }
            (RovingOrientation::Vertical | RovingOrientation::Both, FocusDirection::Down) => 1,
            (RovingOrientation::Vertical | RovingOrientation::Both, FocusDirection::Up) => -1,
            _ => return None,
        };
        let cur = if self.active_index < self.count {
            self.active_index
        } else {
            self.count - 1
        };
        let next = if delta > 0 {
            if cur + 1 < self.count {
                cur + 1
            } else if self.wrap {
                0
            } else {
                cur
            }
        } else if cur > 0 {
            cur - 1
        } else if self.wrap {
            self.count - 1
        } else {
            cur
        };
        if next == self.active_index {
            None
        } else {
            self.active_index = next;
            Some(next)
        }
    }

    /// Jumps to the first item (`Home`).
    pub const fn home(&mut self) -> Option<usize> {
        if self.count == 0 || self.active_index == 0 {
            None
        } else {
            self.active_index = 0;
            Some(0)
        }
    }

    /// Jumps to the last item (`End`).
    pub const fn end(&mut self) -> Option<usize> {
        if self.count == 0 || self.active_index + 1 == self.count {
            None
        } else {
            self.active_index = self.count - 1;
            Some(self.active_index)
        }
    }
}

/// Bounding box candidate for 2D spatial focus navigation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FocusCandidateRect {
    /// Opaque entity ID.
    pub id: u64,
    /// Center `[x, y]` in logical px.
    pub center: [f32; 2],
    /// Size `[w, h]` in logical px.
    pub size: [f32; 2],
}

/// Finds the optimal 2D spatial focus neighbor in `dir` from `origin`.
#[must_use]
pub fn find_best_spatial_target(
    origin: FocusCandidateRect,
    dir: FocusDirection,
    candidates: &[FocusCandidateRect],
) -> Option<u64> {
    if !origin.center[0].is_finite()
        || !origin.center[1].is_finite()
        || !origin.size[0].is_finite()
        || !origin.size[1].is_finite()
    {
        return None;
    }
    let (orig_p, orig_s, origin_half, sign, is_vertical) = match dir {
        FocusDirection::Right => (
            origin.center[0],
            origin.center[1],
            origin.size[1].max(0.0) * 0.5,
            1.0_f32,
            false,
        ),
        FocusDirection::Left => (
            origin.center[0],
            origin.center[1],
            origin.size[1].max(0.0) * 0.5,
            -1.0_f32,
            false,
        ),
        FocusDirection::Down => (
            origin.center[1],
            origin.center[0],
            origin.size[0].max(0.0) * 0.5,
            1.0_f32,
            true,
        ),
        FocusDirection::Up => (
            origin.center[1],
            origin.center[0],
            origin.size[0].max(0.0) * 0.5,
            -1.0_f32,
            true,
        ),
    };

    let mut best_id: Option<u64> = None;
    let mut best_score = f32::INFINITY;

    for cand in candidates {
        if cand.id == origin.id {
            continue;
        }
        let (cand_p, cand_s, cand_primary_size, cand_secondary_size) = if is_vertical {
            (cand.center[1], cand.center[0], cand.size[1], cand.size[0])
        } else {
            (cand.center[0], cand.center[1], cand.size[0], cand.size[1])
        };
        let primary = (cand_p - orig_p) * sign;
        if !(primary >= MIN_ADVANCE_PX && primary < best_score) {
            continue;
        }
        let perp = (cand_s - orig_s).abs();
        if !perp.is_finite() || !cand_primary_size.is_finite() || !cand_secondary_size.is_finite() {
            continue;
        }
        let cand_half = cand_secondary_size.max(0.0) * 0.5;
        // Prefer candidates overlapping along the orthogonal band (true row/column alignment).
        let penalty = if perp <= origin_half + cand_half {
            ORTHOGONAL_PENALTY * 0.5
        } else {
            ORTHOGONAL_PENALTY
        };
        let score = primary + perp * penalty;
        if score < best_score {
            best_score = score;
            best_id = Some(cand.id);
        }
    }
    best_id
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn focus_scope_stack_traps_and_restores_opener() {
        let mut stack = FocusScopeStack::default();
        assert!(stack.allows(Some(1)));
        stack.push(2, Some(42), true);
        assert!(stack.is_trapped());
        assert!(!stack.allows(Some(1)));
        assert!(stack.allows(Some(2)));
        let popped = stack.pop().expect("popped frame");
        assert_eq!(popped.return_focus_id, Some(42));
        assert!(!stack.is_trapped());
    }

    #[test]
    fn roving_group_honors_rtl_wrapping() {
        let mut g = RovingGroup {
            active_index: 0,
            count: 3,
            orientation: RovingOrientation::Horizontal,
            wrap: true,
        };
        assert_eq!(g.step(FocusDirection::Right, false), Some(1));
        assert_eq!(g.step(FocusDirection::Right, true), Some(0));
        assert_eq!(g.end(), Some(2));
    }
}
