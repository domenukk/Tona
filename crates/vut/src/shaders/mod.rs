//! Strongly-typed `wgsl-tmpl` shader modules and zero-copy Bevy embedded registration.
//!
//! Exposes reflected GPU uniform layouts, binding slot metadata, reusable `.tmpl.wesl`
//! fragments ([`FRAGMENTS`]), and canonical embedded asset URIs for all VUT shaders.

use std::path::{Path, PathBuf};

use bevy::{asset::io::embedded::EmbeddedAssetRegistry, prelude::*};
use wgsl_tmpl::PrecompiledPoint;

mod generated {
    include!(concat!(env!("OUT_DIR"), "/vut_shaders.rs"));
}

pub use generated::vut_shaders::{
    self, ALL_KERNEL_SOURCES, ALL_KERNELS, FRAGMENTS, KernelMatrixEntry, contour, contour_sdf,
    glass, icon, inset_shadow, kawase, segment_display, shimmer,
};

/// Embedded asset registry path for the shared 16-silhouette 2D SDF library.
pub const CONTOUR_SDF_ASSET_PATH: &str = "vut/surfaces/contour/contour_sdf.wesl";
/// Bevy `embedded://` URI for [`CONTOUR_SDF_ASSET_PATH`].
pub const CONTOUR_SDF_SHADER_URI: &str = "embedded://vut/surfaces/contour/contour_sdf.wesl";

/// Embedded asset registry path for [`crate::surfaces::StyledContourMaterial`].
pub const CONTOUR_ASSET_PATH: &str = "vut/surfaces/contour/contour.wesl";
/// Bevy `embedded://` URI for [`CONTOUR_ASSET_PATH`].
pub const CONTOUR_SHADER_URI: &str = "embedded://vut/surfaces/contour/contour.wesl";

/// Embedded asset registry path for the Dual-Kawase backdrop-blur pass.
pub const KAWASE_ASSET_PATH: &str = "vut/surfaces/glass/kawase.wesl";
/// Bevy `embedded://` URI for [`KAWASE_ASSET_PATH`].
pub const KAWASE_SHADER_URI: &str = "embedded://vut/surfaces/glass/kawase.wesl";

/// Embedded asset registry path for [`crate::surfaces::GlassUiMaterial`].
pub const GLASS_ASSET_PATH: &str = "vut/surfaces/glass/glass.wesl";
/// Bevy `embedded://` URI for [`GLASS_ASSET_PATH`].
pub const GLASS_SHADER_URI: &str = "embedded://vut/surfaces/glass/glass.wesl";

/// Embedded asset registry path for [`crate::surfaces::IconUiMaterial`].
pub const ICON_ASSET_PATH: &str = "vut/surfaces/icon/icon.wesl";
/// Bevy `embedded://` URI for [`ICON_ASSET_PATH`].
pub const ICON_SHADER_URI: &str = "embedded://vut/surfaces/icon/icon.wesl";

/// Embedded asset registry path for [`crate::surfaces::InsetShadowMaterial`].
pub const INSET_SHADOW_ASSET_PATH: &str = "vut/surfaces/inset_shadow/inset_shadow.wesl";
/// Bevy `embedded://` URI for [`INSET_SHADOW_ASSET_PATH`].
pub const INSET_SHADOW_SHADER_URI: &str = "embedded://vut/surfaces/inset_shadow/inset_shadow.wesl";

/// Embedded asset registry path for [`crate::widgets::hud::segment_display::SegmentDisplayMaterial`].
pub const SEGMENT_DISPLAY_ASSET_PATH: &str = "vut/widgets/hud/segment_display/segment_display.wesl";
/// Bevy `embedded://` URI for [`SEGMENT_DISPLAY_ASSET_PATH`].
pub const SEGMENT_DISPLAY_SHADER_URI: &str =
    "embedded://vut/widgets/hud/segment_display/segment_display.wesl";

/// Embedded asset registry path for [`crate::surfaces::ShimmerUiMaterial`].
pub const SHIMMER_ASSET_PATH: &str = "vut/surfaces/shimmer/shimmer.wesl";
/// Bevy `embedded://` URI for [`SHIMMER_ASSET_PATH`].
pub const SHIMMER_SHADER_URI: &str = "embedded://vut/surfaces/shimmer/shimmer.wesl";

