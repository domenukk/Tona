//! Workspace theme tokens, optional Light/Dark mode (`WorkspaceThemeMode`), and live surface sync.

mod apply;

pub use apply::{
    FixedLightSurfaceInk, FixedThemeSurface, ThemeRemappedBg, ThemeRemappedBorder,
    ThemeRemappedIconColor, ThemeRemappedInk, apply_workspace_theme_system, remap_border_color,
    remap_ink_color, remap_surface_bg, sync_html_theme_background, sync_vut_themed_surfaces,
};
use bevy::prelude::*;
use serde::{Deserialize, Serialize};

/// `LocalStorage` key persisting the user's selected [`WorkspaceThemeMode`] on `wasm32`.
pub const WEB_THEME_STORAGE_KEY: &str = "tonarack_theme";
const THEME_STORAGE_LIGHT: &str = "light";
const THEME_STORAGE_DARK: &str = "dark";

/// Selectable anodized industrial finish for the modular synth workspace.
#[derive(
    Resource, Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, Reflect,
)]
#[reflect(Resource)]
pub enum WorkspaceThemeMode {
    /// Natural bead-blasted silver-aluminum finish.
    Light,
    /// Matte black-anodized obsidian field finish (default).
    #[default]
    Dark,
}

impl WorkspaceThemeMode {
    /// Resolves an optional resource reference to an explicit mode (defaulting to [`Self::Dark`]).
    #[must_use]
    pub const fn resolve(opt: Option<&Self>) -> Self {
        match opt {
            Some(mode) => *mode,
            None => Self::Dark,
        }
    }

    /// Returns the opposite theme mode.
    #[must_use]
    pub const fn toggled(self) -> Self {
        match self {
            Self::Light => Self::Dark,
            Self::Dark => Self::Light,
        }
    }

    /// Returns `true` when [`Self::Dark`] is active.
    #[must_use]
    pub const fn is_dark(self) -> bool {
        matches!(self, Self::Dark)
    }

    /// Returns the full strongly-typed [`ThemePalette`] for this mode.
    #[must_use]
    pub const fn palette(self) -> ThemePalette {
        match self {
            Self::Light => ThemePalette::LIGHT,
            Self::Dark => ThemePalette::DARK,
        }
    }

    /// Canonical persistence token (`"light"` or `"dark"`).
    #[must_use]
    pub const fn as_storage_str(self) -> &'static str {
        match self {
            Self::Light => THEME_STORAGE_LIGHT,
            Self::Dark => THEME_STORAGE_DARK,
        }
    }

    /// Parses a persisted storage token into [`WorkspaceThemeMode`].
    #[must_use]
    pub fn from_storage_str(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            THEME_STORAGE_LIGHT => Some(Self::Light),
            THEME_STORAGE_DARK => Some(Self::Dark),
            _ => None,
        }
    }

    /// Parses an optional `?theme=dark|light` override from a URL query string.
    #[must_use]
    pub fn from_query_str(raw_search: &str) -> Option<Self> {
        let prefix = format!(
            "{}=",
            tona_studio_protocol::tonarack_patch::TONARACK_EMBED_THEME_QUERY_PARAM
        );
        for part in raw_search.trim().trim_start_matches('?').split('&') {
            if let Some(raw_val) = part.trim().strip_prefix(&prefix)
                && let Some(mode) = Self::from_storage_str(raw_val)
            {
                return Some(mode);
            }
        }
        None
    }

    /// Loads the persisted mode on `wasm32` (checking `?theme=` first, defaulting to [`Self::Dark`]).
    #[cfg(target_arch = "wasm32")]
    #[must_use]
    pub fn load_persisted() -> Self {
        if let Some(window) = web_sys::window() {
            match window.location().search() {
                Ok(search) => {
                    if let Some(mode) = Self::from_query_str(&search) {
                        return mode;
                    }
                }
                Err(err) => debug!("Theme query search read skipped: {err:?}"),
            }
            match window.local_storage() {
                Ok(Some(storage)) => match storage.get_item(WEB_THEME_STORAGE_KEY) {
                    Ok(Some(val)) => {
                        if let Some(mode) = Self::from_storage_str(&val) {
                            return mode;
                        }
                    }
                    Ok(None) => {}
                    Err(err) => debug!("Theme localStorage read skipped: {err:?}"),
                },
                Ok(None) => {}
                Err(err) => debug!("Theme localStorage unavailable: {err:?}"),
            }
        }
        Self::Dark
    }

    /// Returns the default workspace mode ([`Self::Dark`]) on native desktop.
    #[cfg(not(target_arch = "wasm32"))]
    #[must_use]
    pub const fn load_persisted() -> Self {
        Self::Dark
    }

    /// Persists the current mode and updates the host HTML document background on `wasm32`.
    #[cfg(target_arch = "wasm32")]
    pub fn persist(self) {
        if let Some(window) = web_sys::window() {
            match window.local_storage() {
                Ok(Some(storage)) => {
                    if let Err(err) = storage.set_item(WEB_THEME_STORAGE_KEY, self.as_storage_str())
                    {
                        warn!("Failed to persist workspace theme: {err:?}");
                    }
                }
                Ok(None) => {}
                Err(err) => debug!("Theme localStorage unavailable on save: {err:?}"),
            }
        }
        sync_html_theme_background(self);
    }

    /// No-op persistence hook on native desktop.
    #[cfg(not(target_arch = "wasm32"))]
    pub const fn persist(self) {}
}

