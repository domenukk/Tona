//! Accessible interactive data display widgets: [`DataTable`], [`DataTableColumn`],
//! [`DataTableState`], [`TreeItemSpec`], and [`TreeView`].

use core::cmp::Ordering;

use bevy::{ecs::hierarchy::ChildSpawnerCommands, prelude::*};
use bevy_picking::prelude::PointerClick;
use vut_core::{MIN_TOUCH_TARGET_PX, TextRole};

use crate::{
    Button, Interaction,
    accessibility::{A11yNode, A11yRole, VutA11yToggleExpand},
    environment::VutEnvironment,
    focus::{FocusActivate, next_auto_tab_index},
    style::{HasModifier, Modifier},
    theme::{BorderRole, InkRole, RadiusRole, SurfaceRole, ThemedStyle},
    touch::TouchTargetMinimum,
    widget::Widget,
};

/// Active sort direction for a [`DataTable`] column.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DataTableSortDirection {
    /// Original insertion order.
    #[default]
    None,
    /// Smallest to largest / A to Z.
    Ascending,
    /// Largest to smallest / Z to A.
    Descending,
}

impl DataTableSortDirection {
    /// Cycles `None -> Ascending -> Descending -> None`.
    #[must_use]
    pub const fn cycle(self) -> Self {
        match self {
            Self::None => Self::Ascending,
            Self::Ascending => Self::Descending,
            Self::Descending => Self::None,
        }
    }
}

/// Row selection mode for [`DataTable`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DataTableSelectionMode {
    /// Display-only rows (non-selectable).
    None,
    /// At most one selected row at a time.
    #[default]
    Single,
    /// Multiple rows selectable simultaneously.
    Multi,
}

/// Message emitted whenever [`DataTable`] row selection changes.
#[derive(Message, Debug, Clone, PartialEq, Eq)]
pub struct DataTableSelectionChanged {
    /// Table entity.
    pub table: Entity,
    /// Selected original row indices (sorted ascending).
    pub selected_rows: Vec<usize>,
}

/// Column descriptor for [`DataTable`].
#[derive(Debug, Clone)]
pub struct DataTableColumn {
    /// Non-truncating header label.
    pub header: String,
    /// Relative flex weight (`1.0` default).
    pub flex_grow: f32,
    /// Right-aligned tabular numeric column flag.
    pub numeric: bool,
    /// Whether clicking this header sorts rows (`true` by default).
    pub sortable: bool,
}

impl DataTableColumn {
    /// Standard left-aligned text column.
    #[must_use]
    pub fn text(header: impl Into<String>, flex_grow: f32) -> Self {
        Self {
            header: header.into(),
            flex_grow: flex_grow.max(0.2),
            numeric: false,
            sortable: true,
        }
    }

    /// Tabular right-aligned numeric column.
    #[must_use]
    pub fn numeric(header: impl Into<String>, flex_grow: f32) -> Self {
        Self {
            header: header.into(),
            flex_grow: flex_grow.max(0.2),
            numeric: true,
            sortable: true,
        }
    }
}

/// Live interactive state for a [`DataTable`] (sorting, selection, and row virtualization window).
#[derive(Component, Debug, Clone)]
pub struct DataTableState {
    /// Column specifications.
    pub columns: Vec<DataTableColumn>,
    /// Original row data.
    pub rows: Vec<Vec<String>>,
    /// Active sorted row index mapping into `rows`.
    pub sorted_order: Vec<usize>,
    /// Currently sorted column index, if any.
    pub sort_column: Option<usize>,
    /// Current sort direction.
    pub sort_direction: DataTableSortDirection,
    /// Row selection behavior.
    pub selection_mode: DataTableSelectionMode,
    /// Selected original row indices.
    pub selected_rows: Vec<usize>,
    /// First visible row index when virtualized.
    pub window_start: usize,
    /// Maximum rendered row slots (`None` = render all rows).
    pub max_visible_rows: Option<usize>,
}

