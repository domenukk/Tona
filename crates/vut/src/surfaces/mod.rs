//! Modern UI visual surfaces: real-time Dual-Kawase frosted & liquid glass backdrop blur,
//! analytical SDF inset shadows, layered elevation shadows, `OKLab` gradients, and propagating
//! [`SubtreeOpacity`].

pub mod contour;
#[cfg(feature = "glass")]
pub mod glass;
pub mod icon;
#[cfg(feature = "glass")]
pub mod inset_shadow;
pub mod intern;
pub mod opacity;
pub mod shimmer;

use bevy::prelude::*;
pub use contour::{
    ContourHitMask, ContourSdfShaderLib, ContourSurface, DynamicContourMaterial,
    StyledContourMaterial, StyledContourMaterialKey, StyledContourUniform, VutContourPlugin,
    build_contour_uniform, build_contour_uniform_with_a11y, filter_contour_picking_hits,
};
#[cfg(feature = "glass")]
pub use glass::{
    BackdropActivity, BackdropBlurHandle, BackdropRefreshMode, CameraBackdropBlur, GlassConfig,
    GlassSurface, GlassUiMaterial, GlassUniform, GlassVibe, SeeThroughSurface,
    compute_blur_mip_lod,
};
pub use icon::{IconUiMaterial, IconUniform, VutIcon, VutIconSurface};
#[cfg(feature = "glass")]
pub use inset_shadow::{InsetShadowMaterial, InsetShadowSurface, InsetShadowUniform};
pub use intern::{MaterialInternCache, is_mid_fade_opacity, quantize_f32_bits, quantize_vec4_bits};
pub use opacity::{SubtreeOpacity, propagate_subtree_opacity_system};
pub use shimmer::{
    ShimmerPaletteKey, ShimmerPool, ShimmerSurface, ShimmerUiMaterial, ShimmerUniform,
};

/// Plugin registering modern VUT surface materials and propagation systems.
///
/// Wires `GlassUiMaterial` + cached multi-camera Dual-Kawase mip blur, `IconUiMaterial` SDF icons,
/// `StyledContourMaterial` analytical 2D SDF contours, `InsetShadowMaterial`, and `SubtreeOpacity`.
#[derive(Debug, Default, Clone, Copy)]
pub struct VutSurfacesPlugin;

impl Plugin for VutSurfacesPlugin {
    fn build(&self, app: &mut App) {
        use bevy::ecs::schedule::common_conditions::any_with_component;
        let base_op = propagate_subtree_opacity_system
            .run_if(any_with_component::<SubtreeOpacity>)
            .after(crate::theme::sync_themed_styles_system)
            .before(contour::sync_contour_surface_materials)
            .before(icon::sync_vut_icon_materials)
            .before(shimmer::sync_shimmer_surfaces);
        #[cfg(feature = "glass")]
        app.add_systems(
            PostUpdate,
            base_op
                .before(glass::sync_glass_surface_materials)
                .before(inset_shadow::sync_inset_shadow_materials),
        );
        #[cfg(not(feature = "glass"))]
        app.add_systems(PostUpdate, base_op);
        app.add_plugins(icon::VutIconPlugin);
        app.add_plugins(contour::VutContourPlugin);
        app.add_plugins(shimmer::VutShimmerPlugin);
        #[cfg(feature = "glass")]
        {
            app.add_plugins(glass::VutGlassPlugin);
            app.add_plugins(inset_shadow::VutInsetShadowPlugin);
        }
    }
}
