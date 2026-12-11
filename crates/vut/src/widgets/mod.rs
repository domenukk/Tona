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

/// Fixed-capacity UTF-8 stack formatter for zero-allocation hot-path readout and `A11yNode` updates.
pub(crate) struct StackFmt<const N: usize> {
    buf: [u8; N],
    len: usize,
}

impl<const N: usize> StackFmt<N> {
    #[inline]
    pub(crate) const fn new() -> Self {
        Self {
            buf: [0; N],
            len: 0,
        }
    }

    #[inline]
    pub(crate) fn as_str(&self) -> &str {
        match core::str::from_utf8(&self.buf[..self.len]) {
            Ok(s) => s,
            Err(err) => {
                tracing::warn!("StackFmt UTF-8 invariant violated: {err}");
                ""
            }
        }
    }
}

impl<const N: usize> core::fmt::Write for StackFmt<N> {
    #[inline]
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        let bytes = s.as_bytes();
        let end = self.len.checked_add(bytes.len()).ok_or(core::fmt::Error)?;
        if end > N {
            return Err(core::fmt::Error);
        }
        self.buf[self.len..end].copy_from_slice(bytes);
        self.len = end;
        Ok(())
    }
}

/// Replaces `target` in place, reusing its existing heap allocation and returning `false` when equal.
#[inline]
pub(crate) fn sync_text_in_place(text: &mut Mut<'_, Text>, next: &str) -> bool {
    if text.as_ref().0.as_str() == next {
        return false;
    }
    let buf = &mut text.as_mut().0;
    buf.clear();
    buf.push_str(next);
    true
}

/// Updates an optional `A11yNode` string/numeric readout in place with zero steady-state allocations.
#[inline]
pub(crate) fn sync_a11y_value_str(
    a11y: &mut Mut<'_, crate::accessibility::A11yNode>,
    value_now: Option<f32>,
    next: &str,
) {
    let same_num = match value_now {
        Some(v) => a11y
            .as_ref()
            .value_now
            .is_some_and(|prev| prev.to_bits() == v.to_bits()),
        None => true,
    };
    let same_str = a11y.as_ref().value.as_deref() == Some(next);
    if same_num && same_str {
        return;
    }
    let node = a11y.as_mut();
    if let Some(v) = value_now {
        node.value_now = Some(v);
    }
    if !same_str {
        match node.value.as_mut() {
            Some(existing) => {
                existing.clear();
                existing.push_str(next);
            }
            None => node.value = Some(String::from(next)),
        }
    }
}

/// Formats a 1-decimal scalar into a stack buffer and updates `A11yNode` only when changed.
#[inline]
pub(crate) fn sync_a11y_f32_1dp(
    a11y_opt: Option<Mut<'_, crate::accessibility::A11yNode>>,
    value: f32,
) {
    use core::fmt::Write as _;

    let Some(mut a11y) = a11y_opt else {
        return;
    };
    let mut stack = StackFmt::<32>::new();
    match write!(&mut stack, "{value:.1}") {
        Ok(()) => sync_a11y_value_str(&mut a11y, Some(value), stack.as_str()),
        Err(err) => {
            tracing::trace!("StackFmt overflow for f32 1dp value {value}: {err}");
            let heap = format!("{value:.1}");
            sync_a11y_value_str(&mut a11y, Some(value), heap.as_str());
        }
    }
}

/// Plugin registering interactive systems for all generic VUT widgets.
#[derive(Debug, Default, Clone, Copy)]
pub struct VutWidgetsPlugin;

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
    app.add_message::<bevy::input::gestures::PinchGesture>();
    app.add_message::<Ime>();
    app.add_message::<crate::focus::FocusBumperStep>();
    app.add_message::<crate::focus::FocusStepValue>();
    app.add_message::<crate::focus::FocusCancel>();
    #[cfg(feature = "widgets-extended")]
    {
        app.add_message::<crate::scroll::PullToRefreshEvent>();
        app.add_message::<crate::touch::TouchGestureMessage>();
        app.add_message::<bevy::input::touch::TouchInput>();
        app.add_message::<radial_menu::RadialMenuSelect>();
        app.add_message::<radial_menu::RadialMenuPageChanged>();
        app.add_message::<radial_menu::RadialMenuCancel>();
        app.add_message::<virtual_list::VirtualListSelectionChanged>();
    }
    #[cfg(any(feature = "widgets-modern", feature = "widgets-mobile"))]
    {
        app.add_message::<crate::accessibility::VutA11yToggleExpand>();
        app.add_message::<crate::touch::TouchGestureMessage>();
        app.add_message::<bevy::input::touch::TouchInput>();
    }
}