impl DataTableState {
    /// Toggles sorting on `column` and recomputes `sorted_order`.
    pub fn toggle_sort(&mut self, column: usize) {
        let Some(col) = self.columns.get(column) else {
            return;
        };
        if !col.sortable {
            return;
        }
        let next_dir = if self.sort_column == Some(column) {
            self.sort_direction.cycle()
        } else {
            DataTableSortDirection::Ascending
        };
        self.sort_direction = next_dir;
        self.sort_column = (next_dir != DataTableSortDirection::None).then_some(column);
        self.recompute_order();
    }

    /// Recomputes `sorted_order` from `sort_column` and `sort_direction`.
    pub fn recompute_order(&mut self) {
        self.sorted_order = (0..self.rows.len()).collect();
        let Some(col_idx) = self.sort_column else {
            return;
        };
        let is_numeric = self.columns.get(col_idx).is_some_and(|c| c.numeric);
        let descending = self.sort_direction == DataTableSortDirection::Descending;
        self.sorted_order.sort_by(|&a, &b| {
            let va = self
                .rows
                .get(a)
                .and_then(|r| r.get(col_idx))
                .map_or("", String::as_str);
            let vb = self
                .rows
                .get(b)
                .and_then(|r| r.get(col_idx))
                .map_or("", String::as_str);
            let ord = if is_numeric {
                parse_leading_number(va)
                    .zip(parse_leading_number(vb))
                    .map_or_else(|| cmp_ci(va, vb), |(na, nb)| na.total_cmp(&nb))
            } else {
                cmp_ci(va, vb)
            };
            if descending { ord.reverse() } else { ord }
        });
    }

    /// Selects or toggles `original_row` according to `selection_mode`.
    pub fn toggle_select_row(&mut self, original_row: usize) -> bool {
        if original_row >= self.rows.len() {
            return false;
        }
        match self.selection_mode {
            DataTableSelectionMode::None => false,
            DataTableSelectionMode::Single => {
                if self.selected_rows.as_slice() == [original_row] {
                    self.selected_rows.clear();
                } else {
                    self.selected_rows.clear();
                    self.selected_rows.push(original_row);
                }
                true
            }
            DataTableSelectionMode::Multi => {
                if let Some(pos) = self.selected_rows.iter().position(|&r| r == original_row) {
                    self.selected_rows.remove(pos);
                } else {
                    self.selected_rows.push(original_row);
                    self.selected_rows.sort_unstable();
                }
                true
            }
        }
    }

    /// Scrolls the virtualized row window by `delta_rows` rows.
    pub fn scroll_window(&mut self, delta_rows: isize) {
        let Some(cap) = self.max_visible_rows else {
            return;
        };
        let max_start = self.sorted_order.len().saturating_sub(cap);
        let next = self.window_start.saturating_add_signed(delta_rows);
        self.window_start = next.min(max_start);
    }
}

fn cmp_ci(a: &str, b: &str) -> Ordering {
    a.to_ascii_lowercase().cmp(&b.to_ascii_lowercase())
}

