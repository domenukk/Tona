use bevy::prelude::*;

/// Context for the menu (`Global` module picker or targeted item menu).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum MenuContext {
    /// Global context (right-click on empty canvas or `+ Module`).
    #[default]
    Global,
    /// Searchable module picker replacing currently selected node(s) in place.
    ReplaceSelected {
        /// Number of currently selected nodes that will be replaced.
        count: usize,
    },
    /// Node-specific context.
    Node {
        /// The ID of the node.
        node_id: crate::audio::graph::NodeId,
        /// The `Entity` of the node.
        entity: Entity,
        /// Name of the module.
        name: String,
        /// Description of the module.
        description: String,
    },
    /// Parameter-specific context.
    Parameter {
        /// The ID of the node.
        node_id: crate::audio::graph::NodeId,
        /// The `Entity` of the node.
        entity: Entity,
        /// The parameter name.
        param_name: String,
        /// The parameter label.
        label: String,
    },
    /// Wire-specific context.
    Wire { entity: Entity },
    /// Port-specific context.
    Port {
        node_id: crate::audio::graph::NodeId,
        pin: String,
        entity: Entity,
    },
}

/// Category filter chips inside the searchable `Add Module` / `Replace Module` modal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ModuleCategoryFilter {
    #[default]
    All,
    Synth,
    Drums,
    Filter,
    Fx,
    Mod,
    Seq,
    Utility,
}

impl ModuleCategoryFilter {
    /// Ordered filter chip sequence rendered in the module picker modal.
    pub const ALL: [Self; 8] = [
        Self::All,
        Self::Synth,
        Self::Drums,
        Self::Filter,
        Self::Fx,
        Self::Mod,
        Self::Seq,
        Self::Utility,
    ];

    /// Short human-readable chip label.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Synth => "Synth",
            Self::Drums => "Drums",
            Self::Filter => "Filter",
            Self::Fx => "FX",
            Self::Mod => "Mod",
            Self::Seq => "Seq",
            Self::Utility => "Utility",
        }
    }

    /// Classifies a canonical module name into a primary picker category aligned with card accents.
    #[must_use]
    pub fn classify(title: &str) -> Self {
        use crate::ui::widgets::node::has_word;
        let lower = title.to_ascii_lowercase();
        if lower.contains("drum")
            || lower.contains("kick")
            || lower.contains("snare")
            || lower.contains("hihat")
            || has_word(title, "hat")
            || (has_word(title, "clap") && !lower.contains("host"))
            || lower.contains("perc")
            || lower.contains("cymbal")
            || lower.contains("tom")
        {
            Self::Drums
        } else if lower.contains("clap host")
            || lower.contains("claphost")
            || lower.contains("voice combiner")
            || lower.contains("voicecombiner")
            || lower.contains("metering")
        {
            Self::Utility
        } else if lower.contains("ring modulator")
            || lower.contains("ringmod")
            || lower.contains("gate")
        {
            Self::Fx
        } else if lower.contains("osc")
            || lower.contains("wavetable")
            || lower.contains("synth")
            || has_word(title, "fm")
            || lower.contains("additive")
            || lower.contains("modal")
            || lower.contains("karplus")
            || lower.contains("sampler")
            || lower.contains("supersaw")
            || lower.contains("noise")
            || lower.contains("granul")
            || lower.contains("howler")
            || lower.contains("subharmonic")
            || lower.contains("phase dist")
            || lower.contains("looper")
            || lower.contains("tona")
            || lower.contains("tonalang")
        {
            Self::Synth
        } else if lower.contains("filter")
            || lower.contains("biquad")
            || lower.contains("ladder")
            || lower.contains("svf")
            || has_word(title, "comb")
            || lower.contains("formant")
            || has_word(title, "eq")
            || lower.contains("equalizer")
            || lower.contains("tilt")
            || lower.contains("nitro")
            || lower.contains("demask")
            || lower.contains("de-esser")
            || lower.contains("deesser")
        {
            Self::Filter
        } else if lower.contains("env")
            || lower.contains("adsr")
            || lower.contains("seq")
            || has_word(title, "arp")
            || lower.contains("arpegg")
            || lower.contains("chord")
            || lower.contains("euclid")
            || lower.contains("markov")
            || lower.contains("turing")
            || lower.contains("midi")
            || lower.contains("note")
            || lower.contains("clock")
            || lower.contains("quant")
            || lower.contains("key")
        {
            Self::Seq
        } else if lower.contains("lfo")
            || lower.contains("random")
            || lower.contains("slew")
            || lower.contains("macro")
            || has_word(title, "mod")
            || lower.contains("modulat")
        {
            Self::Mod
        } else if lower.contains("reverb")
            || lower.contains("delay")
            || lower.contains("chorus")
            || lower.contains("phaser")
            || lower.contains("flanger")
            || lower.contains("distort")
            || lower.contains("overdrive")
            || lower.contains("crush")
            || lower.contains("fold")
            || lower.contains("comp")
            || lower.contains("limit")
            || lower.contains("tape")
            || lower.contains("spring")
            || lower.contains("shifter")
            || lower.contains("fx")
            || lower.contains("effect")
            || lower.contains("punch")
            || lower.contains("saturat")
            || lower.contains("exciter")
            || lower.contains("shimmer")
            || lower.contains("neural")
            || lower.contains("lofi")
            || lower.contains("lo-fi")
            || lower.contains("codec")
            || lower.contains("maximizer")
            || lower.contains("normalizer")
            || lower.contains("finalizer")
            || lower.contains("vocoder")
            || lower.contains("resonator")
            || lower.contains("transient")
            || lower.contains("stretch")
            || lower.contains("warp")
            || lower.contains("convol")
        {
            Self::Fx
        } else {
            Self::Utility
        }
    }

    /// Returns `true` when `title` belongs to this category filter.
    #[must_use]
    pub fn matches(self, title: &str) -> bool {
        self == Self::All || Self::classify(title) == self
    }
}

