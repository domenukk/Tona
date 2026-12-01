//! Responsive & fixed multi-column CSS-grid layout container (`Grid`).
//!
//! Uses native Taffy `Display::Grid` (`RepeatedGridTrack::flex`) for exact equal-fraction tracks
//! and supports live container-width auto-fitting (`Grid::min_column_width`), breakpoint maps
//! (`Grid::adaptive_cards`), `4 dp` deadband hysteresis (zero edge jitter), and optional
//! GPU-accelerated [`FlipLayout`](crate::animations::FlipLayout) card reflow (`Grid::animate_reflow`).

use bevy::{
    ecs::hierarchy::ChildSpawnerCommands,
    prelude::*,
    ui::{ComputedNode, RepeatedGridTrack},
};
use vut_core::{ContainerBreakpoint, MAX_RESPONSIVE_GRID_COLUMNS, ResponsiveColumns};

use crate::{
    animations::FlipLayout,
    environment::VutEnvironment,
    style::{HasModifier, Modifier},
    widget::{Widget, WidgetTuple},
};

/// Multi-column grid container supporting static columns, auto-fit `min_column_width` reflow
/// (collapsing smoothly to a single column as a window or pane narrows), and class breakpoints.
///
/// # Example
///
/// ```
/// use vut::widgets::grid::Grid;
///
/// let _static_grid = Grid::new().columns(3).gap(8.0);
/// let _responsive = Grid::auto_fit(200.0)
///     .max_columns(4)
///     .gap(12.0)
///     .animate_reflow(true);
/// ```
#[derive(Debug)]
pub struct Grid<C: WidgetTuple = ()> {
    /// Style & layout modifier.
    pub modifier: Modifier,
    /// Child widgets placed in grid cells.
    pub children: C,
    /// Column sizing rule (`Fixed`, `AutoFit`, or `ByClass`).
    pub rule: ResponsiveColumns,
    /// Vertical gap between rows in logical pixels.
    pub row_gap: f32,
    /// Horizontal gap between columns in logical pixels.
    pub col_gap: f32,
    /// When `true`, attaches zero-lag GPU [`FlipLayout`] to child items so column changes glide.
    pub animate_reflow: bool,
}

impl Grid<()> {
    /// Creates a new `Grid` defaulting to 2 equal columns and zero gap.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            modifier: Modifier::new(),
            children: (),
            rule: ResponsiveColumns::Fixed(2),
            row_gap: 0.0,
            col_gap: 0.0,
            animate_reflow: false,
        }
    }

    /// Creates a responsive container-query grid fitting as many `>= min_col_dp` columns as fit,
    /// collapsing cleanly down to 1 column when dragged narrower.
    #[must_use]
    pub fn auto_fit(min_col_dp: f32) -> Self {
        Self {
            modifier: Modifier::new().fill_width(),
            children: (),
            rule: ResponsiveColumns::auto_fit(min_col_dp, 6),
            row_gap: 12.0,
            col_gap: 12.0,
            animate_reflow: false,
        }
    }

    /// Creates a class-adaptive grid (`1` col phone, `2` foldable/tablet, `3` desktop, `4` wide).
    #[must_use]
    pub fn adaptive_cards() -> Self {
        Self {
            modifier: Modifier::new().fill_width(),
            children: (),
            rule: ResponsiveColumns::adaptive_cards(),
            row_gap: 12.0,
            col_gap: 12.0,
            animate_reflow: false,
        }
    }
}

impl<C: WidgetTuple> Grid<C> {
    /// Sets the child widgets for this grid.
    #[must_use]
    pub fn children<C2: WidgetTuple>(self, children: C2) -> Grid<C2> {
        Grid {
            modifier: self.modifier,
            children,
            rule: self.rule,
            row_gap: self.row_gap,
            col_gap: self.col_gap,
            animate_reflow: self.animate_reflow,
        }
    }

