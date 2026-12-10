use bevy::prelude::*;

use super::{colors::ThemedColor, tokens::ThemeTokens};

/// Toggle theme component.
#[derive(Message, Debug)]
pub struct ToggleTheme;

/// Handle toggle theme.
pub fn handle_toggle_theme(
    mut events: MessageReader<'_, '_, ToggleTheme>,
    mut theme: ResMut<'_, ThemeTokens>,
) {
    for _ in events.read() {
        let srgba = theme.surface.to_srgba();
        if srgba.red > 0.8 {
            *theme = ThemeTokens::tactile_studio();
        } else if srgba.blue > 0.14 {
            *theme = ThemeTokens::light();
        } else {
            *theme = ThemeTokens::synthwave();
        }
    }
}

/// Apply theme component.
#[derive(Message, Debug, Event)]
pub struct ApplyTheme(pub ThemeTokens);

/// Handle apply theme.
pub fn handle_apply_theme(
    mut events: MessageReader<'_, '_, ApplyTheme>,
    mut theme: ResMut<'_, ThemeTokens>,
) {
    for event in events.read() {
        *theme = event.0.clone();
    }
}

/// Load theme component.
#[derive(Message, Debug)]
pub struct LoadTheme(pub String);

/// Handle load theme.
#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
pub fn handle_load_theme(
    mut events: MessageReader<'_, '_, LoadTheme>,
    registry: Option<Res<'_, super::ThemeRegistryRes>>,
    mut select_writer: MessageWriter<'_, super::SelectThemeId>,
    mut message_writer: MessageWriter<'_, ApplyTheme>,
) {
    for event in events.read() {
        let theme_name = &event.0;
        if let Some(reg) = registry.as_deref()
            && reg.0.get(theme_name).is_some()
        {
            select_writer.write(super::SelectThemeId(theme_name.clone()));
            continue;
        }
        let tokens = match theme_name.as_str() {
            "Dark" | "Tactile Hardware" | "Tactile Studio" => Some(ThemeTokens::tactile_studio()),
            "Anodized Studio" => Some(ThemeTokens::anodized_studio()),
            "Coastal Daylight" | "Warm Daylight" => Some(ThemeTokens::coastal_daylight()),
            "Coastal Golden Hour" | "Warm Sunset" => Some(ThemeTokens::coastal_golden_hour()),
            "Coastal Night" | "Midnight Glass" => Some(ThemeTokens::coastal_night()),
            "Light" | "Editorial Light" => Some(ThemeTokens::light()),
            "High Contrast" => Some(ThemeTokens::high_contrast()),
            "Field Grey" => Some(ThemeTokens::field_grey()),
            "Midnight" => Some(ThemeTokens::midnight()),
            _ => None,
        };

        if let Some(tokens) = tokens {
            message_writer.write(ApplyTheme(tokens));
        } else {
            tracing::warn!(
                "Unknown theme '{theme_name}'; register it in ThemeRegistryRes or load via AssetServer"
            );
        }
    }
}

type NewThemedEntityQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static ThemedColor,
        Option<&'static super::InheritedThemeScope>,
        Option<&'static mut BackgroundColor>,
        Option<&'static mut BorderColor>,
        Option<&'static mut TextColor>,
    ),
    Added<ThemedColor>,
>;

type DirtyInheritedScopeFilter = Or<(
    Added<super::InheritedThemeScope>,
    Changed<super::InheritedThemeScope>,
)>;

/// Bundled optional `ThemeScope` lookup tables bridging v2 scoped themes into legacy [`ThemedColor`] widgets.
#[derive(bevy::ecs::system::SystemParam)]
pub struct LegacyScopeBridge<'w, 's> {
    active: Option<Res<'w, super::ActiveTheme>>,
    scope_table: Option<Res<'w, super::ThemeScopeTable>>,
    changed_scopes: Query<'w, 's, (), Changed<super::ThemeScope>>,
    changed_inherited: Query<'w, 's, Entity, DirtyInheritedScopeFilter>,
}

impl core::fmt::Debug for LegacyScopeBridge<'_, '_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("LegacyScopeBridge").finish_non_exhaustive()
    }
}

