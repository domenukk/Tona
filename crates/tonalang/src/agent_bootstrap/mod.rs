//! Autonomous Agentic Music Bootstrapping & In-Flight Style Evolution Engine.

use alloc::{
    format,
    string::{String, ToString},
};
use core::fmt;

use serde::{Deserialize, Serialize};

use crate::workspace::TonaWorkspace;

/// Canonical music genre archetypes for automated scaffolding.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GenreArchetype {
    FrenchComplextro,
    CyberpunkMidtempo,
    NeoTranceEuphoria,
    AcidTechno,
    AfroCubanTech,
}

impl GenreArchetype {
    /// Default tempo in BPM for this archetype.
    #[must_use]
    pub const fn default_bpm(self) -> f64 {
        match self {
            Self::FrenchComplextro => 128.0,
            Self::CyberpunkMidtempo => 100.0,
            Self::NeoTranceEuphoria => 140.0,
            Self::AcidTechno => 135.0,
            Self::AfroCubanTech => 125.0,
        }
    }

    /// Default root musical key.
    #[must_use]
    pub const fn default_root_key(self) -> &'static str {
        match self {
            Self::FrenchComplextro => "F",
            Self::CyberpunkMidtempo => "D",
            Self::NeoTranceEuphoria => "A",
            Self::AcidTechno => "C",
            Self::AfroCubanTech => "G",
        }
    }

    /// Default musical scale.
    #[must_use]
    pub const fn default_scale(self) -> &'static str {
        match self {
            Self::FrenchComplextro | Self::CyberpunkMidtempo | Self::NeoTranceEuphoria => "minor",
            Self::AcidTechno => "phrygian",
            Self::AfroCubanTech => "dorian",
        }
    }

    /// Human-readable title label.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::FrenchComplextro => "French Complextro / Electro Swing",
            Self::CyberpunkMidtempo => "Cyberpunk Industrial Midtempo",
            Self::NeoTranceEuphoria => "Neo-Trance 140 Euphoria",
            Self::AcidTechno => "Peak-Time Acid Techno",
            Self::AfroCubanTech => "Afro-Cuban Latin Tech House",
        }
    }
}

impl fmt::Display for GenreArchetype {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.label())
    }
}

/// Configuration parameters for agentic project bootstrapping.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BootstrapConfig {
    pub genre: GenreArchetype,
    pub title: String,
    pub bpm: Option<f64>,
    pub root_key: Option<String>,
    pub scale: Option<String>,
}

/// Real-time style mutation parameters.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct StyleMutation {
    pub humanize_pct: f32,         // 0.0 .. 1.0
    pub harmonic_tension_pct: f32, // 0.0 .. 1.0
    pub strum_ms: f32,             // 0.0 .. 45.0 ms
    pub euclidean_density: u32,    // 1 .. 16
    pub syncopation_pct: f32,      // 0.0 .. 1.0
}

impl Default for StyleMutation {
    fn default() -> Self {
        Self {
            humanize_pct: 0.20,
            harmonic_tension_pct: 0.15,
            strum_ms: 12.0,
            euclidean_density: 8,
            syncopation_pct: 0.35,
        }
    }
}

/// Autonomous agent bootstrapper for AAA music scaffolding and AST mutations.
#[derive(Debug, Default, Clone, Copy)]
pub struct AgentBootstrapper;

impl AgentBootstrapper {
    #[must_use]
    pub const fn new() -> Self {
        Self
    }

    /// Bootstraps a multi-file [`TonaWorkspace`] for `genre` using calibrated `stdlib` presets
    /// and verifies it passes the studio-grade [`crate::analysis::AudioAnalyzer`] gate (`Track AB.1`).
    ///
    /// # Errors
    /// Returns an error if the workspace fails to compile or fails the [`crate::analysis::AudioAnalyzer`] gate.
    pub fn bootstrap_workspace(
        genre: GenreArchetype,
        title: &str,
        bpm: Option<f64>,
    ) -> Result<TonaWorkspace, String> {
        let config = BootstrapConfig {
            genre,
            title: String::from(title),
            bpm,
            root_key: None,
            scale: None,
        };
        Self::new().bootstrap_project(&config)
    }

