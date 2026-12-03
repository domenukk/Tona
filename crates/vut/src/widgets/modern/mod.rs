//! Modern generic UI widget primitives for mobile apps, desktop apps, web apps, and 2D/3D games.
//!
//! Every widget in this module is 100% tokenized via [`crate::theme::ThemedStyle`], enforces
//! `>= 48 dp` touch ergonomics via [`crate::touch::TouchTargetMinimum`], emits complete
//! `AccessKit` semantics, supports keyboard/gamepad focus, and contains zero hardcoded colors.

pub mod adaptive;
pub mod controls;
pub mod disclosure_and_color;
pub mod navigation_and_data;
pub mod surfaces;
#[cfg(test)]
mod tests;

pub use adaptive::{AdaptiveScaffold, AdaptiveScaffoldState};
use bevy::prelude::*;
pub use controls::{
    Checkbox, CheckboxState, RangeSlider, RangeSliderState, SegmentedControl, SegmentedControlState,
};
pub use disclosure_and_color::{
    Accordion, AccordionState, ColorPicker, ColorPickerState, Skeleton,
};
pub use navigation_and_data::{
    BottomSheet, BottomSheetState, DataTable, DataTableColumn, DataTableSelectionChanged,
    DataTableSelectionMode, DataTableSortDirection, DataTableState, Drawer, DrawerSide,
    DrawerState, NavItem, NavigationBar, NavigationItemReselected, NavigationRail, NavigationState,
    TreeItemSpec, TreeView,
};
pub use surfaces::{
    BodyText, Heading, IconButton, NumericReadout, Surface, UiButton, UiButtonState,
};

/// Plugin registering interactive update systems for all modern generic VUT v2 widgets.
#[derive(Debug, Default, Clone, Copy)]
pub struct VutModernWidgetsPlugin;

type SheetOrDrawerFilter = Or<(With<BottomSheetState>, With<DrawerState>)>;

fn has_sheet_or_drawer(q: Query<'_, '_, (), SheetOrDrawerFilter>) -> bool {
    !q.is_empty()
}

impl Plugin for VutModernWidgetsPlugin {
    fn build(&self, app: &mut App) {
        use bevy::ecs::schedule::common_conditions::any_with_component;

        app.add_message::<DataTableSelectionChanged>();
        app.add_message::<NavigationItemReselected>();
        app.add_systems(
            Update,
            (
                controls::sync_checkbox_visuals.run_if(any_with_component::<CheckboxState>),
                controls::handle_segmented_control_navigation
                    .run_if(any_with_component::<SegmentedControlState>),
                controls::sync_segmented_control_visuals
                    .run_if(any_with_component::<SegmentedControlState>),
                (
                    controls::handle_range_slider_touch_capture
                        .before(crate::widgets::scroll_view::touch::handle_widget_scroll_touch)
                        .before(crate::scroll::ScrollTouchSet),
                    controls::handle_range_slider_keyboard,
                    controls::sync_range_slider_visuals,
                )
                    .chain()
                    .run_if(any_with_component::<RangeSliderState>),
                disclosure_and_color::animate_skeleton_shimmer
                    .run_if(any_with_component::<disclosure_and_color::SkeletonMarker>),
                disclosure_and_color::handle_accordion_a11y_expand
                    .run_if(any_with_component::<disclosure_and_color::AccordionTargets>),
                navigation_and_data::sync_navigation_visuals
                    .run_if(any_with_component::<NavigationState>),
                navigation_and_data::sync_sheet_and_drawer_open_state.run_if(has_sheet_or_drawer),
                navigation_and_data::sync_data_table_visuals
                    .run_if(any_with_component::<DataTableState>),
                navigation_and_data::handle_tree_a11y_expand
                    .run_if(any_with_component::<navigation_and_data::TreeBranchTargets>),
            ),
        )
        .add_systems(
            PostUpdate,
            (
                adaptive::sync_adaptive_scaffolds
                    .run_if(any_with_component::<AdaptiveScaffoldState>)
                    .before(bevy::ui::UiSystems::Layout),
                controls::sync_segmented_control_label_ink
                    .run_if(any_with_component::<SegmentedControlState>)
                    .after(crate::animations::update_sliding_indicators),
            ),
        );
    }
}