fn resolve_scoped_legacy_color(
    token: &ThemedColor,
    inherited: Option<&super::InheritedThemeScope>,
    global_tokens: &ThemeTokens,
    bridge: &LegacyScopeBridge<'_, '_>,
    cache: &mut Vec<(u16, ThemeTokens)>,
) -> Color {
    let Some(scope) = inherited.filter(|s| s.0 != 0) else {
        return global_tokens.resolve(token);
    };
    let (Some(table), Some(active)) = (bridge.scope_table.as_deref(), bridge.active.as_deref())
    else {
        return global_tokens.resolve(token);
    };
    if let Some((_, cached)) = cache.iter().find(|(id, _)| *id == scope.0) {
        return cached.resolve(token);
    }
    let spec = table.resolve(scope.0, active.spec());
    let converted = super::theme_spec_to_legacy_tokens(spec);
    let color = converted.resolve(token);
    cache.push((scope.0, converted));
    color
}

/// Apply theme (honoring enclosing v2 [`ThemeScope`](super::ThemeScope) subtrees) to newly spawned entities.
#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
pub fn apply_theme_to_new_entities(
    theme: Res<'_, ThemeTokens>,
    bridge: LegacyScopeBridge<'_, '_>,
    mut query: NewThemedEntityQuery<'_, '_>,
) {
    if query.is_empty() {
        return;
    }
    let mut scope_cache = Vec::new();
    for (entity, token, inherited, bg, border, text) in &mut query {
        let color =
            resolve_scoped_legacy_color(token, inherited, &theme, &bridge, &mut scope_cache);
        tracing::trace!("Applying theme token {token:?} to entity {entity:?}");
        if token.is_background()
            && let Some(mut bg) = bg
        {
            bg.0 = color;
        }
        if token.is_text()
            && let Some(mut text) = text
        {
            text.0 = color;
        }
        if token.is_border()
            && let Some(mut border) = border
        {
            border.left = color;
            border.right = color;
            border.top = color;
            border.bottom = color;
        }
    }
}

type ThemeQueryData<'a> = (
    Entity,
    Ref<'a, ThemedColor>,
    Option<&'a super::InheritedThemeScope>,
    Option<&'a mut BackgroundColor>,
    Option<&'a mut BorderColor>,
    Option<&'a mut TextColor>,
);

