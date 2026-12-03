//! Generic cross-platform UI widgets for the VUT toolkit.
//!
//! All widgets in this module are 100% domain-generic and audio-free, suitable for mobile
//! apps, desktop tools, web apps, and 2D/3D games. Audio-production widgets live in the
//! sibling `vut-audio` crate.

/// `badge` module.
pub mod badge;
/// `breadcrumb` module.
pub mod breadcrumb;
/// `chip` module.
pub mod chip;
/// `command_palette` module.
pub mod command_palette;
pub mod custom_themes;
/// `divider` module.
pub mod divider;
/// `encoder` module.
pub mod encoder;
/// `fader` module.
pub mod fader;
pub mod filter_bar;
/// `grid` module.
pub mod grid;
pub mod hud;
/// `image_widget` module.
pub mod image_widget;
pub mod input_control;
/// `machined_button` module.
pub mod machined_button;
/// Optional CommonMark / GFM Markdown and `md-tmpl` renderer (`feature = "markdown"`).
#[cfg(feature = "markdown")]
pub mod markdown;
pub mod mobile;
pub mod modern;
/// `phantom_spacer` module.
pub mod phantom_spacer;
/// `progress` module.
pub mod progress;
pub mod radial_menu;
/// `radio_group` module.
pub mod radio_group;
/// `scroll_view` module.
pub mod scroll_view;
pub mod slider;
/// `spacer` module.
pub mod spacer;
/// `stack` module.
pub mod stack;
/// `tabs` module.
pub mod tabs;
pub mod tag_search_system;
/// `text_input` module.
pub mod text_input;
/// `toggle_switch` module.
pub mod toggle_switch;
/// `tooltip_host` module.
pub mod tooltip_host;
/// `virtual_list` module.
pub mod virtual_list;
/// `xy_pad` module.
pub mod xy_pad;
/// `zoomable_view` module.
pub mod zoomable_view;

use bevy::{ecs::schedule::common_conditions::any_with_component, prelude::*};

/// Marker component attached when the user is actively manipulating a control widget via drag interaction.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq, Default, Reflect)]
#[reflect(Component)]
pub struct UserManipulating;

/// Plugin registering interactive systems for all generic VUT widgets.
#[derive(Debug, Default, Clone, Copy)]
pub struct VutWidgetsPlugin;

type FaderOrEncoderFilter = Or<(With<fader::FaderState>, With<encoder::EncoderState>)>;

fn has_fader_or_encoder(q: Query<'_, '_, (), FaderOrEncoderFilter>) -> bool {
    !q.is_empty()
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemCondition requires pass-by-value"
)]
fn has_focused_entity(focus_manager: Option<Res<'_, crate::focus::FocusManager>>) -> bool {
    focus_manager
        .as_deref()
        .is_some_and(|fm| fm.focused_entity.is_some())
}

fn register_widget_messages(app: &mut App) {
    app.add_message::<bevy::input::keyboard::KeyboardInput>();
    app.add_message::<bevy::input::mouse::MouseWheel>();
    app.add_message::<Ime>();
    app.add_message::<crate::focus::FocusBumperStep>();
    app.add_message::<crate::focus::FocusStepValue>();
    app.add_message::<crate::focus::FocusCancel>();
    app.add_message::<radial_menu::RadialMenuSelect>();
    app.add_message::<radial_menu::RadialMenuPageChanged>();
    app.add_message::<radial_menu::RadialMenuCancel>();
}