/// Extracts the build-time precompiled canonical WESL source from `points[0]` with zero allocation.
#[must_use]
pub const fn try_primary_wesl_source(points: &'static [PrecompiledPoint]) -> Option<&'static str> {
    match points {
        [first, ..] => first.wesl_source,
        [] => None,
    }
}

/// Returns the precompiled canonical WESL source from `points[0]` (verified non-empty at compile
/// time for every VUT and downstream shader below).
#[must_use]
pub const fn primary_wesl_source(points: &'static [PrecompiledPoint]) -> &'static str {
    match try_primary_wesl_source(points) {
        Some(src) => src,
        None => "",
    }
}

const _: () = {
    assert!(try_primary_wesl_source(contour_sdf::PRECOMPILED_POINTS).is_some());
    assert!(try_primary_wesl_source(contour::PRECOMPILED_POINTS).is_some());
    assert!(try_primary_wesl_source(glass::PRECOMPILED_POINTS).is_some());
    assert!(try_primary_wesl_source(kawase::PRECOMPILED_POINTS).is_some());
    assert!(try_primary_wesl_source(icon::PRECOMPILED_POINTS).is_some());
    assert!(try_primary_wesl_source(inset_shadow::PRECOMPILED_POINTS).is_some());
    assert!(try_primary_wesl_source(segment_display::PRECOMPILED_POINTS).is_some());
    assert!(try_primary_wesl_source(shimmer::PRECOMPILED_POINTS).is_some());
};

/// Inserts a build-time validated, precompiled `.tmpl.wesl` shader into Bevy's
/// [`EmbeddedAssetRegistry`] at `asset_path` with zero heap allocation.
pub fn insert_embedded_wesl(
    app: &mut App,
    asset_path: &'static str,
    points: &'static [PrecompiledPoint],
) {
    let Some(wesl_src) = try_primary_wesl_source(points) else {
        tracing::error!(
            asset_path,
            "missing precompiled WESL point; build.rs must use PrecompiledPointsMode::Always"
        );
        return;
    };
    let embedded = app.world_mut().resource_mut::<EmbeddedAssetRegistry>();
    embedded.insert_asset(PathBuf::new(), Path::new(asset_path), wesl_src.as_bytes());
}

#[cfg(test)]
mod tests {
    use wgsl_tmpl::DeviceFeatures;

    use super::*;

    #[test]
    fn all_vut_tmpl_wesl_shaders_satisfy_every_wesl_tier_and_load_into_bevy() {
        assert_eq!(FRAGMENTS.len(), 3);
        assert_eq!(ALL_KERNELS.len(), 8);

        let tiers = DeviceFeatures::STANDARD_WESL_TIERS;
        assert_eq!(
            contour_sdf::verify_fallback_tiers(tiers)
                .expect("contour_sdf tiers")
                .len(),
            tiers.len()
        );
        assert_eq!(
            contour::verify_fallback_tiers(tiers)
                .expect("contour tiers")
                .len(),
            tiers.len()
        );
        assert_eq!(
            glass::verify_fallback_tiers(tiers)
                .expect("glass tiers")
                .len(),
            tiers.len()
        );
        assert_eq!(
            kawase::verify_fallback_tiers(tiers)
                .expect("kawase tiers")
                .len(),
            tiers.len()
        );
        assert_eq!(
            icon::verify_fallback_tiers(tiers)
                .expect("icon tiers")
                .len(),
            tiers.len()
        );
        assert_eq!(
            inset_shadow::verify_fallback_tiers(tiers)
                .expect("inset_shadow tiers")
                .len(),
            tiers.len()
        );
        assert_eq!(
            segment_display::verify_fallback_tiers(tiers)
                .expect("segment_display tiers")
                .len(),
            tiers.len()
        );
        assert_eq!(
            shimmer::verify_fallback_tiers(tiers)
                .expect("shimmer tiers")
                .len(),
            tiers.len()
        );

        // Verify zero-allocation precompiled WESL instantiation into Bevy `Shader::from_wesl`
        // AND dynamic specialization with validated bounded parameters:
        for (path, pts) in [
            (CONTOUR_SDF_ASSET_PATH, contour_sdf::PRECOMPILED_POINTS),
            (CONTOUR_ASSET_PATH, contour::PRECOMPILED_POINTS),
            (GLASS_ASSET_PATH, glass::PRECOMPILED_POINTS),
            (KAWASE_ASSET_PATH, kawase::PRECOMPILED_POINTS),
            (ICON_ASSET_PATH, icon::PRECOMPILED_POINTS),
            (INSET_SHADOW_ASSET_PATH, inset_shadow::PRECOMPILED_POINTS),
            (
                SEGMENT_DISPLAY_ASSET_PATH,
                segment_display::PRECOMPILED_POINTS,
            ),
            (SHIMMER_ASSET_PATH, shimmer::PRECOMPILED_POINTS),
        ] {
            let src = primary_wesl_source(pts);
            assert!(!src.trim().is_empty(), "{path} embedded empty WESL source");
            assert!(
                !src.contains("/*!"),
                "{path} leaked raw template frontmatter"
            );
            assert!(!src.contains("//!"), "{path} leaked raw template directive");
            let shader = Shader::from_wesl(src, path);
            assert!(matches!(shader.source, bevy::shader::Source::Wesl(_)));
        }

        let two_digit = segment_display::Params::builder()
            .max_digits(2)
            .max_skew_tan(segment_display::bounds::MAX_SKEW_TAN_MAX)
            .build()
            .validate()
            .expect("valid 2-digit specialization")
            .expand_cached()
            .expect("cached WESL expansion");
        assert!(two_digit.as_str().contains("const MAX_DIGITS: i32 = 2i;"));
        assert_eq!(contour::RIBBON_KIND_ID, 10_i32);
        assert!((kawase::DOWNSAMPLE_NORM - 8.0_f32).abs() <= f32::EPSILON);
        assert!((kawase::UPSAMPLE_NORM - 12.0_f32).abs() <= f32::EPSILON);
        assert_eq!(
            kawase::KawaseMode::VARIANT_NAMES,
            &["Downsample", "Upsample"]
        );
        assert_eq!(kawase::KawaseMode::Downsample.get(), 0_u32);
        assert_eq!(kawase::KawaseMode::Upsample.get(), 1_u32);
    }
}