    /// Sets a fixed number of columns (`1..=16`).
    #[must_use]
    pub const fn columns(mut self, columns: usize) -> Self {
        let clamped = if columns == 0 {
            1
        } else if columns > MAX_RESPONSIVE_GRID_COLUMNS as usize {
            MAX_RESPONSIVE_GRID_COLUMNS
        } else {
            #[expect(
                clippy::cast_possible_truncation,
                reason = "Bounded by MAX_RESPONSIVE_GRID_COLUMNS (16)"
            )]
            let v = columns as u16;
            v
        };
        self.rule = ResponsiveColumns::Fixed(clamped);
        self
    }

    /// Switches this grid to responsive container-width auto-fitting (`>= min_col_dp` per column).
    #[must_use]
    pub const fn min_column_width(mut self, min_col_dp: f32) -> Self {
        let max_c = match self.rule {
            ResponsiveColumns::AutoFit { max_cols, .. } => max_cols,
            ResponsiveColumns::Fixed(n) if n > 1 => n,
            _ => 6,
        };
        self.rule = ResponsiveColumns::auto_fit(min_col_dp, max_c);
        self
    }

    /// Caps the maximum column count when using [`Self::auto_fit`] or [`Self::min_column_width`].
    #[must_use]
    pub const fn max_columns(mut self, max_cols: u16) -> Self {
        if let ResponsiveColumns::AutoFit { min_col_dp, .. } = self.rule {
            self.rule = ResponsiveColumns::auto_fit(min_col_dp, max_cols);
        }
        self
    }

    /// Sets an explicit [`ResponsiveColumns`] strategy.
    #[must_use]
    pub const fn responsive(mut self, rule: ResponsiveColumns) -> Self {
        self.rule = rule;
        self
    }

    /// Enables smooth GPU [`FlipLayout`] gliding on children when column count changes (`0 Hz` idle).
    #[must_use]
    pub const fn animate_reflow(mut self, enabled: bool) -> Self {
        self.animate_reflow = enabled;
        self
    }

    /// Sets the vertical gap between rows in logical pixels.
    #[must_use]
    pub const fn row_gap(mut self, gap: f32) -> Self {
        self.row_gap = gap;
        self
    }

    /// Sets the horizontal gap between columns in logical pixels.
    #[must_use]
    pub const fn col_gap(mut self, gap: f32) -> Self {
        self.col_gap = gap;
        self
    }

    /// Sets both row and column gaps in logical pixels.
    #[must_use]
    pub const fn gap(mut self, gap: f32) -> Self {
        self.row_gap = gap;
        self.col_gap = gap;
        self
    }
}

impl<C: WidgetTuple> HasModifier for Grid<C> {
    fn modifier_mut(&mut self) -> &mut Modifier {
        &mut self.modifier
    }
}

/// Live column & container-breakpoint state tracked on every [`Grid`].
#[derive(Component, Debug, Clone, Copy)]
pub struct GridState {
    /// Currently active column count (`>= 1`).
    pub columns: usize,
    /// Declarative responsive sizing rule.
    pub rule: ResponsiveColumns,
    /// Horizontal gap between columns in logical `dp`.
    pub col_gap_dp: f32,
    /// Hysteresis-filtered container width class (`ByClass` mode).
    pub container_bp: ContainerBreakpoint,
    initialized: bool,
}