    /// Bootstraps a full multi-track project workspace from a blueprint configuration.
    ///
    /// # Errors
    ///
    /// Returns the compiler diagnostics if the scaffolded workspace fails to compile.
    pub fn bootstrap_project(&self, config: &BootstrapConfig) -> Result<TonaWorkspace, String> {
        let bpm = config.bpm.unwrap_or_else(|| config.genre.default_bpm());
        let root_key = config
            .root_key
            .as_deref()
            .unwrap_or_else(|| config.genre.default_root_key());
        let scale = config
            .scale
            .as_deref()
            .unwrap_or_else(|| config.genre.default_scale());

        let mut workspace = TonaWorkspace::new_starter(&config.title, bpm);
        workspace.manifest.metadata.root_key = root_key.to_string();
        workspace.manifest.metadata.scale = scale.to_string();

        match config.genre {
            GenreArchetype::FrenchComplextro => {
                Self::scaffold_french_complextro(&mut workspace, bpm, root_key, scale);
            }
            GenreArchetype::CyberpunkMidtempo => {
                Self::scaffold_cyberpunk_midtempo(&mut workspace, bpm, root_key, scale);
            }
            GenreArchetype::NeoTranceEuphoria => {
                Self::scaffold_neo_trance(&mut workspace, bpm, root_key, scale);
            }
            GenreArchetype::AcidTechno => {
                Self::scaffold_acid_techno(&mut workspace, bpm, root_key, scale);
            }
            GenreArchetype::AfroCubanTech => {
                Self::scaffold_afro_cuban_tech(&mut workspace, bpm, root_key, scale);
            }
        }

        // Validate complete workspace compiles
        let compile_res = workspace.compile_full_workspace();
        let has_errors = compile_res
            .diagnostics
            .iter()
            .any(|d| d.severity.as_str() == "error");

        let Some(graph) = compile_res.graph else {
            return Err(format!(
                "Bootstrapped workspace failed compilation: {:?}",
                compile_res.diagnostics
            ));
        };
        if has_errors {
            return Err(format!(
                "Bootstrapped workspace produced compilation errors: {:?}",
                compile_res.diagnostics
            ));
        }

        // Render 4 beats via AudioRuntime and verify acoustic hygiene via AudioAnalyzer
        let sample_rate = 44_100.0_f32;
        let frames_for_4_beats =
            ((4.0 * 60.0 / bpm.max(20.0)) * f64::from(sample_rate)).round() as usize;
        let (left, right) = {
            let mut rt = crate::runtime::AudioRuntime::new(sample_rate);
            rt.enable_spectrum = false;
            rt.load_graph(graph, false);
            rt.play();
            rt.process_block(frames_for_4_beats.max(256))
        };
        let report =
            crate::analysis::AudioAnalyzer::analyze_samples(&left, &right, sample_rate, bpm);
        let rms_l_lin = (left
            .iter()
            .map(|&s| f64::from(s) * f64::from(s))
            .sum::<f64>()
            / (left.len().max(1) as f64))
            .sqrt() as f32;
        let rms_r_lin = (right
            .iter()
            .map(|&s| f64::from(s) * f64::from(s))
            .sum::<f64>()
            / (right.len().max(1) as f64))
            .sqrt() as f32;
        let max_peak_lin = left
            .iter()
            .chain(right.iter())
            .map(|s| s.abs())
            .fold(0.0_f32, f32::max);
        if report.nan_inf_count > 0
            || !rms_l_lin.is_finite()
            || !rms_r_lin.is_finite()
            || rms_l_lin.max(rms_r_lin) <= 1e-3
            || max_peak_lin > 1.001
            || report.phase_correlation < 0.20
        {
            return Err(format!(
                "Bootstrapped workspace failed AudioAnalyzer verification (rms_l={rms_l_lin:.5}, rms_r={rms_r_lin:.5}, max_peak={max_peak_lin:.4}, phase_corr={:.3}, nan_inf={})",
                report.phase_correlation, report.nan_inf_count
            ));
        }

        Ok(workspace)
    }

    fn format_bpm(bpm: f64) -> String {
        if (bpm - bpm.round()).abs() < 1e-3 {
            format!("{}", bpm.round() as u32)
        } else {
            format!("{bpm:.2}")
        }
    }

    fn canonical_root_note(root: &str) -> String {
        let trimmed = root.trim();
        if trimmed.chars().any(|c| c.is_ascii_digit()) {
            String::from(trimmed)
        } else {
            format!("{trimmed}2")
        }
    }

