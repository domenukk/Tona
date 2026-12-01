//! `docs/reference/undocumented_names.md`: triaged catalog of AST/evaluator symbols.

use std::fmt::{self, Write};

pub fn generate_undocumented_names_markdown() -> Result<String, fmt::Error> {
    let mut out = String::new();
    out.push_str("# Tona AST, Evaluator & Method Symbol Triage\n\n");
    out.push_str(
        "> **Normative Reference**: Evaluator and method symbol catalog under `crates/tonalang/src/evaluator/`\n\n",
    );
    out.push_str(
        "This catalog documents and categorizes every AST, evaluator, macro, transition, and routing symbol\n\
         that was previously absent from normative specification tables.\n\n",
    );

    for (cat_title, entries) in triage_categories_batch1()
        .iter()
        .chain(triage_categories_batch2().iter())
    {
        writeln!(out, "## {cat_title} ({})\n", entries.len())?;
        writeln!(
            out,
            "| Symbol(s) | Source File | Description / Specification Role |"
        )?;
        writeln!(out, "|:---|:---|:---|")?;
        for (symbol, file, desc) in *entries {
            writeln!(out, "| **`{symbol}`** | `{file}` | {desc} |")?;
        }
        writeln!(out)?;
    }

    Ok(out)
}

type TriageCategory = (
    &'static str,
    &'static [(&'static str, &'static str, &'static str)],
);