impl<C: WidgetTuple> Widget for Grid<C> {
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, env: &VutEnvironment) -> Entity {
        let initial_cols: u16 = match self.rule {
            ResponsiveColumns::Fixed(n) => n.clamp(1, MAX_RESPONSIVE_GRID_COLUMNS),
            ResponsiveColumns::AutoFit { max_cols, .. } => max_cols.clamp(1, 3),
            ResponsiveColumns::ByClass { expanded, .. } => {
                expanded.clamp(1, MAX_RESPONSIVE_GRID_COLUMNS)
            }
        };
        let col_gap = if self.col_gap.is_finite() {
            self.col_gap.max(0.0)
        } else {
            0.0
        };
        let row_gap = if self.row_gap.is_finite() {
            self.row_gap.max(0.0)
        } else {
            0.0
        };
        let animate_reflow = self.animate_reflow;

        let mut cmd = parent.spawn((
            Node {
                display: Display::Grid,
                grid_template_columns: vec![RepeatedGridTrack::flex(initial_cols, 1.0)],
                column_gap: Val::Px(col_gap),
                row_gap: Val::Px(row_gap),
                ..default()
            },
            GridState {
                columns: usize::from(initial_cols),
                rule: self.rule,
                col_gap_dp: col_gap,
                container_bp: ContainerBreakpoint::default(),
                initialized: matches!(self.rule, ResponsiveColumns::Fixed(_)),
            },
        ));

        self.modifier.apply(&mut cmd);
        // Ensure `Display::Grid` stays active after generic `Modifier::apply`.
        let widget_entity = cmd.id();
        cmd.with_children(|p| {
            self.children.spawn_all(p, env);
        });

        cmd.commands().queue(move |world: &mut World| {
            if let Some(mut gnode) = world.get_mut::<Node>(widget_entity)
                && gnode.as_ref().display != Display::None
                && gnode.as_ref().display != Display::Grid
            {
                gnode.display = Display::Grid;
            }
            if animate_reflow
                && let Some(kids) = world.get::<Children>(widget_entity).map(|c| c.to_vec())
            {
                for kid in kids {
                    if world.get::<FlipLayout>(kid).is_none() {
                        world
                            .entity_mut(kid)
                            .insert(FlipLayout::new().with_spring(vut_core::SpringSpec::SNAPPY));
                    }
                }
            }
        });

        widget_entity
    }
}

impl Default for Grid<()> {
    fn default() -> Self {
        Self::new()
    }
}

type DirtyGridFilter = Or<(Added<GridState>, Changed<GridState>, Changed<ComputedNode>)>;

/// Recomputes `grid_template_columns` strictly when a responsive [`Grid`]'s container width
/// crosses a hysteresis-stabilized column threshold (zero CPU or layout cost on idle frames).
pub fn sync_responsive_grids(
    mut grids: Query<'_, '_, (&ComputedNode, &mut GridState, &mut Node), DirtyGridFilter>,
) {
    for (computed, mut state, mut node) in &mut grids {
        if matches!(state.as_ref().rule, ResponsiveColumns::Fixed(_)) {
            continue;
        }
        let inv = {
            let v = computed.inverse_scale_factor();
            if v.is_finite() && v > f32::EPSILON {
                v
            } else {
                1.0
            }
        };
        // Measure inner content box so padding never causes child track overflow.
        let inner_w = computed.content_box().size().x * inv;
        if !inner_w.is_finite() || inner_w <= 1.0 {
            continue;
        }
        let mut bp = state.as_ref().container_bp;
        if state.as_ref().initialized {
            bp.update(inner_w);
        } else {
            bp.class = vut_core::WidthClass::from_width(inner_w);
            bp.last_width = inner_w;
        }
        let prev_u16 = if state.as_ref().initialized {
            u16::try_from(state.as_ref().columns).unwrap_or(1)
        } else {
            0
        };
        let next_u16 =
            state
                .as_ref()
                .rule
                .resolve(inner_w, state.as_ref().col_gap_dp, prev_u16, bp.class);
        let next_cols = usize::from(next_u16);
        let state_changed = !state.as_ref().initialized
            || state.as_ref().columns != next_cols
            || state.as_ref().container_bp.class != bp.class;
        if state_changed {
            let prev_cols = state.as_ref().columns;
            state.columns = next_cols;
            state.container_bp = bp;
            state.initialized = true;
            if prev_cols != next_cols {
                node.grid_template_columns = vec![RepeatedGridTrack::flex(next_u16, 1.0)];
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::VutTestHarness;

    #[test]
    fn test_empty_grid_spawns_and_updates_without_panic() {
        let mut harness = VutTestHarness::new();
        let entity = harness.spawn(Grid::new().columns(3).gap(4.0));
        harness.tick(2);
        assert!(harness.has::<GridState>(entity));
        assert_eq!(harness.get::<GridState>(entity).columns, 3);
        assert_eq!(harness.get::<Node>(entity).display, Display::Grid);
    }
}