/// Complete strongly-typed surface, keycap, ink, and OLED color palette for a [`WorkspaceThemeMode`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ThemePalette {
    pub workbench_mat: Color,
    pub workbench_dot: Color,
    pub chassis_surface: Color,
    pub chassis_header: Color,
    pub chassis_keycap: Color,
    pub chassis_keycap_hover: Color,
    pub chassis_keycap_active: Color,
    pub chassis_keycap_active_text: Color,
    pub chassis_border: Color,
    pub chassis_seam: Color,
    pub bypassed_surface: Color,
    pub bypassed_header: Color,
    pub bypassed_border: Color,
    pub bypassed_ink: Color,
    pub bypassed_bar: Color,
    pub selected_border: Color,
    pub ink_primary: Color,
    pub ink_secondary: Color,
    pub ink_muted: Color,
    pub inline_code_ink: Color,
    pub oled_bg: Color,
    pub oled_surface: Color,
    pub oled_border: Color,
    pub top_bar_bg: Color,
    pub top_bar_btn_idle: Color,
    pub top_bar_btn_hover: Color,
    pub top_bar_btn_pressed: Color,
    pub top_bar_active_bg: Color,
    pub search_well_bg: Color,
    pub card_surface_bg: Color,
    pub card_hover_bg: Color,
    pub minimap_bg: Color,
    pub minimap_node: Color,
    pub minimap_node_selected: Color,
    pub minimap_vp_border: Color,
    pub minimap_vp_bg: Color,
    pub modal_backdrop: Color,
    pub group_frame_bg: Color,
    pub group_frame_border: Color,
    pub group_header_bg: Color,
    pub shader_dark_mix: f32,
}

impl ThemePalette {
    /// Natural silver-anodized aluminum workspace palette.
    pub const LIGHT: Self = Self {
        workbench_mat: Theme::WORKBENCH_MAT,
        workbench_dot: Theme::WORKBENCH_DOT,
        chassis_surface: Theme::CHASSIS_ALUMINUM,
        chassis_header: Theme::CHASSIS_HEADER,
        chassis_keycap: Theme::CHASSIS_KEYCAP,
        chassis_keycap_hover: Theme::CHASSIS_KEYCAP_HOVER,
        chassis_keycap_active: Theme::CHASSIS_KEYCAP_ACTIVE,
        chassis_keycap_active_text: Color::WHITE,
        chassis_border: Theme::CHASSIS_BORDER,
        chassis_seam: Theme::CHASSIS_SEAM,
        bypassed_surface: Color::srgb(0.858, 0.860, 0.848),
        bypassed_header: Color::srgb(0.810, 0.812, 0.800),
        bypassed_border: Color::srgb(0.735, 0.740, 0.724),
        bypassed_ink: Color::srgb(0.470, 0.492, 0.535),
        bypassed_bar: Color::srgb(0.32, 0.35, 0.42),
        selected_border: Color::srgb(0.165, 0.192, 0.243),
        ink_primary: Theme::INK_PRIMARY,
        ink_secondary: Theme::INK_SECONDARY,
        ink_muted: Theme::INK_MUTED,
        inline_code_ink: Color::srgb(0.10, 0.30, 0.58),
        oled_bg: Theme::OLED_BG,
        oled_surface: Theme::OLED_SURFACE,
        oled_border: Theme::OLED_BORDER,
        top_bar_bg: Color::srgba(0.949, 0.949, 0.937, 0.96),
        top_bar_btn_idle: Color::srgb(0.878, 0.880, 0.865),
        top_bar_btn_hover: Color::srgb(0.820, 0.824, 0.808),
        top_bar_btn_pressed: Color::srgb(0.765, 0.770, 0.752),
        top_bar_active_bg: Color::srgba(0.76, 0.50, 0.14, 0.16),
        search_well_bg: Color::srgb(0.892, 0.895, 0.882),
        card_surface_bg: Color::srgb(0.902, 0.904, 0.890),
        card_hover_bg: Color::srgb(0.858, 0.862, 0.846),
        minimap_bg: Color::srgba(0.949, 0.949, 0.937, 0.90),
        minimap_node: Color::srgba(0.46, 0.50, 0.57, 0.58),
        minimap_node_selected: Color::srgba(0.14, 0.17, 0.23, 0.92),
        minimap_vp_border: Color::srgba(0.18, 0.21, 0.27, 0.62),
        minimap_vp_bg: Color::srgba(0.18, 0.21, 0.27, 0.045),
        modal_backdrop: Color::srgba(0.06, 0.07, 0.09, 0.28),
        group_frame_bg: Color::srgba(0.11, 0.14, 0.19, 0.065),
        group_frame_border: Color::srgba(0.24, 0.28, 0.35, 0.48),
        group_header_bg: Color::srgba(0.905, 0.908, 0.894, 0.96),
        shader_dark_mix: 0.0,
    };