fn parse_leading_number(s: &str) -> Option<f64> {
    let trimmed = s.trim().trim_start_matches(['$', '€', '£', '+']);
    let end = trimmed
        .find(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-'))
        .unwrap_or(trimmed.len());
    let num_slice = trimmed.get(..end)?;
    match num_slice.parse::<f64>() {
        Ok(val) => Some(val),
        Err(err) => {
            tracing::trace!(num_slice, ?err, "Falling back to lexical DataTable sort");
            None
        }
    }
}

/// Marker linking a clickable column header back to its [`DataTableState`].
#[derive(Component, Debug, Clone, Copy)]
pub(in crate::widgets::modern) struct DataTableHeaderMarker {
    /// Owning table entity.
    pub table: Entity,
    /// Column index.
    pub column: usize,
}

/// Marker on header label text so sort indicators (`^` / `v`) update live.
#[derive(Component, Debug, Clone, Copy)]
pub(in crate::widgets::modern) struct DataTableHeaderText {
    /// Owning table entity.
    pub table: Entity,
    /// Column index.
    pub column: usize,
}

/// Marker linking a rendered row slot back to its [`DataTableState`].
#[derive(Component, Debug, Clone, Copy)]
pub(in crate::widgets::modern) struct DataTableRowMarker {
    /// Owning table entity.
    pub table: Entity,
    /// Visual row slot index (`0..visible_rows`).
    pub slot: usize,
}

/// Marker on rendered body cell text for zero-respawn sort & virtualization updates.
#[derive(Component, Debug, Clone, Copy)]
pub(in crate::widgets::modern) struct DataTableCellText {
    /// Owning table entity.
    pub table: Entity,
    /// Visual row slot index.
    pub slot: usize,
    /// Column index.
    pub column: usize,
}

/// Accessible interactive data table with sticky headers, sortable columns, selectable rows,
/// scrollable body, optional row virtualization, and OpenType tabular numeric columns.
#[derive(Debug)]
pub struct DataTable {
    /// Column specifications.
    pub columns: Vec<DataTableColumn>,
    /// Row cell strings (matching `columns.len()`).
    pub rows: Vec<Vec<String>>,
    /// Row selection mode (`Single` default).
    pub selection_mode: DataTableSelectionMode,
    /// Optional fixed visible row window for virtualizing large tables.
    pub max_visible_rows: Option<usize>,
    /// Optional maximum height of the scrollable table body in logical px.
    pub max_body_height_px: Option<f32>,
    /// Style modifier.
    pub modifier: Modifier,
}

impl DataTable {
    /// Creates a new interactive data table.
    #[must_use]
    pub const fn new(columns: Vec<DataTableColumn>, rows: Vec<Vec<String>>) -> Self {
        Self {
            columns,
            rows,
            selection_mode: DataTableSelectionMode::Single,
            max_visible_rows: None,
            max_body_height_px: None,
            modifier: Modifier::new(),
        }
    }

    /// Configures row selection behavior (`None`, `Single`, or `Multi`).
    #[must_use]
    pub const fn selection_mode(mut self, mode: DataTableSelectionMode) -> Self {
        self.selection_mode = mode;
        self
    }

    /// Enables windowed row virtualization capped at `max_rows` rendered row slots.
    #[must_use]
    pub const fn max_visible_rows(mut self, max_rows: usize) -> Self {
        self.max_visible_rows = Some(if max_rows == 0 { 1 } else { max_rows });
        self
    }

    /// Sets a maximum scrollable body height below the sticky column header.
    #[must_use]
    pub const fn max_body_height(mut self, height_px: f32) -> Self {
        self.max_body_height_px = Some(height_px);
        self
    }
}

impl HasModifier for DataTable {
    fn modifier_mut(&mut self) -> &mut Modifier {
        &mut self.modifier
    }
}

fn table_row_node(v_pad_rem: f32) -> Node {
    Node {
        flex_direction: FlexDirection::Row,
        width: Val::Percent(100.0),
        padding: UiRect::axes(Val::Rem(0.75), Val::Rem(v_pad_rem)),
        column_gap: Val::Rem(0.5),
        align_items: AlignItems::Center,
        ..default()
    }
}

fn spawn_header_cell(
    hdr: &mut ChildSpawnerCommands<'_>,
    table_id: Entity,
    c_idx: usize,
    col: &DataTableColumn,
) {
    let justify = if col.numeric {
        JustifyContent::FlexEnd
    } else {
        JustifyContent::FlexStart
    };
    let mut cell_cmd = hdr.spawn((
        Button,
        Node {
            flex_grow: col.flex_grow,
            flex_basis: Val::Px(0.0),
            min_height: Val::Px(28.0),
            justify_content: justify,
            align_items: AlignItems::Center,
            ..default()
        },
        TouchTargetMinimum {
            pointer_min: Vec2::new(40.0, 28.0),
            touch_min: Vec2::new(48.0, MIN_TOUCH_TARGET_PX),
        },
        Interaction::None,
        DataTableHeaderMarker {
            table: table_id,
            column: c_idx,
        },
        A11yNode::new(A11yRole::ColumnHeader).label(col.header.clone()),
        next_auto_tab_index(),
    ));
    cell_cmd.with_children(|cell| {
        cell.spawn((
            Text::new(col.header.clone()),
            ThemedStyle::text(TextRole::Caption, InkRole::OnSurfaceMuted),
            DataTableHeaderText {
                table: table_id,
                column: c_idx,
            },
            Pickable::IGNORE,
        ));
    });
    cell_cmd.observe(on_table_header_click);
    cell_cmd.observe(on_table_header_activate);
}

fn spawn_body_row(
    body: &mut ChildSpawnerCommands<'_>,
    table_id: Entity,
    slot: usize,
    columns: &[DataTableColumn],
    cells: &[String],
) {
    let surface = if slot % 2 == 1 {
        SurfaceRole::ContainerLow
    } else {
        SurfaceRole::Transparent
    };
    let mut row_cmd = body.spawn((
        Button,
        table_row_node(0.45),
        TouchTargetMinimum {
            pointer_min: Vec2::new(64.0, 30.0),
            touch_min: Vec2::new(64.0, MIN_TOUCH_TARGET_PX),
        },
        ThemedStyle {
            surface: Some(surface),
            interactive_state_layer: true,
            force_borderless: true,
            ..default()
        },
        DataTableRowMarker {
            table: table_id,
            slot,
        },
        A11yNode::new(A11yRole::Row).label(format!("Row {}", slot + 1)),
        next_auto_tab_index(),
    ));
    row_cmd.with_children(|row| {
        for (c_idx, col) in columns.iter().enumerate() {
            let val = cells.get(c_idx).map_or_else(String::new, String::clone);
            let text_role = if col.numeric {
                TextRole::Numeric
            } else {
                TextRole::BodySm
            };
            let justify = if col.numeric {
                JustifyContent::FlexEnd
            } else {
                JustifyContent::FlexStart
            };
            row.spawn((
                Node {
                    flex_grow: col.flex_grow,
                    flex_basis: Val::Px(0.0),
                    justify_content: justify,
                    ..default()
                },
                A11yNode::new(A11yRole::Cell).label(val.clone()),
                Pickable::IGNORE,
            ))
            .with_children(|cell| {
                cell.spawn((
                    Text::new(val),
                    ThemedStyle::text(text_role, InkRole::OnSurface),
                    DataTableCellText {
                        table: table_id,
                        slot,
                        column: c_idx,
                    },
                    Pickable::IGNORE,
                ));
            });
        }
    });
    row_cmd.observe(on_table_row_click);
    row_cmd.observe(on_table_row_activate);
}

impl Widget for DataTable {
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, _: &VutEnvironment) -> Entity {
        let sorted_order: Vec<usize> = (0..self.rows.len()).collect();
        let visible_slots = self
            .max_visible_rows
            .map_or(self.rows.len(), |cap| cap.min(self.rows.len()));
        let columns = self.columns.clone();
        let rows = self.rows.clone();
        let max_body_height_px = self.max_body_height_px;

        let mut cmd = parent.spawn((
            Node {
                flex_direction: FlexDirection::Column,
                width: Val::Percent(100.0),
                overflow: Overflow::clip(),
                ..default()
            },
            ThemedStyle {
                surface: Some(SurfaceRole::Container),
                border: Some(BorderRole::OutlineSubtle),
                radius: Some(RadiusRole::Md),
                ..default()
            },
            DataTableState {
                columns: self.columns,
                rows: self.rows,
                sorted_order,
                sort_column: None,
                sort_direction: DataTableSortDirection::None,
                selection_mode: self.selection_mode,
                selected_rows: Vec::new(),
                window_start: 0,
                max_visible_rows: self.max_visible_rows,
            },
            A11yNode::new(A11yRole::Table).label("Data Table"),
        ));
        self.modifier.apply(&mut cmd);
        let table_id = cmd.id();

        cmd.with_children(|table| {
            // Sticky header row
            table
                .spawn((
                    table_row_node(0.5),
                    ThemedStyle {
                        surface: Some(SurfaceRole::ContainerHigh),
                        ..default()
                    },
                    A11yNode::new(A11yRole::Row),
                ))
                .with_children(|hdr| {
                    for (c_idx, col) in columns.iter().enumerate() {
                        spawn_header_cell(hdr, table_id, c_idx, col);
                    }
                });

            // Scrollable body container
            let mut body_node = Node {
                flex_direction: FlexDirection::Column,
                width: Val::Percent(100.0),
                overflow: Overflow::scroll(),
                ..default()
            };
            if let Some(h) = max_body_height_px {
                body_node.max_height = Val::Px(h.max(60.0));
            }
            table.spawn(body_node).with_children(|body| {
                for slot in 0..visible_slots {
                    let row_cells = rows.get(slot).map_or(&[][..], Vec::as_slice);
                    spawn_body_row(body, table_id, slot, &columns, row_cells);
                }
            });
        });

        table_id
    }
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
fn on_table_header_click(
    trigger: On<'_, '_, PointerClick>,
    headers: Query<'_, '_, &DataTableHeaderMarker>,
    arena: Option<Res<'_, crate::touch::TouchGestureArena>>,
    mut tables: Query<'_, '_, &mut DataTableState>,
) {
    if crate::touch::should_suppress_touch_click(
        trigger.pointer.id,
        trigger.entity,
        arena.as_deref(),
    ) {
        return;
    }
    if let Ok(hdr) = headers.get(trigger.entity)
        && let Ok(mut state) = tables.get_mut(hdr.table)
    {
        state.toggle_sort(hdr.column);
    }
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
fn on_table_header_activate(
    trigger: On<'_, '_, FocusActivate>,
    headers: Query<'_, '_, &DataTableHeaderMarker>,
    mut tables: Query<'_, '_, &mut DataTableState>,
) {
    if let Ok(hdr) = headers.get(trigger.target)
        && let Ok(mut state) = tables.get_mut(hdr.table)
    {
        state.toggle_sort(hdr.column);
    }
}

fn handle_row_select(
    row_entity: Entity,
    rows: &Query<'_, '_, &DataTableRowMarker>,
    tables: &mut Query<'_, '_, &mut DataTableState>,
    out: &mut MessageWriter<'_, DataTableSelectionChanged>,
) {
    let Ok(marker) = rows.get(row_entity) else {
        return;
    };
    let Ok(mut state) = tables.get_mut(marker.table) else {
        return;
    };
    let order_idx = state.window_start + marker.slot;
    if let Some(&orig_row) = state.sorted_order.get(order_idx)
        && state.toggle_select_row(orig_row)
    {
        out.write(DataTableSelectionChanged {
            table: marker.table,
            selected_rows: state.selected_rows.clone(),
        });
    }
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
fn on_table_row_click(
    trigger: On<'_, '_, PointerClick>,
    rows: Query<'_, '_, &DataTableRowMarker>,
    arena: Option<Res<'_, crate::touch::TouchGestureArena>>,
    mut tables: Query<'_, '_, &mut DataTableState>,
    mut out: MessageWriter<'_, DataTableSelectionChanged>,
) {
    if crate::touch::should_suppress_touch_click(
        trigger.pointer.id,
        trigger.entity,
        arena.as_deref(),
    ) {
        return;
    }
    handle_row_select(trigger.entity, &rows, &mut tables, &mut out);
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
fn on_table_row_activate(
    trigger: On<'_, '_, FocusActivate>,
    rows: Query<'_, '_, &DataTableRowMarker>,
    mut tables: Query<'_, '_, &mut DataTableState>,
    mut out: MessageWriter<'_, DataTableSelectionChanged>,
) {
    handle_row_select(trigger.target, &rows, &mut tables, &mut out);
}

/// Synchronizes sorted cell text, header sort indicators, and row selection highlights whenever
/// any [`DataTableState`] mutates.
pub(in crate::widgets::modern) fn sync_data_table_visuals(
    tables: Query<'_, '_, (Entity, &DataTableState), Changed<DataTableState>>,
    mut header_texts: Query<'_, '_, (&DataTableHeaderText, &mut Text), Without<DataTableCellText>>,
    mut cell_texts: Query<'_, '_, (&DataTableCellText, &mut Text)>,
    mut rows: Query<'_, '_, (&DataTableRowMarker, &mut ThemedStyle, &mut A11yNode)>,
) {
    for (table_id, state) in &tables {
        for (hdr, mut text) in &mut header_texts {
            if hdr.table != table_id {
                continue;
            }
            let base = state
                .columns
                .get(hdr.column)
                .map_or("", |c| c.header.as_str());
            let indicator = if state.sort_column == Some(hdr.column) {
                match state.sort_direction {
                    DataTableSortDirection::Ascending => " ^",
                    DataTableSortDirection::Descending => " v",
                    DataTableSortDirection::None => "",
                }
            } else {
                ""
            };
            let next = format!("{base}{indicator}");
            if **text != next {
                **text = next;
            }
        }

        for (cell, mut text) in &mut cell_texts {
            if cell.table != table_id {
                continue;
            }
            let order_idx = state.window_start + cell.slot;
            let next = state
                .sorted_order
                .get(order_idx)
                .and_then(|&orig| state.rows.get(orig))
                .and_then(|r| r.get(cell.column))
                .map_or("", String::as_str);
            if **text != next {
                (**text).clear();
                (**text).push_str(next);
            }
        }

        for (row, mut style, mut a11y) in &mut rows {
            if row.table != table_id {
                continue;
            }
            let order_idx = state.window_start + row.slot;
            let selected = state
                .sorted_order
                .get(order_idx)
                .is_some_and(|orig| state.selected_rows.contains(orig));
            style.surface = Some(if selected {
                SurfaceRole::PrimarySoft
            } else if row.slot % 2 == 1 {
                SurfaceRole::ContainerLow
            } else {
                SurfaceRole::Transparent
            });
            a11y.is_selected = selected;
        }
    }
}

/// Hierarchical item entry for [`TreeView`].
#[derive(Debug, Clone)]
pub struct TreeItemSpec {
    /// Node label.
    pub label: String,
    /// Optional metadata tag.
    pub badge: Option<String>,
    /// Nested child nodes.
    pub children: Vec<Self>,
    /// Initial expanded state.
    pub expanded: bool,
}

impl TreeItemSpec {
    /// Creates a leaf tree item.
    #[must_use]
    pub fn leaf(label: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            badge: None,
            children: Vec::new(),
            expanded: false,
        }
    }

    /// Creates a branch tree item with nested `children`.
    #[must_use]
    pub fn branch(label: impl Into<String>, children: Vec<Self>) -> Self {
        Self {
            label: label.into(),
            badge: None,
            children,
            expanded: true,
        }
    }
}

/// Hierarchical expandable [`TreeView`] (`A11yRole::Tree` + `TreeItem`) for IDEs, inspectors,
/// file browsers, and inventories.
#[derive(Debug)]
pub struct TreeView {
    /// Top-level root items.
    pub items: Vec<TreeItemSpec>,
    /// Style modifier.
    pub modifier: Modifier,
}

impl TreeView {
    /// Creates a tree view from top-level items.
    #[must_use]
    pub const fn new(items: Vec<TreeItemSpec>) -> Self {
        Self {
            items,
            modifier: Modifier::new(),
        }
    }
}

impl HasModifier for TreeView {
    fn modifier_mut(&mut self) -> &mut Modifier {
        &mut self.modifier
    }
}

impl Widget for TreeView {
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, _: &VutEnvironment) -> Entity {
        let mut cmd = parent.spawn((
            Node {
                flex_direction: FlexDirection::Column,
                width: Val::Percent(100.0),
                row_gap: Val::Px(2.0),
                padding: UiRect::all(Val::Rem(0.5)),
                ..default()
            },
            ThemedStyle {
                surface: Some(SurfaceRole::Transparent),
                radius: Some(RadiusRole::Md),
                ..default()
            },
            A11yNode::new(A11yRole::Tree).label("Tree View"),
        ));
        self.modifier.apply(&mut cmd);
        cmd.with_children(|p| {
            for item in self.items {
                spawn_tree_node(p, item, 0);
            }
        });
        cmd.id()
    }
}

/// Component linking an expandable [`TreeView`] branch row to its child container and chevron icon.
#[derive(Component, Clone, Copy, Debug)]
pub struct TreeBranchTargets {
    /// Child container entity.
    pub kids: Entity,
    /// Chevron icon entity.
    pub glyph: Entity,
    /// Row entity itself.
    pub row: Entity,
}

fn set_tree_branch_open(
    targets: TreeBranchTargets,
    next_open: bool,
    nodes: &mut Query<'_, '_, &mut Node>,
    icons: &mut Query<'_, '_, &mut crate::surfaces::VutIconSurface>,
    a11y_q: &mut Query<'_, '_, &mut A11yNode>,
) {
    if let Ok(mut n) = nodes.get_mut(targets.kids) {
        n.display = if next_open {
            Display::Flex
        } else {
            Display::None
        };
        if let Ok(mut ic) = icons.get_mut(targets.glyph) {
            ic.glyph = Some(if next_open {
                vut_core::IconGlyph::ChevronDown
            } else {
                vut_core::IconGlyph::ChevronRight
            });
        }
        if let Ok(mut a) = a11y_q.get_mut(targets.row) {
            a.is_expanded = Some(next_open);
        }
    }
}

fn toggle_tree_branch(
    targets: TreeBranchTargets,
    nodes: &mut Query<'_, '_, &mut Node>,
    icons: &mut Query<'_, '_, &mut crate::surfaces::VutIconSurface>,
    a11y_q: &mut Query<'_, '_, &mut A11yNode>,
) {
    let next_open = nodes
        .get(targets.kids)
        .is_ok_and(|n| n.display == Display::None);
    set_tree_branch_open(targets, next_open, nodes, icons, a11y_q);
}

/// Handles `AccessKit` `Expand` / `Collapse` requests on [`TreeView`] rows.
pub fn handle_tree_a11y_expand(
    mut events: MessageReader<'_, '_, VutA11yToggleExpand>,
    branches: Query<'_, '_, &TreeBranchTargets>,
    mut nodes: Query<'_, '_, &mut Node>,
    mut icons: Query<'_, '_, &mut crate::surfaces::VutIconSurface>,
    mut a11y_q: Query<'_, '_, &mut A11yNode>,
) {
    for ev in events.read() {
        if let Ok(&targets) = branches.get(ev.target) {
            set_tree_branch_open(targets, ev.expand, &mut nodes, &mut icons, &mut a11y_q);
        }
    }
}

fn spawn_tree_row(
    wrap: &mut ChildSpawnerCommands<'_>,
    label: String,
    indent: f32,
    has_kids: bool,
    expanded: bool,
) -> (Entity, Entity) {
    let mut a11y_item = A11yNode::new(A11yRole::TreeItem).label(label.clone());
    if has_kids {
        a11y_item = a11y_item.expanded(expanded);
    }
    let mut row = wrap.spawn((
        Node {
            flex_direction: FlexDirection::Row,
            align_items: AlignItems::Center,
            column_gap: Val::Px(6.0),
            min_height: Val::Px(28.0),
            padding: UiRect::new(
                Val::Px(8.0 + indent),
                Val::Px(8.0),
                Val::Px(3.0),
                Val::Px(3.0),
            ),
            ..default()
        },
        TouchTargetMinimum {
            pointer_min: Vec2::new(64.0, 28.0),
            touch_min: Vec2::new(64.0, MIN_TOUCH_TARGET_PX),
        },
        Button,
        Interaction::None,
        ThemedStyle {
            surface: Some(SurfaceRole::Transparent),
            radius: Some(RadiusRole::Sm),
            interactive_state_layer: true,
            force_borderless: true,
            ..default()
        },
        a11y_item,
        next_auto_tab_index(),
    ));
    let row_id = row.id();
    let mut glyph_id = Entity::PLACEHOLDER;
    row.with_children(|r| {
        let (glyph, sz, ink) = match (has_kids, expanded) {
            (false, _) => (vut_core::IconGlyph::Dot, 9.0, InkRole::OnSurfaceSubtle),
            (true, true) => (
                vut_core::IconGlyph::ChevronDown,
                12.0,
                InkRole::OnSurfaceMuted,
            ),
            (true, false) => (
                vut_core::IconGlyph::ChevronRight,
                12.0,
                InkRole::OnSurfaceMuted,
            ),
        };
        glyph_id = r
            .spawn((
                Node {
                    width: Val::Px(sz),
                    height: Val::Px(sz),
                    flex_shrink: 0.0,
                    ..default()
                },
                crate::surfaces::VutIconSurface {
                    glyph: Some(glyph),
                    ink,
                    color_override: None,
                    stroke: 0.13,
                    mirror_in_rtl: true,
                    opacity: 1.0,
                },
                Pickable::IGNORE,
            ))
            .id();
        r.spawn((
            Text::new(label),
            ThemedStyle::text(TextRole::BodySm, InkRole::OnSurface),
            Pickable::IGNORE,
        ));
    });
    (row_id, glyph_id)
}

fn spawn_tree_node(parent: &mut ChildSpawnerCommands<'_>, item: TreeItemSpec, depth: usize) {
    let has_kids = !item.children.is_empty();
    let [lo, hi, ..] = depth.min(usize::from(u16::MAX)).to_le_bytes();
    let indent = f32::from(u16::from_le_bytes([lo, hi])) * 14.0;
    let expanded = item.expanded;

    parent
        .spawn(Node {
            flex_direction: FlexDirection::Column,
            width: Val::Percent(100.0),
            ..default()
        })
        .with_children(|wrap| {
            let (row_id, glyph_id) = spawn_tree_row(wrap, item.label, indent, has_kids, expanded);

            if has_kids {
                let kids_ent = wrap
                    .spawn(Node {
                        display: if expanded {
                            Display::Flex
                        } else {
                            Display::None
                        },
                        flex_direction: FlexDirection::Column,
                        width: Val::Percent(100.0),
                        ..default()
                    })
                    .with_children(|k| {
                        for child in item.children {
                            spawn_tree_node(k, child, depth + 1);
                        }
                    })
                    .id();

                let targets = TreeBranchTargets {
                    kids: kids_ent,
                    glyph: glyph_id,
                    row: row_id,
                };
                wrap.commands().entity(row_id).insert(targets);
                wrap.commands().entity(row_id).observe(
                    move |trigger: On<'_, '_, PointerClick>,
                          arena: Option<Res<'_, crate::touch::TouchGestureArena>>,
                          mut nodes: Query<'_, '_, &mut Node>,
                          mut icons: Query<'_, '_, &mut crate::surfaces::VutIconSurface>,
                          mut a11y_q: Query<'_, '_, &mut A11yNode>| {
                        if crate::touch::should_suppress_touch_click(
                            trigger.pointer.id,
                            trigger.entity,
                            arena.as_deref(),
                        ) {
                            return;
                        }
                        toggle_tree_branch(targets, &mut nodes, &mut icons, &mut a11y_q);
                    },
                );
                wrap.commands().entity(row_id).observe(
                    move |_: On<'_, '_, FocusActivate>,
                          mut nodes: Query<'_, '_, &mut Node>,
                          mut icons: Query<'_, '_, &mut crate::surfaces::VutIconSurface>,
                          mut a11y_q: Query<'_, '_, &mut A11yNode>| {
                        toggle_tree_branch(targets, &mut nodes, &mut icons, &mut a11y_q);
                    },
                );
            }
        });
}
