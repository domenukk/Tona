//! Regression: `kick.punch(0.9)` / `snare.snap(0.8)` on kit voices are parameter setters.
//!
//! Before the fix, both calls chained the chain device sharing the method name (`Punch`,
//! `TransientShaper` via its `snap` alias) behind the drum voice and wired that device straight
//! to the master output. Every later `snare > drum_comp > drum_lpf` route then only carried a
//! silent copy while the real snare reached the master unfiltered, which is where the flat
//! white-noise floor up to Nyquist in the classic-synth renders came from.

use tonalang::{compile, types::constants::SEVERITY_ERROR};

const MASTER_OUT_ID: &str = "out";
const KIT_SETTER_SCRIPT: &str = r"
use drums.kits.vintage_rhythm_box
bpm: 120
vintage_rhythm_box()
kick.decay(95ms)
kick.punch(0.86)
kick.gain(0.96)
snare.decay(115ms)
snare.snap(0.82)
snare.gain(0.88)
drum_comp = Compressor(thresh: -18db, ratio: 3.6, attack: 1.5ms, release: 55ms, makeup: 1.2db)
drum_lpf  = LowPass(cutoff: 2khz)
kick_lpf  = LowPass(cutoff: 118hz)
kick -> kick_lpf -> master
snare -> drum_comp -> drum_lpf -> master
#main 2bars {
    kick  [x _ _ _  x _ _ _  x _ _ _  x _ _ _]
    snare [_ _ _ _  x _ _ _  _ _ _ _  x _ _ _]
}
";

#[test]
fn kit_voice_punch_and_snap_set_parameters_instead_of_chaining_devices() {
    let result = compile(KIT_SETTER_SCRIPT);
    let errors: Vec<_> = result
        .diagnostics
        .iter()
        .filter(|d| d.severity == SEVERITY_ERROR)
        .collect();
    assert!(errors.is_empty(), "unexpected compile errors: {errors:?}");
    let graph = result.graph.expect("compiled graph");

    let chained_devices: Vec<_> = graph
        .nodes
        .values()
        .filter(|n| matches!(n.module_type.as_str(), "Punch" | "TransientShaper"))
        .map(|n| n.id.clone())
        .collect();
    assert!(
        chained_devices.is_empty(),
        "kick.punch / snare.snap must not chain devices, found {chained_devices:?}"
    );

    for voice in ["kick", "snare"] {
        let node = graph
            .nodes
            .get(voice)
            .unwrap_or_else(|| panic!("{voice} node missing"));
        let param = if voice == "kick" { "punch" } else { "snap" };
        assert!(
            node.params.contains_key(param),
            "{voice}.{param}(..) must land on the {voice} node params, got {:?}",
            node.params
        );
        let direct_to_master = graph
            .connections
            .iter()
            .any(|c| c.source_id == voice && c.target_id == MASTER_OUT_ID && !c.is_modulation);
        assert!(
            !direct_to_master,
            "{voice} must only reach the master through its declared filter route"
        );
    }
}
