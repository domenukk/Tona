//! Game UI and 3D HUD widget suite.
//!
//! Provides `VirtualJoystick`, `TouchActionButton`, `WorldSpaceMarker`, `CompassBar`,
//! `MinimapFrame`, `ResourceBar`, `CooldownIcon`, `InputPromptBadge`, `InventoryGrid`,
//! `SubtitleBox`/`SubtitleQueue`, and `KeybindCapture`/`KeybindMap`.

pub mod arc_gauge;
pub mod auto_fade;
pub mod inventory_and_dialogue;
pub mod proximity_callout;
pub mod segment_display;
pub mod telemetry;
#[cfg(test)]
mod tests;
pub mod touch_controls;
pub mod vitals_and_abilities;
pub mod world_and_compass;

pub use arc_gauge::{ArcGauge, ArcGaugeState, sync_arc_gauges};
pub use auto_fade::{HudAutoFade, update_hud_auto_fade};
use bevy::{ecs::schedule::common_conditions::any_with_component, prelude::*};
pub use inventory_and_dialogue::{
    InventoryChanged, InventoryGrid, InventoryGridState, InventoryItem, ItemRarity, KeybindCapture,
    KeybindCaptureState, KeybindChanged, KeybindMap, KeybindValue, SubtitleBox, SubtitleBoxMarker,
    SubtitleEntry, SubtitleQueue, SubtitleScale,
};
pub use proximity_callout::{
    WorldProximityCallout, WorldProximityCalloutHint, WorldProximityCalloutState,
    WorldProximityCalloutTitle, update_world_proximity_callouts,
};
pub use segment_display::{
    SEGMENT_DISPLAY_UNIFORM_BYTES, SegmentClockBlink, SegmentDisplay, SegmentDisplayMaterial,
    SegmentDisplaySurface, SegmentDisplayUniform, VutSegmentDisplayPlugin,
    animate_segment_clock_blinks, sync_segment_display_materials,
};
pub use telemetry::{
    TelemetryHud, TelemetryHudParts, TelemetryHudState, default_telemetry_contour,
    sync_telemetry_huds,
};
pub use touch_controls::{
    TouchActionButton, TouchActionButtonState, TouchActionEvent, VirtualJoystick,
    VirtualJoystickMode, VirtualJoystickMoved, VirtualJoystickState,
};
pub use vitals_and_abilities::{
    CooldownIcon, CooldownIconState, CooldownTriggered, InputPromptBadge, InputPromptBadgeState,
    InputPromptBinding, ResourceBar, ResourceBarState, ResourceBarTone,
};
pub use world_and_compass::{
    CompassBar, CompassBarState, CompassPoi, MinimapBlip, MinimapFrame, MinimapFrameState,
    MinimapOrientation, WorldSpaceMarker, WorldSpaceMarkerState,
};

/// Returns `true` when a HUD widget node is currently hidden and should skip visual subtree updates.
///
/// Honors explicit `Display::None`, explicit `Visibility::Hidden`, and propagated ancestor
/// `InheritedVisibility::HIDDEN` while allowing newly spawned non-hidden widgets (`is_added()`) to
/// populate their initial visual state before `PostUpdate` visibility propagation completes.
#[inline]
pub(in crate::widgets::hud) fn is_hud_node_hidden(
    node_opt: Option<&Node>,
    vis_opt: Option<&Visibility>,
    inherited_opt: Option<&Ref<'_, InheritedVisibility>>,
) -> bool {
    if node_opt.is_some_and(|n| n.display == Display::None) {
        return true;
    }
    if vis_opt.is_some_and(|v| *v == Visibility::Hidden) {
        return true;
    }
    inherited_opt.is_some_and(|iv| !iv.get() && !iv.is_added())
}

/// Plugin registering interactive systems and messages for all Game UI & HUD VUT widgets.
#[derive(Debug, Default, Clone, Copy)]
pub struct VutHudWidgetsPlugin;

impl Plugin for VutHudWidgetsPlugin {
    fn build(&self, app: &mut App) {
        if !app.is_plugin_added::<crate::bounds::VutBoundsPlugin>() {
            app.add_plugins(crate::bounds::VutBoundsPlugin);
        }
        app.add_plugins(segment_display::VutSegmentDisplayPlugin)
            .init_resource::<SubtitleQueue>()
            .init_resource::<KeybindMap>()
            .add_message::<VirtualJoystickMoved>()
            .add_message::<TouchActionEvent>()
            .add_message::<CooldownTriggered>()
            .add_message::<InventoryChanged>()
            .add_message::<KeybindChanged>()
            .add_systems(
                Update,
                (
                    touch_controls::update_virtual_joysticks
                        .before(crate::touch::SwipeDismissSet)
                        .before(crate::widgets::scroll_view::touch::handle_widget_scroll_touch)
                        .before(crate::scroll::ScrollTouchSet)
                        .run_if(any_with_component::<VirtualJoystickState>),
                    world_and_compass::update_world_space_markers
                        .run_if(any_with_component::<WorldSpaceMarkerState>),
                    world_and_compass::sync_compass_bars
                        .run_if(any_with_component::<CompassBarState>),
                    world_and_compass::sync_minimap_frames
                        .run_if(any_with_component::<MinimapFrameState>),
                    vitals_and_abilities::update_resource_bars
                        .run_if(any_with_component::<ResourceBarState>),
                    arc_gauge::sync_arc_gauges.run_if(any_with_component::<ArcGaugeState>),
                    telemetry::sync_telemetry_huds
                        .run_if(any_with_component::<TelemetryHudState>)
                        .before(arc_gauge::sync_arc_gauges),
                    vitals_and_abilities::sync_input_prompt_badges
                        .run_if(any_with_component::<InputPromptBadgeState>),
                    vitals_and_abilities::update_cooldown_icons
                        .run_if(any_with_component::<CooldownIconState>),
                    inventory_and_dialogue::handle_inventory_keyboard
                        .run_if(any_with_component::<InventoryGridState>),
                    inventory_and_dialogue::sync_inventory_visuals
                        .run_if(any_with_component::<InventoryGridState>),
                    inventory_and_dialogue::update_subtitle_box
                        .run_if(any_with_component::<SubtitleBoxMarker>),
                    inventory_and_dialogue::handle_keybind_capture_input
                        .run_if(any_with_component::<KeybindCaptureState>),
                    auto_fade::update_hud_auto_fade.run_if(any_with_component::<HudAutoFade>),
                    proximity_callout::update_world_proximity_callouts
                        .run_if(any_with_component::<WorldProximityCalloutState>),
                ),
            );
    }
}
