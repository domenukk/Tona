//! Audit: the listed range of every registry parameter equals what the engine applies.
//!
//! For every registered module and every numeric parameter with a finite `min < max`, the audit
//! renders a deterministic block four times: with the parameter at `min`, at `max`, and clearly
//! beyond each bound (`min - (max - min)`, `max + (max - min)`). A bound is *enforced* when the
//! render beyond it is bit-identical to the render at it. A different render means the listed
//! bound is not what the engine applies.
//!
//! Every registered module is required to enforce every observable numeric bound (with zero
//! mismatches and zero nondeterministic modules), enforced centrally via `tonband-macros` and
//! relied upon by `tonalang`'s `ClampedParameter` warning.

#![cfg(all(feature = "all_modules", feature = "std"))]

mod harness;

use std::{
    fmt::Write as _,
    hash::{DefaultHasher, Hash, Hasher},
    panic::{AssertUnwindSafe, catch_unwind},
    path::PathBuf,
};

use harness::TestHarness;
use tonband::{
    DataValue, GraphNode,
    events::{MidiEvent, TimedMidiEvent},
    graph::{DataType, GraphMessage, NodeDefinition, ParameterDefinition, Transport},
    modules::registry::{ModuleDescriptor, ModuleRegistry},
};

const SAMPLE_RATE: f32 = 48_000.0;
const BLOCK_FRAMES: usize = 128;
const CHANNELS: usize = 2;
/// Blocks rendered per probe (256 ms at 48 kHz).
const RENDER_BLOCKS: usize = 96;
/// Block at which the held note is released, so release stages are part of the render.
const NOTE_OFF_BLOCK: usize = 64;
const TEST_NOTE: u8 = 57;
const TEST_VELOCITY: f32 = 0.85;
const TEST_BPM: f32 = 120.0;
/// Fundamental of the harmonic part of the effect test signal.
const SIGNAL_FUNDAMENTAL_HZ: f32 = 110.0;
/// Harmonics summed into the effect test signal (reaches 4.4 kHz).
const SIGNAL_HARMONICS: u16 = 40;
/// Peak level of the harmonic part of the effect test signal.
const SIGNAL_HARMONIC_LEVEL: f32 = 0.18;
/// Peak level of the broadband noise part, which reaches every equalizer and filter band.
const SIGNAL_NOISE_LEVEL: f32 = 0.05;
/// Detune between the left and right channel so stereo processing has content to act on.
const SIGNAL_STEREO_DETUNE: f32 = 1.004;
/// Fade-in applied to the effect test signal so its onset is not a click.
const SIGNAL_FADE_IN_SECONDS: f32 = 0.005;
/// Period of the sidechain pulse train.
const SIDECHAIN_PERIOD_SECONDS: f32 = 0.05;
/// Length of each sidechain pulse.
const SIDECHAIN_PULSE_SECONDS: f32 = 0.02;
const SIDECHAIN_LEVEL: f32 = 0.85;
/// Multiplier and increment of the 32-bit linear congruential generator behind the noise part.
const LCG_MULTIPLIER: u32 = 1_664_525;
const LCG_INCREMENT: u32 = 1_013_904_223;
const LCG_SEED: u32 = 0x1234_5678;
/// File the full audit table is written to (inside Cargo's per-test temporary directory).
const REPORT_FILE_NAME: &str = "registry_bounds_audit.txt";
/// Signature tags that separate output ports and payload kinds.
const TAG_AUDIO: u32 = 0xA0D1_0000;
const TAG_CONTROL: u32 = 0xC0_0000;
const TAG_MIDI: u32 = 0x3D1_0000;
const TAG_OTHER: u32 = 0x07_0000;

/// Deterministic input material shared by every probe.
struct Fixture {
    /// Interleaved stereo effect input for the whole render.
    signal: Vec<f32>,
    /// Interleaved stereo sidechain pulse train for the whole render.
    sidechain: Vec<f32>,
    /// Mono sample loaded into sample-playback modules.
    sample: Vec<f32>,
}