    /// Matte warm charcoal-obsidian dark workspace palette with restrained phosphor amber accents.
    pub const DARK: Self = Self {
        workbench_mat: Color::srgb(0.071, 0.067, 0.063),
        workbench_dot: Color::srgb(0.145, 0.133, 0.118),
        chassis_surface: Color::srgb(0.106, 0.098, 0.090),
        chassis_header: Color::srgb(0.133, 0.122, 0.110),
        chassis_keycap: Color::srgb(0.161, 0.149, 0.133),
        chassis_keycap_hover: Color::srgb(0.208, 0.192, 0.169),
        chassis_keycap_active: Color::srgb(0.275, 0.231, 0.145),
        chassis_keycap_active_text: Color::srgb(1.000, 0.961, 0.839),
        chassis_border: Color::srgb(0.196, 0.180, 0.157),
        chassis_seam: Color::srgb(0.149, 0.137, 0.122),
        bypassed_surface: Color::srgb(0.080, 0.075, 0.070),
        bypassed_header: Color::srgb(0.092, 0.086, 0.080),
        bypassed_border: Color::srgb(0.145, 0.136, 0.125),
        bypassed_ink: Color::srgb(0.455, 0.432, 0.400),
        bypassed_bar: Color::srgb(0.240, 0.225, 0.205),
        selected_border: Color::srgb(0.961, 0.812, 0.345),
        ink_primary: Color::srgb(0.961, 0.945, 0.910),
        ink_secondary: Color::srgb(0.690, 0.659, 0.608),
        ink_muted: Color::srgb(0.616, 0.584, 0.537),
        inline_code_ink: Color::srgb(0.961, 0.812, 0.345),
        oled_bg: Color::srgb(0.027, 0.027, 0.027),
        oled_surface: Color::srgb(0.067, 0.063, 0.055),
        oled_border: Color::srgb(0.180, 0.165, 0.141),
        top_bar_bg: Color::srgba(0.106, 0.098, 0.090, 0.96),
        top_bar_btn_idle: Color::srgb(0.157, 0.145, 0.129),
        top_bar_btn_hover: Color::srgb(0.208, 0.192, 0.169),
        top_bar_btn_pressed: Color::srgb(0.263, 0.235, 0.188),
        top_bar_active_bg: Color::srgba(0.961, 0.812, 0.345, 0.24),
        search_well_bg: Color::srgb(0.047, 0.045, 0.041),
        card_surface_bg: Color::srgb(0.141, 0.131, 0.118),
        card_hover_bg: Color::srgb(0.188, 0.173, 0.153),
        minimap_bg: Color::srgba(0.106, 0.098, 0.090, 0.93),
        minimap_node: Color::srgba(0.58, 0.54, 0.47, 0.48),
        minimap_node_selected: Color::srgba(0.961, 0.812, 0.345, 0.92),
        minimap_vp_border: Color::srgba(0.961, 0.812, 0.345, 0.58),
        minimap_vp_bg: Color::srgba(0.961, 0.812, 0.345, 0.06),
        modal_backdrop: Color::srgba(0.02, 0.02, 0.02, 0.62),
        group_frame_bg: Color::srgba(0.96, 0.86, 0.64, 0.045),
        group_frame_border: Color::srgba(0.76, 0.65, 0.42, 0.44),
        group_header_bg: Color::srgba(0.141, 0.131, 0.118, 0.96),
        shader_dark_mix: 1.0,
    };
}