    fn scaffold_french_complextro(ws: &mut TonaWorkspace, bpm: f64, root: &str, scale: &str) {
        let bpm_fmt = Self::format_bpm(bpm);
        let root_note = Self::canonical_root_note(root);
        ws.manifest.metadata.root_key.clone_from(&root_note);
        ws.master_source = format!(
            r#"// French Complextro — {bpm_fmt} BPM

use "tracks/kick.tona"
use "tracks/snare.tona"
use "tracks/hats.tona"
use "tracks/sub.tona"
use "tracks/growl.tona"
use "tracks/lead.tona"

bpm: {bpm_fmt}
root: {root_note}
scale: #{scale}

drums = Bus(kick, snare, hats).compress(thresh: -16db, ratio: 3.5, attack: 20ms, release: 110ms)
space = Bus().reverb(room: 0.75, damp: 0.35, mix: 1)

kick.duck(sub, growl, amount: 0.65, release: 90ms)

mix {{
    drums  -1.5db
    space  -8db
}}

#main 4bars {{ }}

song {{
    #main
}}
"#
        );

        ws.upsert_track_with_path(
            "kick",
            "Kick",
            "#00E5FF",
            "tracks/kick.tona",
            r#"// Punchy Electro Kick
kick = Drum(#kick, punch: 0.85, decay: 220ms).saturate(0.18)

mix {
    kick  -1db
}

#main {
    kick.four()
}
"#,
        );

        ws.upsert_track_with_path(
            "snare",
            "Snare",
            "#26C6DA",
            "tracks/snare.tona",
            r#"// Crisp Backbeat Snare
snare = Drum(#snare, snap: 0.75, decay: 200ms).reverb(0.15)

mix {
    snare  -2.5db
}

#main {
    snare.backbeat()
}
"#,
        );

        ws.upsert_track_with_path(
            "hats",
            "Swing Hats",
            "#80DEEA",
            "tracks/hats.tona",
            r#"// Offbeat Hi-Hats
hats = Drum(#hat_closed, decay: 50ms)

mix {
    hats  -6db  pan: 0.12
}

#main {
    hats.offbeat()
}
"#,
        );

        ws.upsert_track_with_path(
            "sub",
            "Sub Bass",
            "#7C4DFF",
            "tracks/sub.tona",
            r#"// Focused Sub Bass
sub = SubBass { cutoff: 260hz }

mix {
    sub  -4db
}

#main {
    sub [F1:1bar  Db1:1bar  Ab1:1bar  Eb1:1bar]
}
"#,
        );