impl Fixture {
    fn new() -> Self {
        let frames = RENDER_BLOCKS * BLOCK_FRAMES;
        let mut noise_state = LCG_SEED;
        let mut signal = Vec::with_capacity(frames * CHANNELS);
        let mut sidechain = Vec::with_capacity(frames * CHANNELS);
        for frame in 0..frames {
            let t = frame as f32 / SAMPLE_RATE;
            noise_state = noise_state
                .wrapping_mul(LCG_MULTIPLIER)
                .wrapping_add(LCG_INCREMENT);
            let noise = (noise_state >> 8) as f32 / (1_u32 << 23) as f32 - 1.0;
            let fade = (t / SIGNAL_FADE_IN_SECONDS).min(1.0);
            for channel in 0..CHANNELS {
                let detune = if channel == 0 {
                    1.0
                } else {
                    SIGNAL_STEREO_DETUNE
                };
                let harmonic: f32 = (1..=SIGNAL_HARMONICS)
                    .map(|k| {
                        let k = f32::from(k);
                        (core::f32::consts::TAU * SIGNAL_FUNDAMENTAL_HZ * detune * k * t).sin() / k
                    })
                    .sum();
                signal.push(fade * (SIGNAL_HARMONIC_LEVEL * harmonic + SIGNAL_NOISE_LEVEL * noise));
            }
            let pulse_phase = t % SIDECHAIN_PERIOD_SECONDS;
            let pulse = if pulse_phase < SIDECHAIN_PULSE_SECONDS {
                SIDECHAIN_LEVEL
                    * (core::f32::consts::PI * pulse_phase / SIDECHAIN_PULSE_SECONDS).sin()
            } else {
                0.0
            };
            sidechain.extend([pulse; CHANNELS]);
        }
        let sample = signal.iter().step_by(CHANNELS).copied().collect();
        Self {
            signal,
            sidechain,
            sample,
        }
    }

    fn block(material: &[f32], block: usize) -> &[f32] {
        let start = block * BLOCK_FRAMES * CHANNELS;
        &material[start..start + BLOCK_FRAMES * CHANNELS]
    }
}

/// Port roles follow `exhaustive_every_module_and_param_audit_test.rs`: the primary audio input
/// gets the test signal, sidechain inputs get a pulse train, MIDI inputs get one held note.
fn build_inputs(
    def: &NodeDefinition,
    block: usize,
    fixture: &Fixture,
    harness: &mut TestHarness,
) -> Vec<DataValue> {
    let mut inputs = Vec::with_capacity(def.inputs.len());
    for (port_idx, port) in def.inputs.iter().enumerate() {
        let audio_only = port.data_types.contains(&DataType::Audio)
            && !port.data_types.contains(&DataType::Control);
        let is_primary = audio_only
            && (port.required.is_mandatory()
                || port_idx == 0
                || matches!(
                    port.name.as_str(),
                    "in" | "input" | "in_signal" | "left" | "right" | "carrier"
                ));
        let is_sidechain = audio_only
            && (port.name.contains("sidechain")
                || port.name == "sc"
                || port.name.contains("modulator"));
        if is_primary {
            inputs.push(harness.create_audio(Fixture::block(&fixture.signal, block), CHANNELS));
        } else if is_sidechain {
            inputs.push(harness.create_audio(Fixture::block(&fixture.sidechain, block), CHANNELS));
        } else if port.data_types.contains(&DataType::Midi) {
            let mut midi = harness.create_midi();
            if let Some(event) = note_event_for_block(block) {
                midi.as_vec_mut().push(event);
            }
            inputs.push(DataValue::Midi(midi));
        } else {
            inputs.push(DataValue::None);
        }
    }
    inputs
}

const fn note_event_for_block(block: usize) -> Option<TimedMidiEvent> {
    let event = match block {
        0 => MidiEvent::NoteOn {
            channel: 0,
            note: TEST_NOTE,
            velocity: TEST_VELOCITY,
        },
        NOTE_OFF_BLOCK => MidiEvent::NoteOff {
            channel: 0,
            note: TEST_NOTE,
            velocity: 0.0,
        },
        _ => return None,
    };
    Some(TimedMidiEvent { timing: 0, event })
}