/// User-selectable cable visibility and patch-tracing mode (`C` shortcut or top-bar `Cables` button).
#[derive(
    Resource, Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, Reflect,
)]
#[reflect(Resource)]
pub enum CableViewMode {
    /// Calm background cables when idle; promotes to front and spotlights active connections.
    #[default]
    Smart,
    /// Always renders cables into exact source and destination jacks with interior readability fade.
    Front,
    /// Keeps cables tucked quietly behind cards, coming forward only while dragging a wire.
    Minimal,
}

impl CableViewMode {
    /// Resolves an optional resource reference to an explicit mode (defaulting to [`Self::Smart`]).
    #[must_use]
    pub const fn resolve(opt: Option<&Self>) -> Self {
        match opt {
            Some(mode) => *mode,
            None => Self::Smart,
        }
    }

    /// Cycles `Smart -> Front -> Minimal -> Smart`.
    #[must_use]
    pub const fn cycled(self) -> Self {
        match self {
            Self::Smart => Self::Front,
            Self::Front => Self::Minimal,
            Self::Minimal => Self::Smart,
        }
    }

    /// Short human-readable label for status/accessibility.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Smart => "Smart",
            Self::Front => "Front",
            Self::Minimal => "Minimal",
        }
    }
}

/// Active pointer/touch tool on the modular canvas (`B` shortcut or top-bar `Select` button).
#[derive(
    Resource, Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, Reflect,
)]
#[reflect(Resource)]
pub enum CanvasToolMode {
    /// Standard pan/zoom navigation (`Shift + Drag` still draws a selection marquee).
    #[default]
    Navigate,
    /// Marquee box-select tool: 1-finger touch drag or left-drag draws a selection rectangle.
    BoxSelect,
}

impl CanvasToolMode {
    /// Resolves an optional resource reference to an explicit mode (defaulting to [`Self::Navigate`]).
    #[must_use]
    pub const fn resolve(opt: Option<&Self>) -> Self {
        match opt {
            Some(mode) => *mode,
            None => Self::Navigate,
        }
    }

    /// Toggles between [`Self::Navigate`] and [`Self::BoxSelect`].
    #[must_use]
    pub const fn toggled(self) -> Self {
        match self {
            Self::Navigate => Self::BoxSelect,
            Self::BoxSelect => Self::Navigate,
        }
    }

    /// Returns `true` when marquee box-select mode is active.
    #[must_use]
    pub const fn is_box_select(self) -> bool {
        matches!(self, Self::BoxSelect)
    }
}

/// Plugin for UI Theme resources and reactive Light/Dark mode synchronization.
#[derive(Debug)]
pub struct ThemePlugin;

impl Plugin for ThemePlugin {
    fn build(&self, app: &mut App) {
        let initial_mode = WorkspaceThemeMode::load_persisted();
        sync_html_theme_background(initial_mode);
        app.insert_resource(initial_mode)
            .init_resource::<CableViewMode>()
            .init_resource::<CanvasToolMode>()
            .register_type::<WorkspaceThemeMode>()
            .register_type::<CableViewMode>()
            .register_type::<CanvasToolMode>()
            .add_systems(
                PostUpdate,
                (apply_workspace_theme_system, sync_vut_themed_surfaces).chain(),
            );
    }
}

/// Defines the baseline visual theme constants and font paths for the UI.
#[derive(Debug)]
pub struct Theme;

impl Theme {
    /// Translucent anodized aluminum background for the floating top HUD bar.
    pub const LIGHT_TOP_BAR_BG: Color = ThemePalette::LIGHT.top_bar_bg;
    /// Render layer dedicated to the workbench drafting-mat background quad.
    pub const WORKBENCH_RENDER_LAYER: usize = 3;

