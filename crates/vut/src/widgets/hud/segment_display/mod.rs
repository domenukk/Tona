//! Analytical 2D `SDF` 7-Segment VFD / LED Digital Display widget ([`SegmentDisplay`]).
//!
//! Renders 1–4 italicized beveled 7-segment digits with dim unlit ghost segments, optional
//! animated blinking center colon ([`SegmentClockBlink`]), and VFD phosphor bloom using a
//! single `80 B` std140 uniform (`0` textures, `0` `discard`, GPU handle interning via
//! [`MaterialInternCache`]).

use bevy::{
    ecs::{hierarchy::ChildSpawnerCommands, schedule::common_conditions::any_with_component},
    prelude::*,
    render::render_resource::{AsBindGroup, ShaderSize, ShaderType},
    shader::ShaderRef,
    ui::UiSystems,
    ui_render::{
        UiMaterialPlugin,
        ui_material::{MaterialNode, UiMaterial},
    },
};
use vut_core::{A11yRole, RgbaColor, SegmentDisplaySpec};

use crate::{
    accessibility::{A11yNode, A11yPreferencesRes},
    environment::VutEnvironment,
    style::{HasModifier, Modifier},
    surfaces::{MaterialInternCache, is_mid_fade_opacity, quantize_vec4_bits},
    widget::Widget,
};

/// Exact std140 byte size of [`SegmentDisplayUniform`], derived from `segment_display.tmpl.wesl`.
pub const SEGMENT_DISPLAY_UNIFORM_BYTES: u64 =
    crate::shaders::segment_display::SegmentDisplayUniform::WGSL_SIZE as u64;

const _: () = crate::shaders::segment_display::SegmentDisplayUniform::assert_host_size::<
    SegmentDisplayUniform,
>();
const _: () = assert!(SEGMENT_DISPLAY_UNIFORM_BYTES == 80);
const _: () = assert!(crate::shaders::segment_display::binding_slots::SEG.group == 1);
const _: () = assert!(crate::shaders::segment_display::binding_slots::SEG.binding == 0);

/// Packed `80 B` std140 GPU uniform for `segment_display.tmpl.wesl`.
#[derive(ShaderType, Debug, Clone, Copy, PartialEq)]
pub struct SegmentDisplayUniform {
    /// Linear RGBA lit VFD / LED phosphor color.
    pub lit_color: Vec4,
    /// Linear RGBA dim unlit glass ghost segment color.
    pub unlit_color: Vec4,
    /// Linear RGB phosphor bloom tint (`w` = `glow_strength`).
    pub glow_color: Vec4,
    /// Per-digit 7-segment bitmasks `[d0, d1, d2, d3]` stored as exact integers in `0.0..=255.0`.
    pub digits: Vec4,
    /// `(digit_count, colon_alpha, skew_tan, opacity)`.
    pub params: Vec4,
}