/// Everything a probe produced: the bit pattern of every output and the stored parameter value.
#[derive(PartialEq)]
struct Render {
    signature: Vec<u32>,
    readback: Option<f32>,
}

impl Render {
    /// Stable digest of the rendered output, recorded in the report so two audit runs can be
    /// compared for changes to in-range behaviour.
    fn digest(&self) -> u64 {
        let mut hasher = DefaultHasher::new();
        self.signature.hash(&mut hasher);
        hasher.finish()
    }
}

fn append_signature(signature: &mut Vec<u32>, port: usize, value: &DataValue) {
    let port_tag = port as u32;
    match value {
        DataValue::Audio(buffer) => {
            signature.push(TAG_AUDIO | port_tag);
            signature.push(buffer.gain.to_bits());
            signature.extend(buffer.as_raw().iter().map(|s| s.to_bits()));
        }
        DataValue::Automation(automation) => {
            signature.push(TAG_AUDIO | port_tag);
            signature.push(automation.audio.gain.to_bits());
            signature.extend(automation.audio.as_raw().iter().map(|s| s.to_bits()));
        }
        DataValue::Control(v) => {
            signature.push(TAG_CONTROL | port_tag);
            signature.push(v.to_bits());
        }
        DataValue::Midi(events) => {
            signature.push(TAG_MIDI | port_tag);
            for event in events.as_vec() {
                signature.extend(format!("{event:?}").bytes().map(u32::from));
            }
        }
        DataValue::Asset(_) | DataValue::MemoryBuffer(_) | DataValue::None => {
            signature.push(TAG_OTHER | port_tag);
        }
    }
}

/// State of every parameter other than the probed one.
///
/// Many parameters only act while a companion is engaged (an equalizer band frequency needs a
/// non-zero band gain), so each parameter is probed in several surroundings.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Surroundings {
    /// Every other parameter keeps its default.
    Defaults,
    /// Every other numeric parameter sits at the given fraction of its listed range.
    Fraction(f32),
}

/// Position inside the listed range used for the low surroundings (switches stay off).
const LOW_SURROUNDINGS_FRACTION: f32 = 0.25;
/// Position inside the listed range used for the high surroundings (switches turn on).
const HIGH_SURROUNDINGS_FRACTION: f32 = 0.75;

/// Surroundings each parameter is probed in.
const SURROUNDINGS: [Surroundings; 3] = [
    Surroundings::Defaults,
    Surroundings::Fraction(LOW_SURROUNDINGS_FRACTION),
    Surroundings::Fraction(HIGH_SURROUNDINGS_FRACTION),
];

/// `true` for a numeric, non-enumerated parameter with a finite `min < max`.
fn has_auditable_range(def: &ParameterDefinition) -> bool {
    let numeric_range = def.min.is_finite() && def.max.is_finite() && def.min < def.max;
    let is_enum = def
        .enum_labels
        .as_ref()
        .is_some_and(|labels| !labels.is_empty());
    numeric_range && !is_enum && !def.is_string()
}

fn apply_surroundings(
    node: &mut dyn GraphNode,
    params: &[ParameterDefinition],
    probed: Option<&str>,
    surroundings: Surroundings,
) {
    let Surroundings::Fraction(fraction) = surroundings else {
        return;
    };
    for def in params {
        if Some(def.name.as_str()) == probed || !has_auditable_range(def) {
            continue;
        }
        let raw = def.min + fraction * (def.max - def.min);
        let value = if def.is_integer { raw.round() } else { raw };
        node.set_parameter(&def.name, DataValue::Control(value));
    }
}

/// One probe: the surroundings plus the probed parameter and its value.
#[derive(Clone, Copy, Debug)]
struct Probe<'a> {
    surroundings: Surroundings,
    setting: Option<(&'a str, f32)>,
}