    /// Cool matte bead-blasted aluminum drafting mat (`#D7D8D5` — zero brown).
    pub const WORKBENCH_MAT: Color = Color::srgb(0.843, 0.847, 0.835);
    /// Precision technical drafting dot color (`#BBBDB9`).
    pub const WORKBENCH_DOT: Color = Color::srgb(0.733, 0.741, 0.725);

    /// Machined natural anodized light-aluminum module faceplate (`#F2F2EF`).
    pub const CHASSIS_ALUMINUM: Color = Color::srgb(0.949, 0.949, 0.937);
    /// Brushed light-aluminum module header strip (`#E5E5E1`).
    pub const CHASSIS_HEADER: Color = Color::srgb(0.898, 0.898, 0.882);
    /// Tactile polycarbonate/aluminum switch keycap (`#DCDCD8`).
    pub const CHASSIS_KEYCAP: Color = Color::srgb(0.863, 0.863, 0.847);
    /// Hovered tactile switch keycap (`#CECFCA`).
    pub const CHASSIS_KEYCAP_HOVER: Color = Color::srgb(0.808, 0.812, 0.792);
    /// Active/depressed matte-graphite switch keycap (`#1C1F26`).
    pub const CHASSIS_KEYCAP_ACTIVE: Color = Color::srgb(0.110, 0.122, 0.149);
    /// Precision CNC anodized aluminum border (`#B2B4AF`).
    pub const CHASSIS_BORDER: Color = Color::srgb(0.698, 0.706, 0.686);
    /// Subtle interior machined aluminum seam (`#CBCCC7`).
    pub const CHASSIS_SEAM: Color = Color::srgb(0.796, 0.800, 0.780);

    /// Crisp Swiss technical charcoal ink for text on aluminum surfaces (`#16191F`).
    pub const INK_PRIMARY: Color = Color::srgb(0.086, 0.098, 0.122);
    /// Machined technical slate ink for secondary labels on aluminum (`#4E5460`).
    pub const INK_SECONDARY: Color = Color::srgb(0.306, 0.329, 0.376);
    /// Muted coordinate/annotation ink on aluminum (`#737986`).
    pub const INK_MUTED: Color = Color::srgb(0.451, 0.475, 0.525);

    /// Deep recessed jet-black OLED display bay (`#0D0F14`).
    pub const OLED_BG: Color = Color::srgb(0.051, 0.059, 0.078);
    /// Elevated cell surface inside an OLED display bay (`#171B23`).
    pub const OLED_SURFACE: Color = Color::srgb(0.090, 0.106, 0.137);
    /// Machined recessed aluminum bezel framing an OLED display bay (`#AAACA6`).
    pub const OLED_BORDER: Color = Color::srgb(0.667, 0.675, 0.651);

    /// Recessed dark OLED / display surface token.
    pub const BACKGROUND_DARK: Color = Self::OLED_BG;
    /// Background color for module cards (anodized light aluminum).
    pub const BACKGROUND_NODE: Color = Self::CHASSIS_ALUMINUM;
    /// Background color for module headers (brushed aluminum).
    pub const HEADER_NODE: Color = Self::CHASSIS_HEADER;
    /// Border color for module cards.
    pub const BORDER_NODE: Color = Self::CHASSIS_BORDER;
    /// Border color for selected nodes (crisp anodized graphite focus ring).
    pub const BORDER_SELECTED: Color = ThemePalette::LIGHT.selected_border;
    /// Border color for panels.
    pub const PANEL_BORDER: Color = Self::CHASSIS_BORDER;
    /// Primary industrial accent color (International Signal Orange `#FF4F00`).
    pub const ACCENT_PRIMARY: Color = Color::srgb(1.0, 0.31, 0.0);
    /// Error/Destructive action color (Signal Crimson).
    pub const ACCENT_ERROR: Color = Color::srgb(0.88, 0.16, 0.16);
    /// Technical Signal Green (`#009E61`).
    pub const TE_GREEN: Color = Color::srgb(0.0, 0.62, 0.38);

    /// Record button active (signal crimson).
    pub const RECORD_ACTIVE: Color = Color::srgba(0.92, 0.14, 0.14, 1.0);
    /// Record button inactive.
    pub const RECORD_INACTIVE: Color = Color::srgba(0.82, 0.18, 0.18, 0.35);
    /// Metronome downbeat flash color.
    pub const METRONOME_DOWNBEAT: Color = Color::srgba(0.0, 0.72, 0.44, 1.0);
    /// Metronome regular beat flash color.
    pub const METRONOME_BEAT: Color = Color::srgba(1.0, 0.31, 0.0, 1.0);
    /// Cassette tape accent color.
    pub const CASSETTE_BG: Color = Color::srgb(1.0, 0.31, 0.0);

