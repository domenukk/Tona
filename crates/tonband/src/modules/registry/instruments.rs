//! Primary instrument (`PolySynth` and `DrumMachine`) registrations for [`super::ModuleRegistry`].

#[cfg(feature = "fundsp-drums")]
use super::MODULE_DRUM_MACHINE;
use super::{Box, MODULE_POLY_SYNTH, ModuleDescriptor, ModuleRegistry};

impl ModuleRegistry {
    pub(super) fn register_instruments(reg: &mut Self) {
        Self::register_poly_synth_descriptor(reg);
        #[cfg(feature = "fundsp-drums")]
        Self::register_drum_machine_descriptor(reg);
    }

    fn register_poly_synth_descriptor(reg: &mut Self) {
        reg.register(ModuleDescriptor {
            name: MODULE_POLY_SYNTH,
            category: "synth",
            aliases: &[
                "lead",
                "leadsynth",
                "singinglead",
                "pad",
                "vintagepoly",
                "keys",
                "acid",
                "acid303",
                "303",
                "monosynth",
                "saw",
                "supersaw",
                "square",
                "pulse",
                "sine",
                "triangle",
                "strings",
                "atmosphere",
                "analog",
                "chiptune",
            ],
            parameter_aliases: &[
                ("wave", "waveform"),
                ("shape", "waveform"),
                ("osc", "waveform"),
                ("osc1", "waveform"),
                ("osc2", "waveform_secondary"),
                ("freq", "cutoff"),
                ("frequency", "cutoff"),
                ("filter_cutoff", "cutoff"),
                ("res", "resonance"),
                ("filter_res", "resonance"),
                ("filter_resonance", "resonance"),
                ("vol", "gain"),
                ("volume", "gain"),
                ("level", "gain"),
                ("lfo", "lfo_depth"),
                ("env_mod", "filter_env_amount"),
                ("drive", "timbre"),
                ("saturation", "timbre"),
                ("filter_env_attack", "filter_attack"),
                ("filter_env_decay", "filter_decay"),
                ("filter_env_sustain", "filter_sustain"),
                ("filter_env_release", "filter_release"),
                ("filter_env", "filter_env_amount"),
                ("analog_slop", "slop"),
                ("sync", "osc_sync"),
                ("hard_sync", "osc_sync"),
                ("fm", "fm_amount"),
            ],
            macro_parameters: &[
                "drive",
                "cutoff",
                "resonance",
                "attack",
                "decay",
                "sustain",
                "release",
                "unison",
                "detune",
                "mix",
                "gain",
            ],
            description: module_doc!("poly_synth.md"),
            factory: || Box::new(crate::modules::poly_synth::PolySynthNode::new(16)),
        });
    }

    #[cfg(feature = "fundsp-drums")]
    fn register_drum_machine_descriptor(reg: &mut Self) {
        reg.register(ModuleDescriptor {
            name: MODULE_DRUM_MACHINE,
            category: "synth",
            aliases: &[
                "drum_synth",
                "drum_rack",
                "kick",
                "snare",
                "hat",
                "hats",
                "drum_clap",
                "perc",
                "drum",
            ],
            parameter_aliases: &[
                ("sample", "type"),
                ("sound", "type"),
                ("kit", "type"),
                ("snappy", "snap"),
                ("vol", "gain"),
                ("volume", "gain"),
                ("drift", "analog_drift"),
            ],
            macro_parameters: &[],
            description: module_doc!("drum_machine.md"),
            factory: || Box::new(crate::modules::drum_machine::DrumMachineNode::default()),
        });
    }
}
