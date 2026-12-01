//! Strongly-typed `wgsl-tmpl` shader modules and zero-copy Bevy embedded registration.
//!
//! Covers all `TonaRack` 2D background, patch-cable, waveform, and spectrum `.tmpl.wesl` shaders.

use bevy::prelude::*;

mod generated {
    include!(concat!(env!("OUT_DIR"), "/tonarack_shaders.rs"));
}

pub use generated::tonarack_shaders::{
    self, ALL_KERNEL_SOURCES, ALL_KERNELS, KernelMatrixEntry, dj_spectrum, dj_waveform,
    tonarack_background, waveform_material, wire,
};

/// Embedded asset registry path for [`crate::simulation::visuals::TonaRackBackgroundMaterial`].
pub const BACKGROUND_ASSET_PATH: &str = "tonarack/shaders/tonarack_background.wesl";
/// Bevy `embedded://` URI for [`BACKGROUND_ASSET_PATH`].
pub const BACKGROUND_SHADER_URI: &str = "embedded://tonarack/shaders/tonarack_background.wesl";

/// Embedded asset registry path for [`crate::ui::materials::wire::WireMaterial`].
pub const WIRE_ASSET_PATH: &str = "tonarack/shaders/wire.wesl";
/// Bevy `embedded://` URI for [`WIRE_ASSET_PATH`].
pub const WIRE_SHADER_URI: &str = "embedded://tonarack/shaders/wire.wesl";

/// Embedded asset registry path for [`crate::ui::materials::WaveformMaterial`].
pub const WAVEFORM_ASSET_PATH: &str = "tonarack/shaders/waveform_material.wesl";
/// Bevy `embedded://` URI for [`WAVEFORM_ASSET_PATH`].
pub const WAVEFORM_SHADER_URI: &str = "embedded://tonarack/shaders/waveform_material.wesl";

/// Embedded asset registry path for [`crate::ui::widgets::spectrum::SpectrumMaterial`].
pub const DJ_SPECTRUM_ASSET_PATH: &str = "tonarack/shaders/dj_spectrum.wesl";
/// Bevy `embedded://` URI for [`DJ_SPECTRUM_ASSET_PATH`].
pub const DJ_SPECTRUM_SHADER_URI: &str = "embedded://tonarack/shaders/dj_spectrum.wesl";

/// Embedded asset registry path for [`crate::ui::widgets::waveform::DjWaveformMaterial`].
pub const DJ_WAVEFORM_ASSET_PATH: &str = "tonarack/shaders/dj_waveform.wesl";
/// Bevy `embedded://` URI for [`DJ_WAVEFORM_ASSET_PATH`].
pub const DJ_WAVEFORM_SHADER_URI: &str = "embedded://tonarack/shaders/dj_waveform.wesl";

const _: () = {
    assert!(
        vut::shaders::try_primary_wesl_source(tonarack_background::PRECOMPILED_POINTS).is_some()
    );
    assert!(vut::shaders::try_primary_wesl_source(wire::PRECOMPILED_POINTS).is_some());
    assert!(vut::shaders::try_primary_wesl_source(waveform_material::PRECOMPILED_POINTS).is_some());
    assert!(vut::shaders::try_primary_wesl_source(dj_spectrum::PRECOMPILED_POINTS).is_some());
    assert!(vut::shaders::try_primary_wesl_source(dj_waveform::PRECOMPILED_POINTS).is_some());
};

/// Registers a build-time validated, precompiled `.tmpl.wesl` shader when Bevy's embedded
/// asset registry is active (staying a safe no-op in minimal headless unit tests).
pub fn register_embedded_shader(
    app: &mut App,
    asset_path: &'static str,
    points: &'static [wgsl_tmpl::PrecompiledPoint],
) {
    if app
        .world()
        .contains_resource::<bevy::asset::io::embedded::EmbeddedAssetRegistry>()
    {
        vut::shaders::insert_embedded_wesl(app, asset_path, points);
    }
}

#[cfg(test)]
mod tests {
    use wgsl_tmpl::DeviceFeatures;

    use super::*;

    #[test]
    fn all_tonarack_tmpl_wesl_shaders_pass_fallback_tiers_and_reuse_vut_fragments() {
        assert_eq!(ALL_KERNELS.len(), 5);
        let tiers = DeviceFeatures::STANDARD_WESL_TIERS;
        assert_eq!(
            tonarack_background::verify_fallback_tiers(tiers)
                .expect("tonarack_background tiers")
                .len(),
            tiers.len()
        );
        assert_eq!(
            wire::verify_fallback_tiers(tiers)
                .expect("wire tiers")
                .len(),
            tiers.len()
        );
        assert_eq!(
            waveform_material::verify_fallback_tiers(tiers)
                .expect("waveform_material tiers")
                .len(),
            tiers.len()
        );
        assert_eq!(
            dj_spectrum::verify_fallback_tiers(tiers)
                .expect("dj_spectrum tiers")
                .len(),
            tiers.len()
        );
        assert_eq!(
            dj_waveform::verify_fallback_tiers(tiers)
                .expect("dj_waveform tiers")
                .len(),
            tiers.len()
        );

        let bg_wesl = vut::shaders::primary_wesl_source(tonarack_background::PRECOMPILED_POINTS);
        assert!(
            bg_wesl.contains("fn ign_noise("),
            "tonarack_background must splice shared vut ign_noise.tmpl.wesl fragment"
        );
        for (path, pts) in [
            (
                BACKGROUND_ASSET_PATH,
                tonarack_background::PRECOMPILED_POINTS,
            ),
            (WIRE_ASSET_PATH, wire::PRECOMPILED_POINTS),
            (WAVEFORM_ASSET_PATH, waveform_material::PRECOMPILED_POINTS),
            (DJ_SPECTRUM_ASSET_PATH, dj_spectrum::PRECOMPILED_POINTS),
            (DJ_WAVEFORM_ASSET_PATH, dj_waveform::PRECOMPILED_POINTS),
        ] {
            let src = vut::shaders::primary_wesl_source(pts);
            assert!(!src.contains("//!"), "{path} leaked raw template directive");
            let shader = Shader::from_wesl(src, path);
            assert!(matches!(shader.source, bevy::shader::Source::Wesl(_)));
        }
    }
}
