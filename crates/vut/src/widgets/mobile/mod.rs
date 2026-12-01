//! Mobile and hybrid UI component suite.
//!
//! Includes `AppBar`, `ListTile`, `PullToRefreshBar`, adaptive `Select`/`Combobox`,
//! `AlertDialog`, `ToastHost`/`ToastQueue`, `TextArea`, `SearchBar`, `Stepper`,
//! `Carousel`, `Spinner`, `Avatar`, `EmptyState`, `DatePicker`, and `TimePicker`.

pub mod carousel;
pub mod chrome_and_lists;
pub mod date_time;
pub mod feedback_and_pickers;
pub mod inputs_and_pager;
pub mod select_and_dialog;
#[cfg(test)]
mod tests;
pub mod toast;

use bevy::{ecs::schedule::common_conditions::any_with_component, prelude::*};
pub use carousel::{Carousel, CarouselPageChanged, CarouselState};
pub use chrome_and_lists::{
    AppBar, AppBarBackPressed, ListTile, ListTileActivated, ListTileTrailing, PullToRefreshBar,
    PullToRefreshIndicator,
};
pub use date_time::{
    DatePicker, DatePickerState, DateSelected, TimePicker, TimePickerState, TimeSelected,
};
pub use feedback_and_pickers::{
    Avatar, AvatarSize, AvatarStatus, EmptyState, Spinner, SpinnerKind, SpinnerState,
};
pub use inputs_and_pager::{
    SearchBar, SearchBarChanged, SearchBarState, Stepper, StepperChanged, StepperState, TextArea,
    TextAreaState, TextAreaSubmitted,
};
pub use select_and_dialog::{
    AlertDialog, AlertDialogResult, AlertDialogState, AlertDialogTone, Select, SelectChanged,
    SelectOption, SelectState,
};
pub use toast::{
    ToastActionTriggered, ToastHost, ToastHostMarker, ToastQueue, ToastRequest, ToastSeverity,
};

/// Plugin registering interactive systems and messages for all mobile & hybrid VUT widgets.
#[derive(Debug, Default, Clone, Copy)]
pub struct VutMobileWidgetsPlugin;

impl Plugin for VutMobileWidgetsPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<ToastQueue>()
            .add_message::<AppBarBackPressed>()
            .add_message::<ListTileActivated>()
            .add_message::<SelectChanged>()
            .add_message::<AlertDialogResult>()
            .add_message::<ToastActionTriggered>()
            .add_message::<TextAreaSubmitted>()
            .add_message::<SearchBarChanged>()
            .add_message::<StepperChanged>()
            .add_message::<CarouselPageChanged>()
            .add_message::<DateSelected>()
            .add_message::<TimeSelected>()
            .add_systems(
                Update,
                (
                    chrome_and_lists::sync_pull_to_refresh_bars
                        .run_if(any_with_component::<PullToRefreshIndicator>),
                    select_and_dialog::sync_select_visuals
                        .run_if(any_with_component::<SelectState>),
                    select_and_dialog::handle_select_a11y_expand
                        .run_if(any_with_component::<SelectState>),
                    select_and_dialog::sync_alert_dialogs
                        .run_if(any_with_component::<AlertDialogState>),
                    toast::update_toast_host.run_if(any_with_component::<ToastHostMarker>),
                    inputs_and_pager::handle_text_area_input
                        .run_if(any_with_component::<TextAreaState>),
                    inputs_and_pager::sync_text_area_visuals
                        .run_if(any_with_component::<TextAreaState>),
                    inputs_and_pager::handle_search_bar_input
                        .run_if(any_with_component::<SearchBarState>),
                    inputs_and_pager::sync_search_bar_visuals
                        .run_if(any_with_component::<SearchBarState>),
                    inputs_and_pager::handle_stepper_focus_steps
                        .run_if(any_with_component::<StepperState>),
                    inputs_and_pager::sync_stepper_visuals
                        .run_if(any_with_component::<StepperState>),
                    carousel::handle_carousel_input.run_if(any_with_component::<CarouselState>),
                    carousel::sync_carousel_visuals.run_if(any_with_component::<CarouselState>),
                    feedback_and_pickers::animate_spinners
                        .run_if(any_with_component::<SpinnerState>),
                    date_time::sync_date_picker_visuals
                        .run_if(any_with_component::<DatePickerState>),
                    date_time::sync_time_picker_visuals
                        .run_if(any_with_component::<TimePickerState>),
                ),
            );
    }
}