        ws.upsert_track_with_path(
            "growl",
            "Complextro Growl",
            "#FF007F",
            "tracks/growl.tona",
            r#"// Resonant Complextro Growl
growl = GritLead { cutoff: 1.6khz, res: 0.42 }

mix {
    growl  -5.5db
}

#main {
    growl [F2:8 _:2 F2:4 _:2  | Db2:8 _:2 Db2:4 _:2  | Ab2:8 _:2 Ab2:4 _:2  | Eb2:8 _:2 Eb2:4 _:2]
}
"#,
        );

        ws.upsert_track_with_path(
            "lead",
            "Anthem Lead",
            "#FFD600",
            "tracks/lead.tona",
            r#"// Supersaw Anthem Lead
lead = SupersawLead { unison: 0.45, cutoff: 2.4khz }

mix {
    lead  -7db  space: -12db
}

#main {
    lead [F4:1bar  Db4:1bar  Ab4:1bar  Eb4:1bar]
}
"#,
        );
    }

    fn scaffold_cyberpunk_midtempo(ws: &mut TonaWorkspace, bpm: f64, root: &str, scale: &str) {
        let bpm_fmt = Self::format_bpm(bpm);
        let root_note = Self::canonical_root_note(root);
        ws.manifest.metadata.root_key.clone_from(&root_note);
        ws.master_source = format!(
            r#"// Cyberpunk Industrial Midtempo — {bpm_fmt} BPM

use "tracks/kick.tona"
use "tracks/snare.tona"
use "tracks/reese.tona"
use "tracks/lead.tona"

bpm: {bpm_fmt}
root: {root_note}
scale: #{scale}

drums = Bus(kick, snare).compress(thresh: -14db, ratio: 4, attack: 15ms, release: 100ms)

kick.duck(reese, amount: 0.7, release: 100ms)

mix {{
    drums  -1db
}}

#main 4bars {{ }}

song {{
    #main
}}
"#
        );

        ws.upsert_track_with_path(
            "kick",
            "Industrial Kick",
            "#00F0FF",
            "tracks/kick.tona",
            r#"// Heavy 100 BPM Industrial Kick
kick = Drum(#kick, punch: 0.9, decay: 260ms).saturate(0.22)

mix {
    kick  -1db
}

#main {
    kick.four()
}
"#,
        );

        ws.upsert_track_with_path(
            "snare",
            "Industrial Snare",
            "#38BDF8",
            "tracks/snare.tona",
            r#"// Heavy Backbeat Snare
snare = Drum(#snare, snap: 0.85, decay: 240ms).reverb(0.18)

mix {
    snare  -2db
}

#main {
    snare.backbeat()
}
"#,
        );

        ws.upsert_track_with_path(
            "reese",
            "Distorted Reese",
            "#FF0055",
            "tracks/reese.tona",
            r#"// Heavy Detuned Reese Bass
reese = Reese { cutoff: 540hz, res: 0.38 }

mix {
    reese  -4db
}

#main {
    reese [D1:1bar  D1:1bar  C1:1bar  Bb0:1bar]
}
"#,
        );

        ws.upsert_track_with_path(
            "lead",
            "Cyber Acid Lead",
            "#7000FF",
            "tracks/lead.tona",
            r#"// Resonant Cyber Lead Hook
lead = AcidBass { cutoff: 1.4khz, res: 0.52 }

mix {
    lead  -5.5db
}

#main {
    lead [D3:1bar  D3:1bar  C3:1bar  Bb2:1bar]
}
"#,
        );
    }

    fn scaffold_neo_trance(ws: &mut TonaWorkspace, bpm: f64, root: &str, scale: &str) {
        let bpm_fmt = Self::format_bpm(bpm);
        let root_note = Self::canonical_root_note(root);
        ws.manifest.metadata.root_key.clone_from(&root_note);
        ws.master_source = format!(
            r#"// Neo-Trance Euphoria — {bpm_fmt} BPM

use "tracks/kick.tona"
use "tracks/hats.tona"
use "tracks/bass.tona"
use "tracks/supersaw.tona"

bpm: {bpm_fmt}
root: {root_note}
scale: #{scale}

drums = Bus(kick, hats).compress(thresh: -15db, ratio: 3, attack: 15ms, release: 90ms)
space = Bus().reverb(room: 0.85, damp: 0.35, mix: 1)

kick.duck(bass, supersaw, amount: 0.65, release: 80ms)

mix {{
    drums  -1.5db
    space  -7db
}}

#main 4bars {{ }}

song {{
    #main
}}
"#
        );

        ws.upsert_track_with_path(
            "kick",
            "Trance Kick",
            "#00E5FF",
            "tracks/kick.tona",
            r#"// 140 BPM Trance Kick
kick = Drum(#kick, punch: 0.9, decay: 240ms)

mix {
    kick  -1db
}

#main {
    kick.four()
}
"#,
        );

        ws.upsert_track_with_path(
            "hats",
            "Offbeat Hats",
            "#4DD0E1",
            "tracks/hats.tona",
            r#"// Crisp Offbeat Hats
hats = Drum(#hat_closed, decay: 45ms)

mix {
    hats  -6db  pan: 0.1
}

#main {
    hats.offbeat()
}
"#,
        );

        ws.upsert_track_with_path(
            "bass",
            "Rolling Bass",
            "#00E676",
            "tracks/bass.tona",
            r#"// 16th Rolling Offbeat Bass
bass = SequencerOstinatoBass { cutoff: 620hz }

mix {
    bass  -4.5db
}

#main {
    bass [_ A1@0.9 A1@0.85 A1@0.9  _ A1@0.9 A1@0.85 A1@0.9  _ A1@0.9 A1@0.85 A1@0.9  _ A1@0.9 A1@0.85 A1@0.9]
}
"#,
        );

        ws.upsert_track_with_path(
            "supersaw",
            "Euphoria Supersaw",
            "#D500F9",
            "tracks/supersaw.tona",
            r#"// Euphoria Supersaw Lead
supersaw = SupersawLead { unison: 0.45, cutoff: 2.5khz }

mix {
    supersaw  -7db  space: -10db
}

#main {
    supersaw [A4:1bar  A4:1bar  A4:1bar  A4:1bar]
}
"#,
        );
    }

    fn scaffold_acid_techno(ws: &mut TonaWorkspace, bpm: f64, root: &str, scale: &str) {
        let bpm_fmt = Self::format_bpm(bpm);
        let root_note = Self::canonical_root_note(root);
        ws.manifest.metadata.root_key.clone_from(&root_note);
        ws.master_source = format!(
            r#"// Peak-Time Acid Techno — {bpm_fmt} BPM

use "tracks/kick.tona"
use "tracks/ride.tona"
use "tracks/acid_bass.tona"

bpm: {bpm_fmt}
root: {root_note}
scale: #{scale}

drums = Bus(kick, ride).compress(thresh: -12db, ratio: 4, attack: 10ms, release: 80ms)

kick.duck(acid_bass, amount: 0.65, release: 85ms)

mix {{
    drums  -1db
}}

#main 2bars {{ }}

song {{
    #main
}}
"#
        );

        ws.upsert_track_with_path(
            "kick",
            "Club Kick",
            "#FF3D00",
            "tracks/kick.tona",
            r#"// Punchy Club Techno Kick
kick = Drum(#kick, punch: 0.92, decay: 280ms).saturate(0.2)

mix {
    kick  -1db
}

#main {
    kick.four()
}
"#,
        );

        ws.upsert_track_with_path(
            "ride",
            "Club Ride",
            "#FF6E40",
            "tracks/ride.tona",
            r#"// Offbeat Ride Cymbal
ride = Drum(#ride, decay: 420ms)

mix {
    ride  -6.5db  pan: 0.15
}

#main {
    ride.offbeat()
}
"#,
        );

        ws.upsert_track_with_path(
            "acid_bass",
            "Acid Bass",
            "#76FF03",
            "tracks/acid_bass.tona",
            r#"// Resonant Acid Squelch
acid_bass = AcidBass { cutoff: 920hz, res: 0.58 }
    .delay(time: 3/16, feedback: 0.35, mix: 0.22)

mix {
    acid_bass  -4.5db
}

#main {
    acid_bass [C2:4@0.9 C3:4@1 Db2:4@0.8 C2:4@0.85  | G2:8@0.95 Bb2:8@1]
}
"#,
        );
    }

    fn scaffold_afro_cuban_tech(ws: &mut TonaWorkspace, bpm: f64, root: &str, scale: &str) {
        let bpm_fmt = Self::format_bpm(bpm);
        let root_note = Self::canonical_root_note(root);
        ws.manifest.metadata.root_key.clone_from(&root_note);
        ws.master_source = format!(
            r#"// Afro-Cuban Tech House — {bpm_fmt} BPM

use "tracks/kick.tona"
use "tracks/perc.tona"
use "tracks/bass.tona"

bpm: {bpm_fmt}
root: {root_note}
scale: #{scale}

drums = Bus(kick, perc).tape(drive: 0.15)

kick.duck(bass, amount: 0.6, release: 85ms)

mix {{
    drums  -1db
}}

#main 2bars {{ }}

song {{
    #main
}}
"#
        );

        ws.upsert_track_with_path(
            "kick",
            "Groove Kick",
            "#FF9100",
            "tracks/kick.tona",
            r#"// Tight Tech House Kick
kick = Drum(#kick, punch: 0.86, decay: 230ms)

mix {
    kick  -1db
}

#main {
    kick.four()
}
"#,
        );

        ws.upsert_track_with_path(
            "perc",
            "Clave & Percussion",
            "#FFB74D",
            "tracks/perc.tona",
            r#"// Afro-Cuban Percussion Groove
perc = Drum(#conga, decay: 160ms)

mix {
    perc  -4.5db  pan: -0.15
}

#main {
    perc [x _ _ x  _ _ x _  _ _ x _  x _ _ _]
}
"#,
        );

        ws.upsert_track_with_path(
            "bass",
            "Rolling Sub",
            "#00B0FF",
            "tracks/bass.tona",
            r#"// Rolling Groove Sub
bass = SubBass { cutoff: 220hz }

mix {
    bass  -3.5db
}

#main {
    bass [G1:4@0.95 _:4 G1:4@0.8 F1:4@0.85  | _:8 Bb1:8@0.9]
}
"#,
        );
    }

    /// Mutates an in-flight track script with stylistic transformations using Direct-AST
    /// surgical lenses (`apply_value_scrub`, `set_drum_euclidean`, `update_piano_roll_step`, `Track AB.1`).
    ///
    /// # Errors
    fn apply_harmonic_tension_mutation(
        mut source: String,
        tension_delta: f64,
    ) -> Result<String, String> {
        let lens = crate::lens::extract_document_lens(&source);
        let mut target_vals: alloc::vec::Vec<_> = lens
            .in_code_values
            .into_iter()
            .filter(|v| {
                matches!(v.param_name.as_str(), "cutoff" | "res" | "drive")
                    && v.numeric_value.is_some()
            })
            .collect();
        target_vals.sort_by_key(|v| core::cmp::Reverse(v.span.start_byte));

        for val in target_vals {
            let current = val.numeric_value.unwrap_or(val.default_value);
            let new_val = match val.param_name.as_str() {
                "cutoff" => {
                    let boost = 1.0 + tension_delta * 0.8;
                    (current * boost).round().clamp(40.0, 18_000.0)
                }
                "res" => (current + tension_delta * 0.15).clamp(0.05, 0.95),
                "drive" => (current * (1.0 + tension_delta * 0.35)).clamp(0.05, 4.0),
                _ => current,
            };
            let edit = crate::lens::apply_value_scrub(
                &source,
                val.span.start_byte,
                val.span.end_byte,
                new_val,
                val.unit.as_deref(),
            )?;
            source = edit.new_source;
        }
        Ok(source)
    }

    fn apply_euclidean_rhythm_mutation(
        mut source: String,
        euclidean_density: u32,
    ) -> Result<String, String> {
        let lens = crate::lens::extract_document_lens(&source);
        for pat_idx in 0..lens.drum_patterns.len() {
            let cur_lens = crate::lens::extract_document_lens(&source);
            if let Some(pat) = cur_lens.drum_patterns.get(pat_idx) {
                let steps = pat.euclidean_steps.unwrap_or(16).max(1);
                let hits = (euclidean_density as usize).clamp(1, steps);
                let edit = crate::lens::set_drum_euclidean(&source, pat_idx, hits, steps)?;
                source = edit.new_source;
            }
        }
        Ok(source)
    }

    fn apply_melodic_humanize_mutation(
        mut source: String,
        mutation: &StyleMutation,
    ) -> Result<String, String> {
        let lens = crate::lens::extract_document_lens(&source);
        for (seq_idx, seq) in lens.melodic_sequences.iter().enumerate() {
            let seq_steps = &seq.steps;
            let step_len = seq_steps.len().max(1);
            let syncopation_shift = ((mutation.syncopation_pct.clamp(0.0, 1.0) * (step_len as f32))
                .round() as usize)
                % step_len;
            for (idx, step) in seq_steps.iter().enumerate() {
                if step.is_rest || step.is_tie || step.pitches.is_empty() {
                    continue;
                }
                let rotated = &seq_steps[(idx + syncopation_shift) % step_len];
                let source_step = if !rotated.is_rest && !rotated.pitches.is_empty() {
                    rotated
                } else {
                    step
                };
                let sign = if step.step_index % 2 == 0 {
                    1.0_f32
                } else {
                    -1.0_f32
                };
                let offbeat_accent = if step.step_index % 2 == 1 {
                    mutation.syncopation_pct.clamp(0.0, 1.0) * 0.12
                } else {
                    0.0
                };
                let delta = sign * mutation.humanize_pct.clamp(0.0, 1.0) * 0.20 + offbeat_accent;
                let raw_vel = (step.velocity + delta).clamp(0.15, 0.98);
                let new_vel = if (raw_vel - step.velocity).abs() < 0.03 {
                    (step.velocity - 0.08).clamp(0.15, 0.98)
                } else {
                    raw_vel
                };
                let note_names: alloc::vec::Vec<String> =
                    if let Some(ref sym) = source_step.chord_symbol {
                        alloc::vec![sym.clone()]
                    } else {
                        source_step
                            .pitches
                            .iter()
                            .map(|p| p.note_name.clone())
                            .collect()
                    };
                let edit = crate::lens::update_piano_roll_step(
                    &source,
                    seq_idx,
                    step.step_index,
                    note_names,
                    new_vel,
                    step.duration_steps,
                    step.probability,
                )?;
                source = edit.new_source;
            }
        }

        if !source.contains("// [Agent: Humanized") {
            source = format!(
                "// [Agent: Humanized ({:.0}%)] [Syncopation ({:.0}%)] [Strum ({:.1}ms)]\n{}",
                mutation.humanize_pct * 100.0,
                mutation.syncopation_pct * 100.0,
                mutation.strum_ms,
                source
            );
        }
        Ok(source)
    }

    /// Mutates an individual track source script along specified style dimensions (`humanize`,
    /// `harmonic_tension`, `strum`, `euclidean_density`, `syncopation`).
    ///
    /// # Errors
    ///
    /// Returns a description of the failure if the mutation cannot be applied to the source.
    pub fn mutate_track_style(
        &self,
        track_source: &str,
        mutation: &StyleMutation,
    ) -> Result<String, String> {
        let mut modified = String::from(track_source);

        let tension_delta = f64::from(mutation.harmonic_tension_pct - 0.5);
        if tension_delta.abs() > 1e-4 {
            modified = Self::apply_harmonic_tension_mutation(modified, tension_delta)?;
        }

        if mutation.euclidean_density > 0 {
            modified = Self::apply_euclidean_rhythm_mutation(modified, mutation.euclidean_density)?;
        }

        if mutation.humanize_pct > 0.0 || mutation.syncopation_pct > 0.0 {
            modified = Self::apply_melodic_humanize_mutation(modified, mutation)?;
        } else if mutation.strum_ms > 0.0 && !modified.contains("// [Agent: Strum") {
            modified = format!(
                "// [Agent: Strum ({:.1}ms)]\n{}",
                mutation.strum_ms, modified
            );
        }

        Ok(modified)
    }
}