impl SegmentDisplayUniform {
    /// Builds the packed `80 B` GPU uniform from a [`SegmentDisplaySpec`] and effective `opacity`.
    #[must_use]
    pub fn from_surface(surface: &SegmentDisplaySurface) -> Self {
        let s = &surface.spec;
        let lit = s.lit_color.to_linear();
        let unlit = s.unlit_color.to_linear();
        let glow = s.glow_color.to_linear();
        let count = f32::from(s.digit_count.clamp(1, 4));
        let colon = if !s.show_colon {
            -1.0
        } else if s.colon_alpha.is_finite() {
            s.colon_alpha.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let skew = if s.skew_tan.is_finite() {
            s.skew_tan.clamp(-0.35, 0.35)
        } else {
            0.0
        };
        let glow_k = if s.glow_strength.is_finite() {
            s.glow_strength.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let opacity = if surface.opacity.is_finite() {
            surface.opacity.clamp(0.0, 1.0)
        } else {
            1.0
        };
        Self {
            lit_color: Vec4::new(lit.r, lit.g, lit.b, lit.a),
            unlit_color: Vec4::new(unlit.r, unlit.g, unlit.b, unlit.a),
            glow_color: Vec4::new(glow.r, glow.g, glow.b, glow_k * glow.a),
            digits: Vec4::new(
                f32::from(s.digits[0]),
                f32::from(s.digits[1]),
                f32::from(s.digits[2]),
                f32::from(s.digits[3]),
            ),
            params: Vec4::new(count, colon, skew, opacity),
        }
    }

    /// Quantized bit-exact interning key shared by static identical displays.
    #[must_use]
    pub const fn intern_key(&self) -> [u32; 20] {
        let lit = quantize_vec4_bits(self.lit_color);
        let unlit = quantize_vec4_bits(self.unlit_color);
        let glow = quantize_vec4_bits(self.glow_color);
        let digits = quantize_vec4_bits(self.digits);
        let params = quantize_vec4_bits(self.params);
        [
            lit[0], lit[1], lit[2], lit[3], unlit[0], unlit[1], unlit[2], unlit[3], glow[0],
            glow[1], glow[2], glow[3], digits[0], digits[1], digits[2], digits[3], params[0],
            params[1], params[2], params[3],
        ]
    }
}

/// Bevy [`UiMaterial`] rendering crisp analytical 7-segment VFD / LED digits.
#[derive(AsBindGroup, Asset, TypePath, Debug, Clone)]
pub struct SegmentDisplayMaterial {
    /// Packed `80 B` uniform block.
    #[uniform(0)]
    pub uniform: SegmentDisplayUniform,
}

impl UiMaterial for SegmentDisplayMaterial {
    fn fragment_shader() -> ShaderRef {
        ShaderRef::Path(crate::shaders::SEGMENT_DISPLAY_SHADER_URI.into())
    }
}

/// Component rendering an analytical 7-segment VFD / LED readout on any Bevy UI `Node`.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct SegmentDisplaySurface {
    /// Pure `#![no_std]` segment digit bitmasks, colon illumination, slant, and phosphor palette.
    pub spec: SegmentDisplaySpec,
    /// Effective opacity multiplier (`0.0..=1.0`, driven automatically by `SubtreeOpacity`).
    pub opacity: f32,
}

impl SegmentDisplaySurface {
    /// Wraps a [`SegmentDisplaySpec`] at full opacity (`1.0`).
    #[must_use]
    pub const fn new(spec: SegmentDisplaySpec) -> Self {
        Self { spec, opacity: 1.0 }
    }
}

/// Optional clock colon pulse animator attached alongside [`SegmentDisplaySurface`].
///
/// Smoothly pulses or blinks the center `:` colon at `period_secs` (`1.0 s` default) while
/// holding steady at `1.0` automatically whenever `A11yPreferences::reduced_motion` is enabled.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct SegmentClockBlink {
    /// Full blink cycle duration in seconds (`1.0` = `1 Hz`).
    pub period_secs: f32,
    /// Accumulated phase clock in seconds.
    pub phase_secs: f32,
    /// Minimum colon illumination at the dim phase (`0.08..=0.35`).
    pub min_alpha: f32,
    /// When `true`, uses a smooth phosphor-afterglow cosine pulse; when `false`, crisp 50% duty blink.
    pub smooth_pulse: bool,
}

impl Default for SegmentClockBlink {
    fn default() -> Self {
        Self {
            period_secs: 1.0,
            phase_secs: 0.0,
            min_alpha: 0.14,
            smooth_pulse: true,
        }
    }
}

/// Declarative `vut!`-compatible 7-segment VFD / LED digital clock & numeric readout widget.
#[derive(Debug, Clone)]
pub struct SegmentDisplay {
    /// Segment digit masks, colon illumination, slant, and colors.
    pub spec: SegmentDisplaySpec,
    /// Optional animated colon blinker for live clocks.
    pub blink: Option<SegmentClockBlink>,
    /// Logical width in pixels (`None` uses default `88 px`).
    pub width_px: f32,
    /// Logical height in pixels (`None` uses default `28 px`).
    pub height_px: f32,
    /// Optional `AccessKit` accessibility label.
    pub label: String,
    /// Layout & style modifier.
    pub modifier: Modifier,
}

impl SegmentDisplay {
    /// Creates a 4-digit `HH:MM` animated VFD digital clock (`1 Hz` smooth phosphor colon blink).
    #[must_use]
    pub fn clock(hours: u8, minutes: u8) -> Self {
        Self {
            spec: SegmentDisplaySpec::clock_hhmm(hours, minutes, true),
            blink: Some(SegmentClockBlink::default()),
            width_px: 88.0,
            height_px: 28.0,
            label: String::from("Digital Clock"),
            modifier: Modifier::new(),
        }
    }

    /// Creates a 1–4 digit numeric VFD readout (e.g., speedometer, timer, BPM, or counter).
    #[must_use]
    pub fn integer(value: u32, digits: u8, zero_pad: bool) -> Self {
        let clamped = digits.clamp(1, 4);
        Self {
            spec: SegmentDisplaySpec::integer(value, clamped, zero_pad),
            blink: None,
            width_px: f32::from(clamped) * 19.0 + 6.0,
            height_px: 28.0,
            label: String::from("Digital Readout"),
            modifier: Modifier::new(),
        }
    }

    /// Sets explicit logical width and height in pixels.
    #[must_use]
    pub const fn dimensions(mut self, width_px: f32, height_px: f32) -> Self {
        self.width_px = width_px.max(12.0);
        self.height_px = height_px.max(10.0);
        self
    }