fn register_container_and_value_systems(app: &mut App) {
    app.init_resource::<text_input::VutClipboard>();
    app.add_systems(
        Update,
        (
            text_input::handle_text_input,
            text_input::handle_text_input_ime,
            text_input::update_text_input_cursor,
            text_input::sync_text_input_a11y,
            text_input::sync_text_input_selection_highlight,
        )
            .run_if(any_with_component::<text_input::TextInputState>),
    );
    app.add_systems(
        Update,
        (
            scroll_view::touch::handle_widget_scroll_touch,
            scroll_view::update_scroll_physics,
        )
            .chain()
            .run_if(any_with_component::<scroll_view::ScrollState>),
    );
    app.add_systems(
        Update,
        virtual_list::update_virtual_list_recycler
            .run_if(any_with_component::<virtual_list::VirtualListState>),
    );
    app.add_systems(
        Update,
        zoomable_view::update_zoomable_physics
            .run_if(any_with_component::<zoomable_view::ZoomState>),
    );
    app.add_systems(
        Update,
        (fader::update_fader_momentum, fader::update_fader_animations)
            .run_if(any_with_component::<fader::FaderState>),
    );
    app.add_systems(
        Update,
        (
            slider::handle_slider_touch_capture
                .before(scroll_view::touch::handle_widget_scroll_touch)
                .before(crate::scroll::ScrollTouchSet),
            slider::handle_slider_keyboard_and_wheel,
            slider::handle_slider_focus_step_values,
            slider::sync_slider_visuals,
        )
            .chain()
            .run_if(any_with_component::<slider::SliderState>),
    );
    app.add_systems(
        Update,
        progress::sync_progress_bars.run_if(any_with_component::<progress::ProgressBarState>),
    );
    app.add_systems(
        PostUpdate,
        grid::sync_responsive_grids
            .run_if(any_with_component::<grid::GridState>)
            .after(bevy::ui::UiSystems::Layout)
            .before(crate::animations::update_flip_layouts),
    );
}

fn register_nav_and_control_systems(app: &mut App) {
    app.add_systems(
        Update,
        (
            radial_menu::handle_radial_menu_input,
            radial_menu::sync_radial_menu_visuals,
            radial_menu::sync_radial_wedges_and_glyphs,
        )
            .chain()
            .run_if(any_with_component::<radial_menu::RadialMenuState>),
    );
    app.add_systems(
        Update,
        (
            filter_bar::handle_filter_bar_navigation,
            filter_bar::sync_filter_bar_visuals,
        )
            .chain()
            .run_if(any_with_component::<filter_bar::FilterBarState>),
    );
    app.add_systems(
        Update,
        tabs::handle_tabs_bumper_navigation.run_if(any_with_component::<tabs::TabsState>),
    );
    app.add_systems(
        Update,
        (
            encoder::update_encoder_momentum,
            encoder::update_encoder_animations,
            encoder::sync_encoder_visual_rotation,
        )
            .run_if(any_with_component::<encoder::EncoderState>),
    );
    app.add_systems(
        Update,
        (
            input_control::handle_fader_and_encoder_keyboard_and_direct_entry,
            input_control::handle_fader_and_encoder_mouse_wheel,
        )
            .run_if(has_fader_or_encoder),
    );
    app.add_systems(
        Update,
        input_control::sync_direct_entry_badges
            .run_if(any_with_component::<input_control::DirectNumericEntry>)
            .after(input_control::handle_fader_and_encoder_keyboard_and_direct_entry),
    );
    app.add_systems(
        Update,
        (
            input_control::handle_xypad_touch_and_keyboard
                .before(scroll_view::touch::handle_widget_scroll_touch)
                .before(crate::scroll::ScrollTouchSet),
            xy_pad::update_xypad_visuals,
        )
            .chain()
            .run_if(any_with_component::<xy_pad::XyPadState>),
    );
    app.add_systems(
        Update,
        input_control::handle_buttons_and_selectors_keyboard.run_if(has_focused_entity),
    );
    app.add_systems(
        Update,
        (stack::init_stack_pages, stack::update_stack_navigation)
            .run_if(any_with_component::<stack::StackState>),
    );
}

impl Plugin for VutWidgetsPlugin {
    fn build(&self, app: &mut App) {
        register_widget_messages(app);
        register_container_and_value_systems(app);
        register_nav_and_control_systems(app);
        app.add_plugins(modern::VutModernWidgetsPlugin);
        app.add_plugins(mobile::VutMobileWidgetsPlugin);
        app.add_plugins(hud::VutHudWidgetsPlugin);
        #[cfg(feature = "markdown")]
        app.add_plugins(markdown::VutMarkdownPlugin);
    }
}