/// Propagate global [`ThemeTokens`] and scoped v2 [`ThemeScope`](super::ThemeScope) changes to
/// legacy [`ThemedColor`] widgets with zero idle-frame churn.
#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
pub fn propagate_theme_changes(
    theme: Res<'_, ThemeTokens>,
    bridge: LegacyScopeBridge<'_, '_>,
    mut commands: Commands<'_, '_>,
    mut query: Query<'_, '_, ThemeQueryData<'_>>,
) {
    let global_dirty = theme.is_changed() || !bridge.changed_scopes.is_empty();
    let has_inherited_dirty = !bridge.changed_inherited.is_empty();
    if !global_dirty && !has_inherited_dirty {
        return;
    }

    let theme_is_initial = theme.is_added();
    let duration = theme.duration_normal;
    let mut scope_cache = Vec::new();

    for (entity, token, inherited, bg, border, text) in &mut query {
        let scope_dirty = !global_dirty && bridge.changed_inherited.contains(entity);
        if !global_dirty && !scope_dirty {
            continue;
        }
        let snap_immediately =
            theme_is_initial || token.is_added() || scope_dirty || duration <= 0.0;
        let color =
            resolve_scoped_legacy_color(&token, inherited, &theme, &bridge, &mut scope_cache);
        let target = color.to_srgba();

        let mut tracks = Vec::new();

        // Foreground text ink snaps immediately so live Light<->Dark theme swaps never
        // pass through unreadable mid-grey or dark-on-dark transitional states.
        if token.is_text()
            && let Some(mut tc) = text
            && tc.as_ref().0 != color
        {
            tc.0 = color;
        }

        if token.is_background()
            && let Some(mut bg) = bg
        {
            if snap_immediately {
                if bg.as_ref().0 != color {
                    bg.0 = color;
                }
            } else {
                let start = bg.0.to_srgba();
                tracks.push(crate::animations::AnimationTrack::new(
                    crate::animations::AnimationProperty::BackgroundColorR,
                    start.red,
                    target.red,
                    duration,
                    crate::animations::EaseCurve::SineInOut,
                ));
                tracks.push(crate::animations::AnimationTrack::new(
                    crate::animations::AnimationProperty::BackgroundColorG,
                    start.green,
                    target.green,
                    duration,
                    crate::animations::EaseCurve::SineInOut,
                ));
                tracks.push(crate::animations::AnimationTrack::new(
                    crate::animations::AnimationProperty::BackgroundColorB,
                    start.blue,
                    target.blue,
                    duration,
                    crate::animations::EaseCurve::SineInOut,
                ));
                tracks.push(crate::animations::AnimationTrack::new(
                    crate::animations::AnimationProperty::BackgroundAlpha,
                    start.alpha,
                    target.alpha,
                    duration,
                    crate::animations::EaseCurve::SineInOut,
                ));
            }
        }

        if token.is_border()
            && let Some(mut bc) = border
        {
            if snap_immediately {
                let next_bc = BorderColor::all(color);
                if *bc.as_ref() != next_bc {
                    *bc = next_bc;
                }
            } else {
                let start = bc.left.to_srgba();
                tracks.push(crate::animations::AnimationTrack::new(
                    crate::animations::AnimationProperty::BorderColorR,
                    start.red,
                    target.red,
                    duration,
                    crate::animations::EaseCurve::SineInOut,
                ));
                tracks.push(crate::animations::AnimationTrack::new(
                    crate::animations::AnimationProperty::BorderColorG,
                    start.green,
                    target.green,
                    duration,
                    crate::animations::EaseCurve::SineInOut,
                ));
                tracks.push(crate::animations::AnimationTrack::new(
                    crate::animations::AnimationProperty::BorderColorB,
                    start.blue,
                    target.blue,
                    duration,
                    crate::animations::EaseCurve::SineInOut,
                ));
                tracks.push(crate::animations::AnimationTrack::new(
                    crate::animations::AnimationProperty::BorderColorA,
                    start.alpha,
                    target.alpha,
                    duration,
                    crate::animations::EaseCurve::SineInOut,
                ));
            }
        }

        if !tracks.is_empty() {
            commands
                .entity(entity)
                .insert(crate::animations::AnimationTracks(tracks));
        }
    }
}

const MOOD_QUANTIZE_STEPS: f32 = 256.0;

/// Continuous diurnal/weather mood blender interpolating between daylight, golden hour, and
/// night [`ThemeTokens`] without heap allocations or static-frame ECS change-tick churn.
#[derive(Resource, Debug, Clone)]
pub struct MoodThemeBlend {
    /// Whether automatic diurnal theme interpolation is enabled.
    pub enabled: bool,
    /// Bright midday theme anchor (`golden_factor = 0`, `night_factor = 0`).
    pub daylight: ThemeTokens,
    /// Warm sunset/sunrise theme anchor (`golden_factor = 1`, `night_factor = 0`).
    pub golden_hour: ThemeTokens,
    /// Dusk/night/storm theme anchor (`night_factor = 1`).
    pub night: ThemeTokens,
    /// Golden-hour blend weight in `[0.0, 1.0]`.
    pub golden_factor: f32,
    /// Night/dusk blend weight in `[0.0, 1.0]`.
    pub night_factor: f32,
    last_applied_key: Option<(u16, u16)>,
}

impl Default for MoodThemeBlend {
    fn default() -> Self {
        Self::coastal()
    }
}

impl MoodThemeBlend {
    /// Constructs a disabled-by-default coastal mood blender (`daylight -> golden_hour -> night`).
    #[must_use]
    pub const fn coastal() -> Self {
        Self {
            enabled: false,
            daylight: ThemeTokens::coastal_daylight(),
            golden_hour: ThemeTokens::coastal_golden_hour(),
            night: ThemeTokens::coastal_night(),
            golden_factor: 1.0,
            night_factor: 0.0,
            last_applied_key: None,
        }
    }

