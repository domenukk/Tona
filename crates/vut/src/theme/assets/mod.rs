//! Pluggable Bevy `AssetLoader` for external `.theme.ron`, `.theme.json`, and W3C DTCG
//! `.tokens.json` manifests with live hot-reload support across desktop, web, and mobile targets.

use bevy::{
    asset::{AssetLoader, LoadContext, io::Reader},
    prelude::*,
};
use vut_core::{ThemeError, ThemeFormat, ThemeManifest};

/// Loaded external theme manifest asset (`.theme.ron`, `.theme.json`, or W3C `.tokens.json`).
#[derive(Asset, TypePath, Debug, Clone)]
pub struct ThemeManifestAsset {
    /// Parsed & schema-validated manifest ready for [`crate::theme::ThemeRegistryRes`].
    pub manifest: ThemeManifest,
}

/// Bevy [`AssetLoader`] supporting `.theme.ron`, `.theme.json`, and W3C DTCG `.tokens.json` files.
#[derive(Default, Debug, TypePath)]
pub struct ThemeManifestAssetLoader;

impl AssetLoader for ThemeManifestAssetLoader {
    type Asset = ThemeManifestAsset;
    type Settings = ();
    type Error = ThemeError;

    async fn load(
        &self,
        reader: &mut dyn Reader,
        (): &Self::Settings,
        load_context: &mut LoadContext<'_>,
    ) -> Result<Self::Asset, Self::Error> {
        let mut bytes = Vec::new();
        reader
            .read_to_end(&mut bytes)
            .await
            .map_err(|e| ThemeError::Parse(format!("I/O error reading theme asset: {e}")))?;
        let text = core::str::from_utf8(&bytes)
            .map_err(|e| ThemeError::Parse(format!("theme asset is not valid UTF-8: {e}")))?;
        let path_str = load_context.path().path().to_string_lossy();
        let format = ThemeFormat::from_path_str(&path_str).ok_or_else(|| {
            ThemeError::Parse(format!("unrecognized theme file extension on '{path_str}'"))
        })?;
        let manifest = ThemeManifest::parse_str(text, format)?;
        Ok(ThemeManifestAsset { manifest })
    }

    fn extensions(&self) -> &[&str] {
        &["theme.ron", "theme.json", "tokens.json"]
    }
}