    /// Default color for utility patch cords (matte graphite).
    pub const WIRE_DEFAULT: Color = Color::srgb(0.24, 0.27, 0.32);
    /// Color for audio signal patch cords (Signal Vermilion `#EB381E`).
    pub const WIRE_AUDIO: Color = Color::srgb(0.92, 0.22, 0.12);
    /// Color for MIDI signal patch cords (Technical Emerald `#009E61`).
    pub const WIRE_MIDI: Color = Color::srgb(0.0, 0.62, 0.38);
    /// Color for CV/control signal patch cords (Cobalt Blue `#1A61F5`).
    pub const WIRE_CONTROL: Color = Color::srgb(0.10, 0.38, 0.96);
    /// Color for actively dragged patch cords (Signal Orange `#FF4F00`).
    pub const WIRE_DRAG: Color = Color::srgb(1.0, 0.31, 0.0);

    /// Bright audio wire color for active signal flow.
    pub const WIRE_AUDIO_HDR: Color = Color::srgb(1.0, 0.28, 0.14);
    /// Bright MIDI wire color for active signal flow.
    pub const WIRE_MIDI_HDR: Color = Color::srgb(0.05, 0.76, 0.48);
    /// Bright control wire color for active signal flow.
    pub const WIRE_CONTROL_HDR: Color = Color::srgb(0.20, 0.48, 1.0);

    /// Primary bright text color (for dark OLED bays & dark switch caps).
    pub const TEXT_PRIMARY: Color = Color::srgb(0.95, 0.96, 0.97);
    /// Secondary bright-slate text color (for dark OLED bays).
    pub const TEXT_SECONDARY: Color = Color::srgb(0.68, 0.71, 0.76);
    /// Header text color.
    pub const TEXT_HEADER: Color = Color::srgb(0.92, 0.93, 0.95);
    /// Dark technical ink color (for bright aluminum surfaces).
    pub const TEXT_DARK: Color = Self::INK_PRIMARY;

    /// Border color for highlighted elements.
    pub const BORDER_HIGHLIGHT: Color = Color::srgb(0.54, 0.56, 0.60);

    /// Color for audio ports (matches `WIRE_AUDIO`).
    pub const PORT_AUDIO: Color = Self::WIRE_AUDIO;
    /// Color for MIDI ports (matches `WIRE_MIDI`).
    pub const PORT_MIDI: Color = Self::WIRE_MIDI;
    /// Color for control ports (matches `WIRE_CONTROL`).
    pub const PORT_CONTROL: Color = Self::WIRE_CONTROL;

    /// Color for markdown headers (Level 1).
    pub const MARKDOWN_HEADER_1: Color = Color::WHITE;
    /// Color for markdown headers (Level 2).
    pub const MARKDOWN_HEADER_2: Color = Color::srgb(0.90, 0.91, 0.93);
    /// Color for markdown text.
    pub const MARKDOWN_TEXT: Color = Color::srgb(0.80, 0.82, 0.85);