    /// Evaluates the blended [`ThemeTokens`] for a 24-hour clock (`0.0..24.0`) and optional
    /// storm overcast weight (`0.0..=1.0`), updating [`Self::golden_factor`] and [`Self::night_factor`].
    pub fn set_from_diurnal_clock(&mut self, clock_hours: f32, storm_factor: f32) {
        let hour = if clock_hours.is_finite() {
            clock_hours.rem_euclid(24.0)
        } else {
            16.75
        };
        let storm = if storm_factor.is_finite() {
            storm_factor.clamp(0.0, 1.0)
        } else {
            0.0
        };
        // Solar elevation proxy: peak day 10:00..15:30, golden bands 06:00..08:30 & 16:00..19:00, night otherwise.
        let (golden, night) = if !(5.5..20.5).contains(&hour) {
            (0.0, 1.0)
        } else if hour < 7.5 {
            let t = (hour - 5.5) * 0.5;
            (t, 1.0 - t)
        } else if hour < 9.5 {
            let t = (hour - 7.5) * 0.5;
            (1.0 - t, 0.0)
        } else if hour < 15.5 {
            (0.0, 0.0)
        } else if hour < 17.5 {
            let t = (hour - 15.5) * 0.5;
            (t, 0.0)
        } else {
            let t = (hour - 17.5) / 3.0;
            (1.0 - t, t)
        };
        self.golden_factor = (golden * (1.0 - storm * 0.6)).clamp(0.0, 1.0);
        self.night_factor = (night + (1.0 - night) * storm * 0.65).clamp(0.0, 1.0);
    }

    /// Evaluates the current blended [`ThemeTokens`].
    #[must_use]
    pub fn evaluate(&self) -> ThemeTokens {
        let warm = self.daylight.lerp(&self.golden_hour, self.golden_factor);
        let mut blended = warm.lerp(&self.night, self.night_factor);
        // Zero duration avoids spawning per-entity animation tracks during continuous mood updates.
        blended.duration_normal = 0.0;
        blended
    }

    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "clamped unit mood weight scaled by 256 fits in 0..=256 (u16)"
    )]
    fn quantize_unit(raw: f32) -> u16 {
        let clamped = if raw.is_finite() {
            raw.clamp(0.0, 1.0)
        } else {
            0.0
        };
        (clamped * MOOD_QUANTIZE_STEPS).round() as u16
    }

    fn quantized_key(&self) -> (u16, u16) {
        (
            Self::quantize_unit(self.golden_factor),
            Self::quantize_unit(self.night_factor),
        )
    }
}

type DirectThemeSyncQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static ThemedColor,
        Option<&'static mut BackgroundColor>,
        Option<&'static mut BorderColor>,
        Option<&'static mut TextColor>,
    ),
>;

/// Zero-allocation dirty-checked system syncing [`MoodThemeBlend`] into [`ThemeTokens`] and
/// live [`ThemedColor`] entities strictly when quantized diurnal/storm weights change.
pub fn sync_mood_theme_system(
    mood: Option<ResMut<'_, MoodThemeBlend>>,
    mut theme: ResMut<'_, ThemeTokens>,
    mut themed_q: DirectThemeSyncQuery<'_, '_>,
) {
    let Some(mut mood) = mood else {
        return;
    };
    if !mood.enabled {
        return;
    }
    let key = mood.quantized_key();
    if mood.last_applied_key == Some(key) {
        return;
    }
    mood.last_applied_key = Some(key);
    let next = mood.evaluate();
    for (token, bg, border, text) in &mut themed_q {
        let color = next.resolve(token);
        if token.is_background()
            && let Some(mut bg) = bg
            && bg.as_ref().0 != color
        {
            bg.0 = color;
        }
        if token.is_text()
            && let Some(mut text) = text
            && text.as_ref().0 != color
        {
            text.0 = color;
        }
        if token.is_border()
            && let Some(mut border) = border
        {
            let next_border = BorderColor::all(color);
            if *border.as_ref() != next_border {
                *border = next_border;
            }
        }
    }
    *theme = next;
}