/// State controlling context menu visibility, coordinates, and search input.
#[derive(Resource, Default, Debug)]
pub struct ContextMenuState {
    /// Whether the menu is currently open.
    pub is_open: bool,
    /// Logical window position of the menu trigger.
    pub position: Vec2,
    /// Graph world position where spawned modules will be placed.
    pub world_position: Vec2,
    /// Active menu context variant.
    pub context: MenuContext,
    /// Search query filtering modules in `MenuContext::Global`.
    pub search_query: String,
    /// Active category chip filter in `MenuContext::Global` / `ReplaceSelected`.
    pub category_filter: ModuleCategoryFilter,
    /// Zero-based index of the keyboard-highlighted card within visible grid order.
    pub selected_index: usize,
    /// Set when `Enter` is pressed to spawn the highlighted filtered module match.
    pub submit_first_match: bool,
    /// When `true`, expands the global module picker to full-window large-card mode.
    pub expanded_size: bool,
}

/// Marker component for the context menu root entity.
#[derive(Component, Debug)]
pub struct ContextMenu;

/// Marker for the full-screen backdrop intercepting outside clicks.
#[derive(Component, Debug)]
pub struct ContextMenuBackdrop;

/// Marker for the inner dialog container inside the context menu backdrop.
#[derive(Component, Debug)]
pub struct ContextMenuDialog;

/// Action executed when a menu item button is activated.
#[derive(Component, Debug, Clone)]
pub enum ContextMenuAction {
    /// Spawn a new node by canonical module name.
    SpawnNode(String),
    /// Replace all currently selected nodes with the chosen canonical module name.
    ReplaceSelected(String),
    /// Switch active category chip in the searchable module picker (keeps menu open).
    SetCategoryFilter(ModuleCategoryFilter),
    /// Clear the module picker search query (keeps menu open).
    ClearSearch,
    /// Select a single node and open the `ReplaceSelected` module picker for it.
    OpenReplaceForNode(Entity),
    /// Duplicate a single node with its parameters offset beside the original.
    DuplicateNode(crate::audio::graph::NodeId),
    /// Toggle real DSP bypass on a single node (undoable).
    ToggleBypassNode(crate::audio::graph::NodeId, Entity),
    /// Toggle collapsed/expanded body state on a single node.
    ToggleCollapseNode(crate::audio::graph::NodeId, Entity),
    /// Open the full scrollable `DocumentationModal` for this module.
    OpenModuleDocs { title: String, markdown: String },
    /// Delete a specific node.
    DeleteNode(crate::audio::graph::NodeId, Entity),
    /// Delete a wire.
    DeleteWire(Entity),
    /// Disconnect all wires from a port.
    DisconnectPort(crate::audio::graph::NodeId, String),
    /// Trigger MIDI learn for a specific parameter.
    MidiLearn(crate::audio::graph::NodeId, String),
    /// Toggle between standard and expanded large-card modal dimensions.
    ToggleModalExpand,
    /// Close the open context menu without side effects.
    CloseMenu,
}

/// Component identifying a clickable action item inside the context menu.
#[derive(Component, Debug)]
pub struct ContextMenuItem(pub ContextMenuAction);