    /// Returns the path to the main font.
    #[must_use]
    pub const fn font_main() -> &'static str {
        "fonts/FiraSans-Bold.ttf"
    }

    /// Returns the path to the monospace font.
    #[must_use]
    pub const fn font_mono() -> &'static str {
        "fonts/NotoSansMono-Regular.ttf"
    }

    /// Computes a HiDPI-scaled typography size from a base px specification and window scale factor.
    #[must_use]
    pub const fn scaled_font(base_px: f32, scale_factor: f32) -> f32 {
        let scaled = base_px * scale_factor;
        if scaled < 6.0 { 6.0 } else { scaled }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn luminance(c: Color) -> f32 {
        let srgba = c.to_srgba();
        0.299 * srgba.red + 0.587 * srgba.green + 0.114 * srgba.blue
    }

    #[test]
    fn test_wire_colors_are_distinct() {
        let wire_colors = [
            Theme::WIRE_DEFAULT,
            Theme::WIRE_AUDIO,
            Theme::WIRE_MIDI,
            Theme::WIRE_CONTROL,
            Theme::WIRE_DRAG,
        ];
        for (i, a) in wire_colors.iter().enumerate() {
            for (j, b) in wire_colors.iter().enumerate() {
                if i != j {
                    assert_ne!(a, b, "wire colors at index {i} and {j} should differ");
                }
            }
        }
    }

    #[test]
    fn test_port_colors_match_wire_signals() {
        assert_eq!(Theme::PORT_AUDIO, Theme::WIRE_AUDIO);
        assert_eq!(Theme::PORT_MIDI, Theme::WIRE_MIDI);
        assert_eq!(Theme::PORT_CONTROL, Theme::WIRE_CONTROL);
    }

    #[test]
    fn test_selected_border_contrasts_with_resting_node_border() {
        assert_ne!(Theme::BORDER_SELECTED, Theme::BORDER_NODE);
        assert!(
            (luminance(Theme::BORDER_NODE) - luminance(Theme::BORDER_SELECTED)).abs() > 0.35,
            "Selected card border must stand out cleanly from resting border without neon glare"
        );
        assert!(
            (luminance(ThemePalette::DARK.selected_border)
                - luminance(ThemePalette::DARK.chassis_border))
            .abs()
                > 0.35
        );
    }

    #[test]
    fn test_font_paths_are_valid() {
        let main = Theme::font_main();
        let mono = Theme::font_mono();
        assert_ne!(main, "");
        assert_ne!(mono, "");
        assert!(
            std::path::Path::new(main)
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("ttf"))
        );
        assert!(
            std::path::Path::new(mono)
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("ttf"))
        );
    }

    #[test]
    fn test_light_and_dark_palettes_have_strong_contrast_and_toggle_roundtrip() {
        assert_eq!(
            WorkspaceThemeMode::Light.toggled(),
            WorkspaceThemeMode::Dark
        );
        assert_eq!(
            WorkspaceThemeMode::Dark.toggled(),
            WorkspaceThemeMode::Light
        );
        assert_eq!(
            WorkspaceThemeMode::from_storage_str("dark"),
            Some(WorkspaceThemeMode::Dark)
        );
        assert_eq!(
            WorkspaceThemeMode::from_storage_str("light"),
            Some(WorkspaceThemeMode::Light)
        );
        assert_eq!(WorkspaceThemeMode::default(), WorkspaceThemeMode::Dark);
        assert_eq!(WorkspaceThemeMode::resolve(None), WorkspaceThemeMode::Dark);
        assert_eq!(
            WorkspaceThemeMode::from_query_str("?embed=1&theme=light"),
            Some(WorkspaceThemeMode::Light)
        );
        assert_eq!(
            WorkspaceThemeMode::from_query_str("?embed=1&theme=dark"),
            Some(WorkspaceThemeMode::Dark)
        );
        assert_eq!(WorkspaceThemeMode::from_query_str("?embed=1"), None);
        assert_eq!(WorkspaceThemeMode::from_storage_str("unknown"), None);

        let light = ThemePalette::LIGHT;
        let dark = ThemePalette::DARK;
        assert!(luminance(light.chassis_surface) > luminance(light.ink_primary) + 0.65);
        assert!(luminance(dark.ink_primary) > luminance(dark.chassis_surface) + 0.65);
        assert!(luminance(dark.ink_secondary) > luminance(dark.chassis_surface) + 0.35);
        assert!(luminance(dark.workbench_mat) < 0.12);
        assert!(luminance(light.workbench_mat) > 0.75);
    }

    #[test]
    fn test_text_colors_are_brighter_than_background() {
        assert!(luminance(Theme::TEXT_PRIMARY) > luminance(Theme::BACKGROUND_DARK));
        assert!(luminance(Theme::TEXT_SECONDARY) > luminance(Theme::BACKGROUND_DARK));
    }

    #[test]
    fn test_theme_plugin_debug() {
        assert!(format!("{ThemePlugin:?}").contains("ThemePlugin"));
    }

    #[test]
    fn test_markdown_header_hierarchy() {
        assert!(luminance(Theme::MARKDOWN_HEADER_1) >= luminance(Theme::MARKDOWN_HEADER_2));
        assert!(luminance(Theme::MARKDOWN_HEADER_2) >= luminance(Theme::MARKDOWN_TEXT));
    }

    #[test]
    fn test_hidpi_font_scaling() {
        assert_eq!(Theme::scaled_font(12.0, 1.0), 12.0);
        assert_eq!(Theme::scaled_font(12.0, 2.0), 24.0);
        assert!(Theme::scaled_font(4.0, 1.0) >= 6.0);
    }
}