const fn triage_categories_batch1() -> &'static [TriageCategory] {
    &[
        (
            "Groove & Swing Timing Models",
            &[
                (
                    "swing54 / swing_54",
                    "events_scheduling.rs",
                    "Classic 54% sampler swing timing offset",
                ),
                (
                    "swing60 / swing_60",
                    "events_scheduling.rs",
                    "Classic 60% triplet-feel vintage sampler swing",
                ),
                (
                    "dilla_lazy / lazy",
                    "events_scheduling.rs",
                    "Behind-the-beat humanized micro-delay groove",
                ),
                (
                    "acid_push",
                    "events_scheduling.rs",
                    "Ahead-of-the-beat driving acid groove timing",
                ),
                (
                    "laidback_snare",
                    "events_scheduling.rs",
                    "Delayed backbeat snare micro-timing offset",
                ),
                (
                    "wonky / slacker / demarco",
                    "theory_melody.rs",
                    "Indie / lo-fi micro-timing groove templates",
                ),
            ],
        ),
        (
            "Pattern Algebra & Sequence Transforms",
            &[
                (
                    "rep / repeat / times",
                    "theory_melody.rs",
                    "Repeats an array sequence N times",
                ),
                (
                    "alternate",
                    "constants.rs",
                    "Alternates between pattern variations across bars",
                ),
                (
                    "jux",
                    "constants.rs",
                    "Juxtaposes pattern variation in stereo channels",
                ),
                (
                    "degrade / degrade_by",
                    "constants.rs",
                    "Applies probabilistic note dropping / degradation",
                ),
                (
                    "ri / retrograde_invert",
                    "constants.rs",
                    "Reverses and pitch-inverts a melodic sequence",
                ),
                (
                    "intervals",
                    "theory_melody.rs",
                    "Applies pitch interval transformations",
                ),
                (
                    "degree_pattern",
                    "methods/sequencing.rs",
                    "Generates melodic lines from scale degree sequences",
                ),
                (
                    "drone",
                    "methods/sequencing.rs",
                    "Sustains root or pedal tones across bars",
                ),
                (
                    "offbeat / offbeats",
                    "methods/sequencing.rs",
                    "Generates syncopated upbeat patterns",
                ),
                (
                    "phrase",
                    "constants.rs",
                    "Expressive melodic phrase playback",
                ),
                (
                    "prenote",
                    "methods/sequencing.rs",
                    "Leading grace note / prenote articulation",
                ),
                (
                    "snare_roll",
                    "methods/sequencing.rs",
                    "Ratchet accelerated snare drum roll",
                ),
                (
                    "sometimes / often / rarely",
                    "constants.rs",
                    "Pre-set probabilistic playback chance triggers",
                ),
                (
                    "as_played / up_down",
                    "theory_melody/chord_and_arp_scheduler.rs",
                    "Arpeggiator order modes",
                ),
                (
                    "slice_range",
                    "theory_melody.rs",
                    "Bounded sub-slice selection for melodic arrays",
                ),
                (
                    "harmonize",
                    "methods/array_transforms.rs",
                    "Generates parallel scale harmony voices",
                ),
            ],
        ),
        (
            "Section Transitions, Turnarounds & Drops",
            &[
                (
                    "ambient_wash / space_wash / wash",
                    "transitions.rs",
                    "Reverb and delay tail wash transition",
                ),
                (
                    "beat_repeat",
                    "transitions.rs",
                    "Buffer stutter repeat build-up",
                ),
                (
                    "climax",
                    "transitions.rs",
                    "High-energy filter sweep and build turnaround",
                ),
                (
                    "dive",
                    "transitions.rs",
                    "Pitch dive bomb transition effect",
                ),
                (
                    "drop_out / drum_solo",
                    "transitions.rs",
                    "Mutes melodic tracks for drum fill turnaround",
                ),
                (
                    "lpf_drop",
                    "transitions.rs",
                    "Low-pass filter downward sweep into drop",
                ),
                (
                    "snare_build",
                    "transitions.rs",
                    "Accelerating snare roll build turnaround",
                ),
                (
                    "vinyl_brake / spin_up / scratch",
                    "transitions.rs, constants.rs",
                    "Turntable motor stop, start, and scratch FX",
                ),
            ],
        ),
        (
            "Filter & Character Algorithms",
            &[
                (
                    "am_radio / transistor",
                    "preset_filters.rs",
                    "Band-limited telephonic / transistor radio filter",
                ),
                (
                    "bass_boost / sub_punch",
                    "preset_filters.rs",
                    "Low-end resonant punch shaping",
                ),
                (
                    "cassette / vinyl / vinyl_sim",
                    "preset_filters.rs",
                    "Vintage analog tape and vinyl degradation",
                ),
                (
                    "crush",
                    "preset_filters.rs",
                    "Bitcrusher and sample rate decimation preset",
                ),
                (
                    "epiano / jazz_warmth / warmth",
                    "preset_filters.rs",
                    "Warm harmonic saturation for electric keys and bass",
                ),
                (
                    "mellow / submerged",
                    "preset_filters.rs",
                    "Steep high-frequency roll-off filtering",
                ),
                (
                    "presence / type4",
                    "preset_filters.rs",
                    "High-shelf presence boost and analog circuit modeling",
                ),
                (
                    "space_echo",
                    "preset_filters.rs",
                    "Vintage tape delay feedback echo model",
                ),
            ],
        ),
        (
            "Drum Voice Aliases & Multi-Out Ports",
            &[
                (
                    "bass_drum / out_kick",
                    "routing_graph/mod.rs",
                    "Kick drum voice and routing port",
                ),
                (
                    "snare_drum / out_snare",
                    "routing_graph/mod.rs",
                    "Snare drum voice and routing port",
                ),
                (
                    "closed_hat / ch / out_hat_closed",
                    "routing_graph/mod.rs",
                    "Closed hi-hat voice and routing port",
                ),
                (
                    "open_hat / oh / out_hat_open",
                    "routing_graph/mod.rs",
                    "Open hi-hat voice and routing port",
                ),
                (
                    "handclap / cp / out_clap",
                    "routing_graph/mod.rs",
                    "Handclap voice and routing port",
                ),
                ("cb", "routing_graph/mod.rs", "Cowbell percussion voice"),
                (
                    "bongo / conga / out_perc",
                    "routing_graph/mod.rs",
                    "Auxiliary acoustic percussion voices",
                ),
                (
                    "tom1..3 / tom_1..3 / out_tom",
                    "routing_graph/mod.rs",
                    "Tuned tom-tom percussion voices",
                ),
                (
                    "out_rim",
                    "routing_graph/mod.rs",
                    "Rimshot percussion output port",
                ),
            ],
        ),
    ]
}