/// Renders the module with `probe` applied before the first block.
fn render(desc: &ModuleDescriptor, probe: Probe<'_>, fixture: &Fixture) -> Render {
    let Probe {
        surroundings,
        setting,
    } = probe;
    let mut harness = TestHarness::new().with_sample_rate(SAMPLE_RATE);
    harness.transport = Transport {
        bpm: TEST_BPM,
        playing: true,
        ..Transport::default()
    };
    let mut node: Box<dyn GraphNode> = (desc.factory)();
    node.activate(f64::from(SAMPLE_RATE), BLOCK_FRAMES);
    let def = node.definition();
    let has_midi_port = def
        .inputs
        .iter()
        .any(|port| port.data_types.contains(&DataType::Midi));
    node.handle_message(GraphMessage::LoadSample {
        layer: 0,
        note: TEST_NOTE,
        data: fixture.sample.clone().into(),
        sample_rate: Some(SAMPLE_RATE),
        channels: Some(1),
        note_range: None,
        velocity_range: None,
        base_bpm: Some(TEST_BPM),
    });
    let params = node.parameters();
    apply_surroundings(
        node.as_mut(),
        &params,
        setting.map(|(name, _)| name),
        surroundings,
    );
    let mut readback = None;
    if let Some((name, value)) = setting {
        node.set_parameter(name, DataValue::Control(value));
        if let Some(DataValue::Control(stored)) = node.get_parameter(name) {
            readback = Some(stored);
        }
    }
    let mut signature = Vec::new();
    for block in 0..RENDER_BLOCKS {
        if !has_midi_port && let Some(event) = note_event_for_block(block) {
            node.handle_message(GraphMessage::MidiEvent(vec![event]));
        }
        let inputs = build_inputs(&def, block, fixture, &mut harness);
        let outputs = harness.process(node.as_mut(), inputs, BLOCK_FRAMES);
        for (port, value) in outputs.iter().enumerate() {
            append_signature(&mut signature, port, value);
        }
    }
    Render {
        signature,
        readback,
    }
}

