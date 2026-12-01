use bevy::prelude::*;

use super::{colors::ThemedColor, tokens::ThemeTokens};

/// Theme ext trait.
pub trait ThemeExt: crate::widget::Widget + Sized {
    /// Background surface.
    #[must_use]
    fn bg_surface(self) -> crate::widget::InsertBundle<Self, (ThemedColor, BackgroundColor)> {
        let color = ThemeTokens::default().surface;
        crate::widget::WidgetExt::insert(
            self,
            (ThemedColor::BackgroundSurface, BackgroundColor(color)),
        )
    }

    /// Background surface dim.
    #[must_use]
    fn bg_surface_dim(self) -> crate::widget::InsertBundle<Self, (ThemedColor, BackgroundColor)> {
        let color = ThemeTokens::default().surface_dim;
        crate::widget::WidgetExt::insert(
            self,
            (ThemedColor::BackgroundSurfaceDim, BackgroundColor(color)),
        )
    }

    /// Background surface bright.
    #[must_use]
    fn bg_surface_bright(
        self,
    ) -> crate::widget::InsertBundle<Self, (ThemedColor, BackgroundColor)> {
        let color = ThemeTokens::default().surface_bright;
        crate::widget::WidgetExt::insert(
            self,
            (ThemedColor::BackgroundSurfaceBright, BackgroundColor(color)),
        )
    }

    /// Background surface container.
    #[must_use]
    fn bg_surface_container(
        self,
    ) -> crate::widget::InsertBundle<Self, (ThemedColor, BackgroundColor)> {
        let color = ThemeTokens::default().surface_container;
        crate::widget::WidgetExt::insert(
            self,
            (
                ThemedColor::BackgroundSurfaceContainer,
                BackgroundColor(color),
            ),
        )
    }

    /// Background surface container high.
    #[must_use]
    fn bg_surface_container_high(
        self,
    ) -> crate::widget::InsertBundle<Self, (ThemedColor, BackgroundColor)> {
        let color = ThemeTokens::default().surface_container_high;
        crate::widget::WidgetExt::insert(
            self,
            (
                ThemedColor::BackgroundSurfaceContainerHigh,
                BackgroundColor(color),
            ),
        )
    }

    /// Background primary.
    #[must_use]
    fn bg_primary(self) -> crate::widget::InsertBundle<Self, (ThemedColor, BackgroundColor)> {
        let color = ThemeTokens::default().primary;
        crate::widget::WidgetExt::insert(
            self,
            (ThemedColor::BackgroundPrimary, BackgroundColor(color)),
        )
    }

    /// Background primary container.
    #[must_use]
    fn bg_primary_container(
        self,
    ) -> crate::widget::InsertBundle<Self, (ThemedColor, BackgroundColor)> {
        let color = ThemeTokens::default().primary_container;
        crate::widget::WidgetExt::insert(
            self,
            (
                ThemedColor::BackgroundPrimaryContainer,
                BackgroundColor(color),
            ),
        )
    }

    /// Background secondary.
    #[must_use]
    fn bg_secondary(self) -> crate::widget::InsertBundle<Self, (ThemedColor, BackgroundColor)> {
        let color = ThemeTokens::default().secondary;
        crate::widget::WidgetExt::insert(
            self,
            (ThemedColor::BackgroundSecondary, BackgroundColor(color)),
        )
    }

    /// Background tertiary.
    #[must_use]
    fn bg_tertiary(self) -> crate::widget::InsertBundle<Self, (ThemedColor, BackgroundColor)> {
        let color = ThemeTokens::default().tertiary;
        crate::widget::WidgetExt::insert(
            self,
            (ThemedColor::BackgroundTertiary, BackgroundColor(color)),
        )
    }

    /// Background error.
    #[must_use]
    fn bg_error(self) -> crate::widget::InsertBundle<Self, (ThemedColor, BackgroundColor)> {
        let color = ThemeTokens::default().error;
        crate::widget::WidgetExt::insert(
            self,
            (ThemedColor::BackgroundError, BackgroundColor(color)),
        )
    }

    /// Text on surface.
    #[must_use]
    fn text_on_surface(self) -> crate::widget::InsertBundle<Self, (ThemedColor, TextColor)> {
        let color = ThemeTokens::default().on_surface;
        crate::widget::WidgetExt::insert(self, (ThemedColor::TextOnSurface, TextColor(color)))
    }

    /// Text on surface variant.
    #[must_use]
    fn text_on_surface_variant(
        self,
    ) -> crate::widget::InsertBundle<Self, (ThemedColor, TextColor)> {
        let color = ThemeTokens::default().on_surface_variant;
        crate::widget::WidgetExt::insert(
            self,
            (ThemedColor::TextOnSurfaceVariant, TextColor(color)),
        )
    }

    /// Text on primary.
    #[must_use]
    fn text_on_primary(self) -> crate::widget::InsertBundle<Self, (ThemedColor, TextColor)> {
        let color = ThemeTokens::default().on_primary;
        crate::widget::WidgetExt::insert(self, (ThemedColor::TextOnPrimary, TextColor(color)))
    }

    /// Text on primary container.
    #[must_use]
    fn text_on_primary_container(
        self,
    ) -> crate::widget::InsertBundle<Self, (ThemedColor, TextColor)> {
        let color = ThemeTokens::default().on_primary_container;
        crate::widget::WidgetExt::insert(
            self,
            (ThemedColor::TextOnPrimaryContainer, TextColor(color)),
        )
    }

    /// Text on secondary.
    #[must_use]
    fn text_on_secondary(self) -> crate::widget::InsertBundle<Self, (ThemedColor, TextColor)> {
        let color = ThemeTokens::default().on_secondary;
        crate::widget::WidgetExt::insert(self, (ThemedColor::TextOnSecondary, TextColor(color)))
    }

    /// Text on tertiary.
    #[must_use]
    fn text_on_tertiary(self) -> crate::widget::InsertBundle<Self, (ThemedColor, TextColor)> {
        let color = ThemeTokens::default().on_tertiary;
        crate::widget::WidgetExt::insert(self, (ThemedColor::TextOnTertiary, TextColor(color)))
    }

    /// Text on error.
    #[must_use]
    fn text_on_error(self) -> crate::widget::InsertBundle<Self, (ThemedColor, TextColor)> {
        let color = ThemeTokens::default().on_error;
        crate::widget::WidgetExt::insert(self, (ThemedColor::TextOnError, TextColor(color)))
    }

    /// Border outline.
    #[must_use]
    fn border_outline(self) -> crate::widget::InsertBundle<Self, (ThemedColor, BorderColor)> {
        let color = ThemeTokens::default().outline;
        crate::widget::WidgetExt::insert(
            self,
            (ThemedColor::BorderOutline, BorderColor::all(color)),
        )
    }

    /// Border outline variant.
    #[must_use]
    fn border_outline_variant(
        self,
    ) -> crate::widget::InsertBundle<Self, (ThemedColor, BorderColor)> {
        let color = ThemeTokens::default().outline_variant;
        crate::widget::WidgetExt::insert(
            self,
            (ThemedColor::BorderOutlineVariant, BorderColor::all(color)),
        )
    }

    /// Border focus.
    #[must_use]
    fn border_focus(self) -> crate::widget::InsertBundle<Self, (ThemedColor, BorderColor)> {
        let color = ThemeTokens::default().focus_ring;
        crate::widget::WidgetExt::insert(
            self,
            (ThemedColor::BorderFocusRing, BorderColor::all(color)),
        )
    }
}

impl<W: crate::widget::Widget> ThemeExt for W {}