const fn triage_categories_batch2() -> &'static [TriageCategory] {
    &[
        (
            "Mastering & Genre Profiles",
            &[
                (
                    "club / edm / dance / electronic",
                    "statements/directives.rs",
                    "Modern club / dance music mastering curves",
                ),
                (
                    "acoustic / classical / folk",
                    "statements/directives.rs",
                    "Transparent dynamic mastering for acoustic styles",
                ),
                (
                    "jazz / vintage / retro",
                    "statements/directives.rs",
                    "Warm harmonic saturation and analog compression",
                ),
                (
                    "cinematic / soundtrack",
                    "statements/directives.rs",
                    "Wide dynamic range orchestral mastering",
                ),
            ],
        ),
        (
            "Visual Scene Automation & VideoOut Parameters",
            &[
                (
                    "band1..band4",
                    "methods/automation/mod.rs",
                    "4-band spectral audio visualizer bands",
                ),
                (
                    "blend_mode / blend_scene / scene_mix",
                    "methods/automation/mod.rs",
                    "Visualizer scene crossfade blending",
                ),
                (
                    "color_theme / hue",
                    "methods/automation/mod.rs",
                    "Dynamic visualizer palette modulation",
                ),
                (
                    "geometry_morph / shape_morph",
                    "methods/automation/mod.rs",
                    "SDF geometry shape interpolation",
                ),
                (
                    "morph_mix / morph_style / morph_target",
                    "methods/automation/mod.rs",
                    "Visualizer transition parameters",
                ),
                (
                    "morph_xy",
                    "methods/automation/mod.rs",
                    "2D domain warp coordinate morphing",
                ),
                (
                    "next_scene / target_scene / scene_b",
                    "methods/automation/mod.rs",
                    "Scene transition targets",
                ),
                (
                    "pixel_shader / sdf_shader",
                    "methods/automation/mod.rs",
                    "Visualizer shader mode selectors",
                ),
                (
                    "scope_mode / spectrum_mode",
                    "methods/automation/mod.rs",
                    "Oscilloscope and FFT rendering modes",
                ),
                (
                    "shake / transition_mode",
                    "methods/automation/mod.rs",
                    "Screen shake and transition animation style",
                ),
            ],
        ),
        (
            "Sampler & Clip Timeline Controls",
            &[
                (
                    "custom_table_size / table_size / frame_size",
                    "methods/mod.rs",
                    "Wavetable extraction parameters",
                ),
                (
                    "spectral_morph",
                    "methods/mod.rs",
                    "Spectral wavetable morphing toggle",
                ),
                (
                    "Sample / Audio",
                    "expressions/mod.rs",
                    "Canonical sample instrument and timeline audio-clip constructors (`SPEC.md` §14)",
                ),
                (
                    "resample",
                    "bounce.rs",
                    "In-memory track, bus, section, or master bounce helper (`SPEC.md` §14.3)",
                ),
            ],
        ),
        (
            "Step Articulation & Parameter Shorthands",
            &[
                (
                    "brightness / q",
                    "methods/sequencing/step_scheduler.rs",
                    "Step filter cutoff and resonance locks",
                ),
                (
                    "offset_pos / sample_offset",
                    "methods/sequencing/step_scheduler.rs",
                    "Sample playback start point modulation",
                ),
                (
                    "pitch_bend / slide",
                    "methods/sequencing/step_scheduler.rs",
                    "Micro-tonal pitch bends and portamento glides",
                ),
                (
                    "drv / fb / wid",
                    "methods/automation/mod.rs, statements/mod.rs",
                    "Drive, feedback, and stereo width shorthands",
                ),
                (
                    "low_db / mid_db / high_db",
                    "methods/automation/sweeps_and_fades.rs",
                    "EQ band decibel sweep targets",
                ),
                (
                    "gain_vel / fade_vel",
                    "constants.rs",
                    "Velocity-scaled gain modulation",
                ),
                (
                    "open / close",
                    "constants.rs",
                    "Hi-hat choking and state switches",
                ),
            ],
        ),
        (
            "Built-in Test & Musical Units",
            &[
                (
                    "assert / assert_eq / assert_ne / assert_audio",
                    "expressions/mod.rs",
                    "Embedded language unit test assertions",
                ),
                (
                    "cent / semitone",
                    "expressions/mod.rs",
                    "Microtonal and chromatic pitch units",
                ),
                (
                    "measures",
                    "expressions/mod.rs",
                    "Musical bar-count duration unit",
                ),
                (
                    "coda / pre_chorus",
                    "expressions/mod.rs",
                    "Section role keyword annotations",
                ),
                (
                    "pick / rand / jump / seek",
                    "expressions/mod.rs",
                    "Generative array and timeline helpers",
                ),
            ],
        ),
    ]
}
