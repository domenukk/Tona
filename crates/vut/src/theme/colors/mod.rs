use bevy::prelude::*;

use super::tokens::ThemeTokens;

/// Tactile palette enumeration.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TactilePalette {
    /// `ChassisDark` variant.
    ChassisDark,
    /// `InsetGrey` variant.
    InsetGrey,
    /// `ChassisWhite` variant.
    ChassisWhite,
    /// `SafetyOrange` variant.
    SafetyOrange,
    /// `SafetyCyan` variant.
    SafetyCyan,
    /// `SafetyLime` variant.
    SafetyLime,
    /// `SafetyRed` variant.
    SafetyRed,
    /// `Transparent` variant.
    Transparent,
}

impl From<TactilePalette> for Color {
    fn from(theme: TactilePalette) -> Self {
        match theme {
            TactilePalette::ChassisDark => Self::srgb(0.12, 0.12, 0.12),
            TactilePalette::InsetGrey => Self::srgb(0.20, 0.20, 0.20),
            TactilePalette::ChassisWhite => Self::srgb(0.95, 0.95, 0.95),
            TactilePalette::SafetyOrange => Self::srgb(1.0, 0.4, 0.0),
            TactilePalette::SafetyCyan => Self::srgb(0.0, 0.8, 1.0),
            TactilePalette::SafetyLime => Self::srgb(0.6, 1.0, 0.0),
            TactilePalette::SafetyRed => Self::srgb(1.0, 0.2, 0.2),
            TactilePalette::Transparent => Self::NONE,
        }
    }
}

impl TactilePalette {
    /// Field grey.
    #[must_use]
    pub const fn field_grey() -> ThemeTokens {
        ThemeTokens::field_grey()
    }

    /// Safety orange.
    #[must_use]
    pub const fn safety_orange() -> ThemeTokens {
        ThemeTokens::safety_orange()
    }

    /// Midnight studio.
    #[must_use]
    pub const fn midnight_studio() -> ThemeTokens {
        ThemeTokens::midnight_studio()
    }
}

/// Themed color enumeration.
#[derive(Component, Debug, Clone, PartialEq, Eq, Reflect)]
pub enum ThemedColor {
    /// `BackgroundSurface` variant.
    BackgroundSurface,
    /// `BackgroundSurfaceDim` variant.
    BackgroundSurfaceDim,
    /// `BackgroundSurfaceBright` variant.
    BackgroundSurfaceBright,
    /// `BackgroundSurfaceContainer` variant.
    BackgroundSurfaceContainer,
    /// `BackgroundSurfaceContainerHigh` variant.
    BackgroundSurfaceContainerHigh,
    /// `BackgroundPrimary` variant.
    BackgroundPrimary,
    /// `BackgroundPrimaryContainer` variant.
    BackgroundPrimaryContainer,
    /// `BackgroundSecondary` variant.
    BackgroundSecondary,
    /// `BackgroundTertiary` variant.
    BackgroundTertiary,
    /// `BackgroundError` variant.
    BackgroundError,

    /// `TextOnSurface` variant.
    TextOnSurface,
    /// `TextOnSurfaceVariant` variant.
    TextOnSurfaceVariant,
    /// `TextOnPrimary` variant.
    TextOnPrimary,
    /// `TextOnPrimaryContainer` variant.
    TextOnPrimaryContainer,
    /// `TextOnSecondary` variant.
    TextOnSecondary,
    /// `TextOnTertiary` variant.
    TextOnTertiary,
    /// `TextOnError` variant.
    TextOnError,

    /// `BorderOutline` variant.
    BorderOutline,
    /// `BorderOutlineVariant` variant.
    BorderOutlineVariant,
    /// `BorderFocusRing` variant.
    BorderFocusRing,
}

impl ThemedColor {
    /// Returns whether `is_background` holds.
    #[must_use]
    pub const fn is_background(&self) -> bool {
        matches!(
            self,
            Self::BackgroundSurface
                | Self::BackgroundSurfaceDim
                | Self::BackgroundSurfaceBright
                | Self::BackgroundSurfaceContainer
                | Self::BackgroundSurfaceContainerHigh
                | Self::BackgroundPrimary
                | Self::BackgroundPrimaryContainer
                | Self::BackgroundSecondary
                | Self::BackgroundTertiary
                | Self::BackgroundError
        )
    }

    /// Returns whether `is_text` holds.
    #[must_use]
    pub const fn is_text(&self) -> bool {
        matches!(
            self,
            Self::TextOnSurface
                | Self::TextOnSurfaceVariant
                | Self::TextOnPrimary
                | Self::TextOnPrimaryContainer
                | Self::TextOnSecondary
                | Self::TextOnTertiary
                | Self::TextOnError
        )
    }

    /// Returns whether `is_border` holds.
    #[must_use]
    pub const fn is_border(&self) -> bool {
        matches!(
            self,
            Self::BorderOutline | Self::BorderOutlineVariant | Self::BorderFocusRing
        )
    }
}

impl From<TactilePalette> for ThemedColor {
    fn from(legacy: TactilePalette) -> Self {
        match legacy {
            TactilePalette::ChassisDark | TactilePalette::Transparent => Self::BackgroundSurface,
            TactilePalette::InsetGrey => Self::BackgroundSurfaceDim,
            TactilePalette::ChassisWhite => Self::TextOnSurface,
            TactilePalette::SafetyOrange => Self::BackgroundPrimary,
            TactilePalette::SafetyCyan => Self::BackgroundSecondary,
            TactilePalette::SafetyLime => Self::BackgroundTertiary,
            TactilePalette::SafetyRed => Self::BackgroundError,
        }
    }
}