    /// Sets lit phosphor, dim unlit glass ghost, and outer bloom colors.
    #[must_use]
    pub const fn colors(
        mut self,
        lit_color: RgbaColor,
        unlit_color: RgbaColor,
        glow_color: RgbaColor,
    ) -> Self {
        self.spec = self.spec.with_colors(lit_color, unlit_color, glow_color);
        self
    }

    /// Sets retro italic slant tangent and phosphor bloom strength.
    #[must_use]
    pub const fn style(mut self, skew_tan: f32, glow_strength: f32) -> Self {
        self.spec = self.spec.with_style(skew_tan, glow_strength);
        self
    }

    /// Enables or disables animated colon blinking.
    #[must_use]
    pub const fn blink(mut self, blink: Option<SegmentClockBlink>) -> Self {
        self.blink = blink;
        self
    }

    /// Sets the `AccessKit` label.
    #[must_use]
    pub fn label(mut self, label: impl Into<String>) -> Self {
        self.label = label.into();
        self
    }
}

impl HasModifier for SegmentDisplay {
    fn modifier_mut(&mut self) -> &mut Modifier {
        &mut self.modifier
    }
}

impl Widget for SegmentDisplay {
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, _: &VutEnvironment) -> Entity {
        let mut cmd = parent.spawn((
            Node {
                width: Val::Px(self.width_px),
                height: Val::Px(self.height_px),
                flex_shrink: 0.0,
                ..default()
            },
            BackgroundColor(Color::NONE),
            SegmentDisplaySurface::new(self.spec),
            A11yNode::new(A11yRole::Status).label(self.label),
            Pickable::IGNORE,
            Name::new("SegmentDisplay"),
        ));
        if let Some(blink) = self.blink {
            cmd.insert(blink);
        }
        self.modifier.apply(&mut cmd);
        cmd.id()
    }
}

/// Plugin registering `segment_display.wesl`, [`SegmentDisplayMaterial`], interned GPU material
/// sync, and [`SegmentClockBlink`] animation.
#[derive(Debug, Default, Clone, Copy)]
pub struct VutSegmentDisplayPlugin;

impl Plugin for VutSegmentDisplayPlugin {
    fn build(&self, app: &mut App) {
        debug_assert_eq!(
            SegmentDisplayUniform::SHADER_SIZE.get(),
            SEGMENT_DISPLAY_UNIFORM_BYTES
        );
        if app.world().contains_resource::<AssetServer>()
            && app.world().contains_resource::<Assets<Shader>>()
        {
            crate::shaders::insert_embedded_wesl(
                app,
                crate::shaders::SEGMENT_DISPLAY_ASSET_PATH,
                crate::shaders::segment_display::PRECOMPILED_POINTS,
            );
            app.add_plugins(UiMaterialPlugin::<SegmentDisplayMaterial>::default());
        }
        app.init_resource::<MaterialInternCache<[u32; 20], SegmentDisplayMaterial>>()
            .add_systems(
                Update,
                animate_segment_clock_blinks.run_if(any_with_component::<SegmentClockBlink>),
            )
            .add_systems(
                PostUpdate,
                sync_segment_display_materials
                    .run_if(any_with_component::<SegmentDisplaySurface>)
                    .after(crate::surfaces::propagate_subtree_opacity_system)
                    .after(UiSystems::Layout),
            );
    }
}

type ClockBlinkQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static mut SegmentClockBlink,
        &'static mut SegmentDisplaySurface,
        Option<&'static Node>,
        Option<&'static InheritedVisibility>,
    ),
>;

/// Animates visible [`SegmentClockBlink`] colon illumination (holds steady under `reduced_motion`,
/// freezes while occluded/hidden, and stays phase-accurate across `500 ms` low-power sleep wakes).
#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
pub fn animate_segment_clock_blinks(
    time: Option<Res<'_, Time>>,
    a11y: Option<Res<'_, A11yPreferencesRes>>,
    mut q: ClockBlinkQuery<'_, '_>,
) {
    let reduced_motion = a11y.as_deref().is_some_and(|p| p.0.reduced_motion);
    let raw_dt = time.as_deref().map_or(1.0 / 60.0, Time::delta_secs);
    let dt = if raw_dt.is_finite() {
        raw_dt.clamp(0.0, 1.0)
    } else {
        0.0
    };

    for (mut blink, mut surf, node_opt, vis_opt) in &mut q {
        if node_opt.is_some_and(|n| n.display == Display::None) || vis_opt.is_some_and(|v| !v.get())
        {
            continue;
        }
        if reduced_motion {
            if (surf.as_ref().spec.colon_alpha - 1.0).abs() > 1e-3 {
                surf.spec.colon_alpha = 1.0;
            }
            continue;
        }
        if dt <= 0.0 {
            continue;
        }
        let period = blink.as_ref().period_secs.clamp(0.2, 10.0);
        let next_phase = (blink.as_ref().phase_secs + dt).rem_euclid(period);
        blink.phase_secs = next_phase;
        let t = next_phase / period;
        let min_a = blink.as_ref().min_alpha.clamp(0.0, 0.95);
        let target_a = if blink.as_ref().smooth_pulse {
            let wave = 0.5 + 0.5 * (t * core::f32::consts::TAU).cos();
            min_a + (1.0 - min_a) * wave * wave
        } else if t < 0.5 {
            1.0
        } else {
            min_a
        };
        if (surf.as_ref().spec.colon_alpha - target_a).abs() > 0.015 {
            surf.spec.colon_alpha = target_a;
        }
    }
}

type DirtySegmentSurfaceQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static SegmentDisplaySurface,
        Option<&'static SegmentClockBlink>,
        Option<&'static mut BackgroundColor>,
        Option<&'static mut MaterialNode<SegmentDisplayMaterial>>,
    ),
    Or<(Added<SegmentDisplaySurface>, Changed<SegmentDisplaySurface>)>,
>;

/// Synchronizes dirty [`SegmentDisplaySurface`] components onto interned or private GPU handles.
pub fn sync_segment_display_materials(
    mut commands: Commands<'_, '_>,
    mut cache: ResMut<'_, MaterialInternCache<[u32; 20], SegmentDisplayMaterial>>,
    mut materials: Option<ResMut<'_, Assets<SegmentDisplayMaterial>>>,
    mut query: DirtySegmentSurfaceQuery<'_, '_>,
) {
    let Some(ref mut mat_assets) = materials else {
        return;
    };
    if query.is_empty() {
        return;
    }
    for (entity, surface, blink_opt, bg_opt, mat_opt) in &mut query {
        let uniform = SegmentDisplayUniform::from_surface(surface);
        let key = uniform.intern_key();
        let is_dynamic = blink_opt.is_some() || is_mid_fade_opacity(surface.opacity);
        cache.sync_material_handle(
            (entity, is_dynamic, key),
            mat_opt,
            mat_assets,
            (
                || SegmentDisplayMaterial { uniform },
                |existing| existing.uniform != uniform,
                |existing| existing.uniform = uniform,
            ),
            &mut commands,
        );
        if let Some(mut bg) = bg_opt
            && bg.as_ref().0 != Color::NONE
        {
            bg.0 = Color::NONE;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn segment_display_uniform_is_80_bytes_and_blinks_unless_reduced_motion() {
        assert_eq!(
            SegmentDisplayUniform::SHADER_SIZE.get(),
            SEGMENT_DISPLAY_UNIFORM_BYTES
        );
        let mut app = App::new();
        app.init_resource::<Assets<SegmentDisplayMaterial>>()
            .init_resource::<A11yPreferencesRes>()
            .add_plugins((MinimalPlugins, VutSegmentDisplayPlugin));

        let env = VutEnvironment::new();
        let root = app
            .world_mut()
            .spawn((Node::default(), InheritedVisibility::VISIBLE))
            .id();
        let mut disp = Entity::PLACEHOLDER;
        app.world_mut().commands().entity(root).with_children(|p| {
            disp = SegmentDisplay::clock(17, 39).spawn(p, &env);
        });
        app.world_mut().flush();
        app.world_mut()
            .entity_mut(disp)
            .insert(InheritedVisibility::VISIBLE);
        app.update();

        assert!(
            app.world()
                .get::<MaterialNode<SegmentDisplayMaterial>>(disp)
                .is_some()
        );

        // Advance phase to half-period (0.5 s) -> colon dims smoothly.
        app.world_mut()
            .get_mut::<SegmentClockBlink>(disp)
            .expect("blink")
            .phase_secs = 0.48;
        app.update();
        let dimmed = app
            .world()
            .get::<SegmentDisplaySurface>(disp)
            .expect("surface")
            .spec
            .colon_alpha;
        assert!(dimmed < 0.35, "expected dimmed colon at 0.5s, got {dimmed}");

        // Reduced motion holds colon steady at 1.0.
        app.world_mut()
            .resource_mut::<A11yPreferencesRes>()
            .0
            .reduced_motion = true;
        app.update();
        let steady = app
            .world()
            .get::<SegmentDisplaySurface>(disp)
            .expect("surface")
            .spec
            .colon_alpha;
        assert!((steady - 1.0).abs() < 1e-3);

        // 4-digit integer readout disables the colon slot (`params.y < 0.0`).
        let int_uniform = SegmentDisplayUniform::from_surface(&SegmentDisplaySurface::new(
            SegmentDisplaySpec::integer(1986, 4, true),
        ));
        assert!(
            int_uniform.params.y < 0.0,
            "4-digit integer must suppress colon slot, got {}",
            int_uniform.params.y
        );
    }
}