/// Renders inside `catch_unwind`: a panic on an out-of-range value is an audit finding, not a
/// reason to lose the rest of the table.
fn try_render(desc: &ModuleDescriptor, probe: Probe<'_>, fixture: &Fixture) -> Option<Render> {
    match catch_unwind(AssertUnwindSafe(|| render(desc, probe, fixture))) {
        Ok(rendered) => Some(rendered),
        Err(payload) => {
            let text = payload
                .downcast_ref::<String>()
                .map(String::as_str)
                .or_else(|| payload.downcast_ref::<&str>().copied())
                .unwrap_or("non-string panic payload");
            println!("    panic in {} with {probe:?}: {text}", desc.name);
            None
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Bound {
    Min,
    Max,
}

impl Bound {
    const fn label(self) -> &'static str {
        match self {
            Self::Min => "min",
            Self::Max => "max",
        }
    }
}

/// Evidence that the engine does not apply a listed bound.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Violation {
    bound: Bound,
    /// Surroundings in which the violation was observed.
    surroundings: Surroundings,
    /// Value beyond the bound that was probed.
    beyond: f32,
    /// What the engine did with it.
    effect: BeyondEffect,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum BeyondEffect {
    /// Output differs from the output at the bound; carries the value the node stored.
    OutputDiffers { stored: Option<f32> },
    /// The engine panicked.
    Panicked,
}

/// Audit result of one parameter across all surroundings.
#[derive(Clone, PartialEq, Debug)]
enum Outcome {
    /// Observable, and both bounds are applied in every surroundings where it is observable.
    Enforced,
    /// At least one bound is not applied (first violation per bound).
    NotEnforced(Vec<Violation>),
    /// Renders at `min` and `max` are identical in every surroundings.
    Unobservable,
    /// The module panicked with the parameter at a listed bound.
    PanickedInRange,
}

/// Digests of the renders at the listed bounds in one surroundings.
#[derive(Clone, Copy, Debug)]
struct InRangeDigest {
    surroundings: Surroundings,
    at_min: u64,
    at_max: u64,
}

struct ParamAudit {
    module: &'static str,
    def: ParameterDefinition,
    outcome: Outcome,
    in_range: Vec<InRangeDigest>,
}

impl ParamAudit {
    fn listed(&self) -> String {
        let unit = if self.def.unit.is_empty() {
            String::new()
        } else {
            format!(" {}", self.def.unit)
        };
        format!("{}..={}{unit}", self.def.min, self.def.max)
    }

    /// One line per bound that is not enforced: `module.param: bound, listed, observed`.
    fn violation_lines(&self) -> Vec<String> {
        let Outcome::NotEnforced(violations) = &self.outcome else {
            return Vec::new();
        };
        violations
            .iter()
            .map(|violation| {
                let observed = match violation.effect {
                    BeyondEffect::OutputDiffers { stored } => format!(
                        "output at {} differs from output at the bound (stored value {}, {:?})",
                        violation.beyond,
                        stored.map_or_else(|| String::from("not readable"), |v| v.to_string()),
                        violation.surroundings,
                    ),
                    BeyondEffect::Panicked => format!(
                        "engine panicked at {} ({:?})",
                        violation.beyond, violation.surroundings
                    ),
                };
                format!(
                    "{}.{}: {}, listed {}, observed: {observed}",
                    self.module,
                    self.def.name,
                    violation.bound.label(),
                    self.listed()
                )
            })
            .collect()
    }
}

/// Probes one bound in one surroundings; `None` when the bound is applied.
fn probe_bound(
    desc: &ModuleDescriptor,
    def: &ParameterDefinition,
    bound: Bound,
    at_bound: &Render,
    surroundings: Surroundings,
    fixture: &Fixture,
) -> Option<Violation> {
    let span = def.max - def.min;
    let beyond = match bound {
        Bound::Min => def.min - span,
        Bound::Max => def.max + span,
    };
    let probe = Probe {
        surroundings,
        setting: Some((&def.name, beyond)),
    };
    let effect = match try_render(desc, probe, fixture) {
        None => BeyondEffect::Panicked,
        Some(rendered) if rendered.signature == at_bound.signature => return None,
        Some(rendered) => BeyondEffect::OutputDiffers {
            stored: rendered.readback,
        },
    };
    Some(Violation {
        bound,
        surroundings,
        beyond,
        effect,
    })
}

fn audit_parameter(
    desc: &ModuleDescriptor,
    def: &ParameterDefinition,
    fixture: &Fixture,
) -> (Outcome, Vec<InRangeDigest>) {
    let mut observable = false;
    let mut violations: Vec<Violation> = Vec::new();
    let mut in_range: Vec<InRangeDigest> = Vec::new();
    for surroundings in SURROUNDINGS {
        let at = |value: f32| {
            try_render(
                desc,
                Probe {
                    surroundings,
                    setting: Some((&def.name, value)),
                },
                fixture,
            )
        };
        let (Some(at_min), Some(at_max)) = (at(def.min), at(def.max)) else {
            return (Outcome::PanickedInRange, in_range);
        };
        in_range.push(InRangeDigest {
            surroundings,
            at_min: at_min.digest(),
            at_max: at_max.digest(),
        });
        if at_min.signature == at_max.signature {
            continue;
        }
        observable = true;
        for (bound, at_bound) in [(Bound::Min, &at_min), (Bound::Max, &at_max)] {
            if violations.iter().any(|known| known.bound == bound) {
                continue;
            }
            violations.extend(probe_bound(
                desc,
                def,
                bound,
                at_bound,
                surroundings,
                fixture,
            ));
        }
    }
    let outcome = if !observable {
        Outcome::Unobservable
    } else if violations.is_empty() {
        Outcome::Enforced
    } else {
        Outcome::NotEnforced(violations)
    };
    (outcome, in_range)
}

fn report_path() -> PathBuf {
    PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(REPORT_FILE_NAME)
}

#[test]
fn report_registry_bounds_against_engine() {
    let registry = ModuleRegistry::default();
    let fixture = Fixture::new();
    let mut report = String::new();
    let mut audits: Vec<ParamAudit> = Vec::new();
    let mut nondeterministic: Vec<&'static str> = Vec::new();
    let mut skipped_kind = 0_usize;

    for desc in registry.get_registered_modules() {
        let default_probe = Probe {
            surroundings: Surroundings::Defaults,
            setting: None,
        };
        let (Some(first), Some(second)) = (
            try_render(desc, default_probe, &fixture),
            try_render(desc, default_probe, &fixture),
        ) else {
            writeln!(report, "PANIC-DEFAULT {}", desc.name).expect("write report");
            continue;
        };
        if first != second {
            nondeterministic.push(desc.name);
            continue;
        }
        writeln!(
            report,
            "DIGEST {} default={:016x}",
            desc.name,
            first.digest()
        )
        .expect("write report");
        let params = (desc.factory)().parameters();
        for def in &params {
            if !has_auditable_range(def) {
                skipped_kind += 1;
                continue;
            }
            let (outcome, in_range) = audit_parameter(desc, def, &fixture);
            audits.push(ParamAudit {
                module: desc.name,
                def: def.clone(),
                outcome,
                in_range,
            });
        }
    }

    let mut enforced = 0_usize;
    let mut unobservable = 0_usize;
    let mut mismatching = 0_usize;
    for audit in &audits {
        for digest in &audit.in_range {
            writeln!(
                report,
                "DIGEST {}.{} {:?} min={:016x} max={:016x}",
                audit.module, audit.def.name, digest.surroundings, digest.at_min, digest.at_max
            )
            .expect("write report");
        }
        match &audit.outcome {
            Outcome::Enforced => {
                enforced += 1;
                writeln!(
                    report,
                    "ENFORCED {}.{} {}",
                    audit.module,
                    audit.def.name,
                    audit.listed()
                )
                .expect("write report");
            }
            Outcome::NotEnforced(_) => {
                mismatching += 1;
                for line in audit.violation_lines() {
                    writeln!(report, "MISMATCH {line}").expect("write report");
                }
            }
            Outcome::Unobservable => {
                unobservable += 1;
                writeln!(
                    report,
                    "UNOBSERVABLE {}.{} {}",
                    audit.module,
                    audit.def.name,
                    audit.listed()
                )
                .expect("write report");
            }
            Outcome::PanickedInRange => {
                writeln!(report, "PANIC-IN-RANGE {}.{}", audit.module, audit.def.name)
                    .expect("write report");
            }
        }
    }
    for module in &nondeterministic {
        writeln!(report, "NONDETERMINISTIC {module}").expect("write report");
    }
    writeln!(
        report,
        "SUMMARY audited={} enforced={enforced} mismatching={mismatching} unobservable={unobservable} skipped_by_kind={skipped_kind} nondeterministic_modules={}",
        audits.len(),
        nondeterministic.len()
    )
    .expect("write report");
    std::fs::write(report_path(), &report).expect("write audit report");
    println!("{report}");
    println!("report written to {}", report_path().display());
    assert!(
        !audits.is_empty(),
        "the registry exposes numeric parameters"
    );
    assert!(
        nondeterministic.is_empty(),
        "nondeterministic module(s) cannot be range-audited: {nondeterministic:?}"
    );
    let violations: Vec<String> = audits
        .iter()
        .flat_map(|audit| match &audit.outcome {
            Outcome::NotEnforced(_) => audit.violation_lines(),
            Outcome::PanickedInRange => {
                vec![format!(
                    "{}.{}: panicked in range",
                    audit.module, audit.def.name
                )]
            }
            Outcome::Enforced | Outcome::Unobservable => Vec::new(),
        })
        .collect();
    assert!(
        violations.is_empty(),
        "{} parameter bound mismatch(es) found:\n{}",
        violations.len(),
        violations.join("\n")
    );
}