fn register_core_widget_systems(app: &mut App) {
    app.init_resource::<text_input::VutClipboard>();
    app.add_systems(
        Update,
        (
            text_input::handle_text_input,
            text_input::handle_text_input_ime,
        ),
    );
    app.add_systems(
        Update,
        (
            text_input::update_text_input_cursor,
            text_input::sync_text_input_a11y,
            text_input::sync_text_input_selection_highlight,
        )
            .run_if(any_with_component::<text_input::TextInputState>),
    );
    #[cfg(feature = "widgets-extended")]
    app.add_systems(
        Update,
        (
            fader::handle_fader_and_encoder_touch_capture
                .before(crate::touch::SwipeDismissSet)
                .before(scroll_view::touch::handle_widget_scroll_touch)
                .before(crate::scroll::ScrollTouchSet),
            scroll_view::touch::handle_widget_scroll_touch,
            scroll_view::update_scroll_physics
                .run_if(any_with_component::<scroll_view::ScrollState>),
        )
            .chain(),
    );
    #[cfg(not(feature = "widgets-extended"))]
    app.add_systems(
        Update,
        fader::handle_fader_and_encoder_touch_capture
            .before(crate::touch::SwipeDismissSet)
            .before(crate::scroll::ScrollTouchSet),
    );
    app.add_systems(
        Update,
        (fader::update_fader_momentum, fader::update_fader_animations)
            .run_if(any_with_component::<fader::FaderState>),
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
        ),
    );
    app.add_systems(
        Update,
        input_control::sync_direct_entry_badges
            .run_if(any_with_component::<input_control::DirectNumericEntry>)
            .after(input_control::handle_fader_and_encoder_keyboard_and_direct_entry),
    );
    #[cfg(feature = "widgets-extended")]
    app.add_systems(
        Update,
        (
            input_control::handle_xypad_touch_and_keyboard
                .before(crate::touch::SwipeDismissSet)
                .before(scroll_view::touch::handle_widget_scroll_touch)
                .before(crate::scroll::ScrollTouchSet),
            xy_pad::update_xypad_visuals,
        )
            .chain()
            .run_if(any_with_component::<xy_pad::XyPadState>),
    );
    #[cfg(not(feature = "widgets-extended"))]
    app.add_systems(
        Update,
        (
            input_control::handle_xypad_touch_and_keyboard
                .before(crate::touch::SwipeDismissSet)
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
}

#[cfg(feature = "widgets-extended")]
fn register_extended_widget_systems(app: &mut App) {
    app.add_systems(
        Update,
        (
            virtual_list::handle_virtual_list_keyboard,
            virtual_list::apply_virtual_list_pending_scroll,
            virtual_list::update_virtual_list_recycler,
        )
            .chain()
            .run_if(any_with_component::<virtual_list::VirtualListState>),
    );
    app.add_systems(
        Update,
        zoomable_view::update_zoomable_physics
            .run_if(any_with_component::<zoomable_view::ZoomState>),
    );
    app.add_systems(
        Update,
        (
            slider::handle_slider_touch_capture
                .before(crate::touch::SwipeDismissSet)
                .before(scroll_view::touch::handle_widget_scroll_touch)
                .before(crate::scroll::ScrollTouchSet),
            slider::handle_slider_keyboard_and_wheel,
            slider::handle_slider_focus_step_values,
            slider::sync_slider_visuals.run_if(any_with_component::<slider::SliderState>),
        )
            .chain(),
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
    app.add_systems(
        Update,
        (
            radial_menu::handle_radial_menu_input,
            radial_menu::sync_radial_menu_visuals
                .run_if(any_with_component::<radial_menu::RadialMenuState>),
            radial_menu::sync_radial_wedges_and_glyphs
                .run_if(any_with_component::<radial_menu::RadialMenuState>),
        )
            .chain(),
    );
    app.add_systems(
        Update,
        (
            filter_bar::handle_filter_bar_navigation,
            filter_bar::sync_filter_bar_visuals
                .run_if(any_with_component::<filter_bar::FilterBarState>),
        )
            .chain(),
    );
    app.add_systems(Update, tabs::handle_tabs_bumper_navigation);
    app.add_systems(
        Update,
        (stack::init_stack_pages, stack::update_stack_navigation)
            .run_if(any_with_component::<stack::StackState>),
    );
}

impl Plugin for VutWidgetsPlugin {
    fn build(&self, app: &mut App) {
        register_widget_messages(app);
        register_core_widget_systems(app);
        #[cfg(feature = "widgets-extended")]
        register_extended_widget_systems(app);
        #[cfg(feature = "widgets-modern")]
        app.add_plugins(modern::VutModernWidgetsPlugin);
        #[cfg(feature = "widgets-mobile")]
        app.add_plugins(mobile::VutMobileWidgetsPlugin);
        #[cfg(feature = "widgets-hud")]
        app.add_plugins(hud::VutHudWidgetsPlugin);
        #[cfg(feature = "markdown")]
        app.add_plugins(markdown::VutMarkdownPlugin);
    }
}