// ─── M7.3 Multi-Turn Streaming `agy-bridge` Session (`AgentStreamEvent`) ────

#[cfg(feature = "server")]
mod agent_streaming;

#[cfg(feature = "server")]
pub use agent_streaming::{
    AgentStreamEvent, AgentStreamFrame, CoProducerChatClient, CoProducerModelTurn,
    CoProducerRoundRecord, CoProducerToolCall, CoProducerTurnRequest,
    DEFAULT_LIVE_STREAM_TIMEOUT_SECS, DEFAULT_MAX_AGENT_ROUNDS, StreamingCoProducerSession,
    StreamingTurnSummary, ToolCallTurnFeedback, run_live_agy_bridge_streaming_session,
    run_streaming_coproducer_session, stream_agy_bridge_response_handle,
};

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;

    /// Serializes heavy multi-archetype `AudioRuntime` bootstrap renders so concurrent unit test
    /// threads stay well within bounded cgroup memory limits (`< 2 GB` peak).
    static BOOTSTRAP_TEST_LOCK: Mutex<()> = Mutex::new(());

    #[test]
    fn test_agent_bootstrap_all_archetypes() {
        let _guard = BOOTSTRAP_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let bootstrapper = AgentBootstrapper::new();
        let archetypes = [
            GenreArchetype::FrenchComplextro,
            GenreArchetype::CyberpunkMidtempo,
            GenreArchetype::NeoTranceEuphoria,
            GenreArchetype::AcidTechno,
            GenreArchetype::AfroCubanTech,
        ];

        for genre in archetypes {
            let config = BootstrapConfig {
                genre,
                title: format!("Test {}", genre.label()),
                bpm: None,
                root_key: None,
                scale: None,
            };

            let res = bootstrapper.bootstrap_project(&config);
            assert!(
                res.is_ok(),
                "Failed to bootstrap {:?}: {:?}",
                genre,
                res.err()
            );

            let ws = res.expect("Bootstrapped workspace");
            assert!(!ws.track_sources.is_empty(), "Workspace should have tracks");
            assert!(ws.manifest.tracks.len() >= 2, "Manifest should list tracks");

            let compile_res = ws.compile_full_workspace();
            let has_errors = compile_res
                .diagnostics
                .iter()
                .any(|d| d.severity.as_str() == "error");
            assert!(
                !has_errors && compile_res.graph.is_some(),
                "Archetype {:?} should compile cleanly with 0 errors: {:?}",
                genre,
                compile_res.diagnostics
            );
            drop(compile_res);
            drop(ws);
        }
    }

    #[test]
    fn test_agent_mutation_track_style() {
        let bootstrapper = AgentBootstrapper::new();
        let mutation = StyleMutation {
            humanize_pct: 0.45,
            harmonic_tension_pct: 0.80,
            strum_ms: 18.0,
            euclidean_density: 12,
            syncopation_pct: 0.50,
        };

        // Test 1: 420hz cutoff + melodic sequence + drum pattern in canonical single-dialect syntax
        let src_420 = r#"bpm: 128
root: C2
scale: #minor

kick = Drum(#kick)
bass = Synth().lpf(cutoff: 420hz, res: 0.4, drive: 1.5, type: #ladder)

#main 1bar {
    kick.four()
    bass [C2:4 Eb2:4 G2:4 Bb2:4]
}
"#;
        let mutated_420 = bootstrapper
            .mutate_track_style(src_420, &mutation)
            .expect("Mutate 420hz script");
        assert!(mutated_420.contains("[Agent: Humanized (45%)]"));
        assert!(
            !mutated_420.contains("cutoff: 420hz"),
            "Expected cutoff: 420hz to be scrubbed via AST lens, got:\n{mutated_420}"
        );
        assert!(
            mutated_420.contains("[x(12, 16)]"),
            "Expected kick.four() to be mutated to Euclidean [x(12, 16)], got:\n{mutated_420}"
        );
        assert!(
            mutated_420.contains('@'),
            "Expected melodic sequence velocities to be humanized with @vel, got:\n{mutated_420}"
        );
        let compiled_420 = crate::compile(&mutated_420);
        assert!(
            compiled_420
                .diagnostics
                .iter()
                .all(|d| d.severity.as_str() != "error"),
            "Mutated 420hz script must compile with 0 errors, got:\n{mutated_420}\ndiagnostics: {:?}",
            compiled_420.diagnostics
        );

        // Test 2: 1250hz cutoff script in canonical single-dialect syntax
        let src_1250 = r#"bpm: 128
root: F3
scale: #minor

lead = Synth().lpf(cutoff: 1250hz, type: #ladder)

#main 1bar {
    lead [F4:4 Ab4:4 C5:4 Eb5:4]
}
"#;
        let mutated_1250 = bootstrapper
            .mutate_track_style(src_1250, &mutation)
            .expect("Mutate 1250hz script");
        assert!(
            !mutated_1250.contains("cutoff: 1250hz"),
            "Expected cutoff: 1250hz to be scrubbed via AST lens, got:\n{mutated_1250}"
        );
        assert!(mutated_1250.contains('@'));
        let compiled_1250 = crate::compile(&mutated_1250);
        assert!(
            compiled_1250
                .diagnostics
                .iter()
                .all(|d| d.severity.as_str() != "error"),
            "Mutated 1250hz script must compile with 0 errors, got:\n{mutated_1250}\ndiagnostics: {:?}",
            compiled_1250.diagnostics
        );
    }

    #[test]
    fn test_agent_bootstrap_multi_file_stdlib_workspace_passes_studio_grade_audio_gate() {
        let _guard = BOOTSTRAP_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let stdlib_entries = crate::stdlib::catalog();
        assert!(
            stdlib_entries.len() >= 40,
            "Expected >= 40 calibrated stdlib presets/kits in catalog, got {}",
            stdlib_entries.len()
        );

        let genres = [
            GenreArchetype::FrenchComplextro,
            GenreArchetype::CyberpunkMidtempo,
            GenreArchetype::NeoTranceEuphoria,
            GenreArchetype::AcidTechno,
        ];

        for genre in genres {
            let ws = AgentBootstrapper::bootstrap_workspace(
                genre,
                &format!("Studio Gate {}", genre.label()),
                None,
            )
            .expect("Bootstrap workspace");
            assert!(ws.manifest.tracks.len() >= 2);
            let compile_res = ws.compile_full_workspace();
            let has_errors = compile_res
                .diagnostics
                .iter()
                .any(|d| d.severity.as_str() == "error");
            assert!(!has_errors, "Diagnostics: {:?}", compile_res.diagnostics);
            let graph = compile_res.graph.expect("Compiled workspace graph");

            let sample_rate = 44_100.0_f32;
            let bpm = ws.manifest.metadata.bpm.max(20.0);
            let frames = ((4.0 * 60.0 / bpm) * f64::from(sample_rate)).round() as usize;
            let (left, right) = {
                let mut rt = crate::runtime::AudioRuntime::new(sample_rate);
                rt.enable_spectrum = false;
                rt.load_graph(graph, false);
                rt.play();
                let rendered = rt.process_block(frames);
                drop(rt);
                rendered
            };
            drop(ws);

            let report =
                crate::analysis::AudioAnalyzer::analyze_samples(&left, &right, sample_rate, bpm);
            let max_peak = left
                .iter()
                .chain(right.iter())
                .map(|s| s.abs())
                .fold(0.0_f32, f32::max);
            let rms_l = (left.iter().map(|s| s * s).sum::<f32>() / (left.len() as f32)).sqrt();
            assert_eq!(report.nan_inf_count, 0);
            assert!(rms_l > 1e-3, "Genre {genre:?} must render non-silent audio");
            assert!(
                max_peak <= 1.001,
                "Genre {genre:?} peak {max_peak} exceeded ceiling"
            );
            assert!(
                report.phase_correlation >= 0.25,
                "Genre {genre:?} phase correlation {} < 0.25",
                report.phase_correlation
            );
        }
    }
}
