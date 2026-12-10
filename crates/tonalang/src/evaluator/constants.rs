//! Centralized constants and macro names for `Tona` evaluator.

pub use crate::{
    lexer::constants::{
        KW_ARRANGE, KW_BPM, KW_CONST, KW_CUE, KW_EFFECT, KW_EVERY, KW_FILTER, KW_FN, KW_FOCUS,
        KW_GROOVE, KW_KIT, KW_LET, KW_LOOP, KW_METER, KW_MOD, KW_PLAY, KW_RETURN, KW_ROOT,
        KW_SAMPLE, KW_SCALE, KW_SECTION, KW_SEQ, KW_SWING, KW_SYNTH, OP_ASSIGN, OP_COLON, OP_COMMA,
        OP_DOT, OP_LBRACE, OP_LBRACKET, OP_LPAREN, OP_MINUS, OP_PERCENT, OP_PLUS, OP_RBRACE,
        OP_RBRACKET, OP_RPAREN, OP_SEMICOLON, OP_SLASH, OP_STAR, UNIT_MIDI,
    },
    types::constants::*,
};

/// Default velocity for notes when no explicit velocity is provided.
pub const DEFAULT_VELOCITY: f64 = 0.85;
/// Canonical default drum voice for a bare `Drum()` / `DrumMachine()` construction (SPEC §0.1).
pub const DEFAULT_DRUM_VOICE: &str = "kick";
/// Canonical velocity of an accented drum glyph `X` (SPEC §0.3).
pub const GLYPH_ACCENT_VELOCITY: f64 = 1.0;
/// Canonical velocity of a normal drum-hit glyph `x` (SPEC §0.3).
pub const GLYPH_HIT_VELOCITY: f64 = 0.8;
/// Canonical velocity of a ghost-note drum glyph `o` (SPEC §0.3).
pub const GLYPH_GHOST_VELOCITY: f64 = 0.35;

/// Fraction of a step the primary (from) note of a `->` pitch glide sounds before handing off to
/// the target pitch (SPEC §0.3/§0.6). Shortened so the two pitches overlap into an audible slide.
pub const SLIDE_PRIMARY_FRACTION: f64 = 0.48;
/// Offset within the step (as a fraction of the step duration) at which the glide target note
/// begins, overlapping the tail of the shortened primary note to produce the portamento.
pub const SLIDE_HANDOFF_FRACTION: f64 = 0.45;
/// Fraction of the step the glide target note sustains after the hand-off.
pub const SLIDE_TAIL_FRACTION: f64 = 0.55;
/// Velocity scale applied to the glide target note relative to the primary note.
pub const SLIDE_TAIL_VELOCITY_SCALE: f64 = 0.95;

/// Returns the canonical velocity for a case-sensitive drum glyph (SPEC §0.3): `X` accent,
/// `x` hit, `o` ghost. Returns `None` for any non-glyph token (rest, tie, pitch, number).
#[must_use]
pub fn glyph_velocity(raw: &str) -> Option<f64> {
    match raw {
        "X" => Some(GLYPH_ACCENT_VELOCITY),
        "x" => Some(GLYPH_HIT_VELOCITY),
        "o" => Some(GLYPH_GHOST_VELOCITY),
        _ => None,
    }
}

/// Resolves a step velocity lock (`@v`, `!` accent, `~` ghost) against the call velocity.
///
/// SPEC §5.2: a note plays at the pattern's velocity scaling × its step velocity, and the lock is
/// that step velocity (`x@0.5` plays at 0.5). An explicit `vel:` / `vol:` is the scaling, so it
/// multiplies the lock (`[C3@0.5]` with `vol: 0.6` plays at 0.3). Without one the call velocity is
/// the plain-step default [`DEFAULT_VELOCITY`] (possibly shaped by a groove), so the lock is scaled
/// relative to it and `[!C3 C3 ~C3]` plays 1.0 / 0.85 / 0.35.
#[must_use]
pub fn locked_step_velocity(lock: f64, call_velocity: f64, call_velocity_explicit: bool) -> f64 {
    if call_velocity_explicit {
        lock * call_velocity
    } else {
        lock * (call_velocity / DEFAULT_VELOCITY)
    }
}
/// Default gate ratio for individual notes (proportion of step duration the note sounds).
pub const DEFAULT_NOTE_GATE: f64 = 0.88;
/// Default gate ratio for step-sequenced patterns.
pub const DEFAULT_STEP_GATE: f64 = 0.9;
/// Gate ratio for legato / sustained phrasing.
pub const LEGATO_GATE: f64 = 0.95;
/// Gate ratio for staccato / short phrasing.
pub const SHORT_GATE: f64 = 0.8;

// Macro names for property access
pub const MACRO_FOUR: &[&str] = &["four", "4", "four_on_the_floor"];
pub const MACRO_OFFBEATS: &[&str] = &["off", "offbeats", "offbeat", "upbeats"];
pub const MACRO_SIXTEENTHS: &[&str] = &["16ths", "sixteenths", "16"];
pub const MACRO_EIGHTHS: &[&str] = &["8ths", "eighths", "8"];
pub const MACRO_CONTROL: &[&str] = &["mute", "solo"];
pub const MACRO_MELODIC: &[&str] = &[
    "follow", "drone", "walk", "reverse", "rev", "invert", "inv", "drunk", "mutate", "riff",
];
pub const MACRO_PUNCH_IN: &[&str] = &[
    "tape_stop",
    "stop",
    "spin_down",
    "spin_up",
    "wash",
    "space_wash",
    "freeze",
    "reverb_freeze",
    "crush",
    "lofi",
    "telephone",
    "underwater",
    "radio",
    "acid_squelch",
    "sub_boost",
    "air",
    "dub",
    "fill",
    "fill_roll",
    "snare_fill",
    "kick_fill",
    "hihat_fill",
];

// Canonical Performance & Rhythm Method Constants
pub const METHOD_ARP: &str = "arp";
pub const METHOD_ARPEGGIATOR: &str = "arpeggiator";
pub const METHOD_CHORDS: &str = "chords";
pub const METHOD_MELODY: &str = "melody";
pub const METHOD_STEP: &str = "step";
pub const METHOD_SWEEP: &str = "sweep";
pub const METHOD_RAMP: &str = "ramp";
pub const METHOD_LFO: &str = "lfo";
pub const METHOD_SEND: &str = "send";
pub const METHOD_SET: &str = "set";
pub const METHOD_FOUR: &str = "four";
pub const METHOD_OFF: &str = "off";
pub const METHOD_BACKBEAT: &str = "backbeat";
pub const METHOD_16THS: &str = "16ths";
pub const METHOD_8THS: &str = "8ths";
pub const METHOD_ROLL: &str = "roll";
pub const METHOD_EUCLID: &str = "euclid";
pub const METHOD_MUTE: &str = "mute";
pub const METHOD_SOLO: &str = "solo";
pub const METHOD_DUCK: &str = "duck";
pub const METHOD_LPF: &str = "lpf";
pub const METHOD_HPF: &str = "hpf";
pub const METHOD_DIVE: &str = "dive";
pub const METHOD_WALK: &str = "walk";
pub const METHOD_FOLLOW: &str = "follow";
pub const METHOD_PROGRESSION: &str = "progression";
pub const METHOD_STUTTER: &str = "stutter";
pub const METHOD_REPEAT: &str = "repeat";
pub const METHOD_TAPE_STOP: &str = "tape_stop";
pub const METHOD_STOP: &str = "stop";
pub const METHOD_SPIN_DOWN: &str = "spin_down";
pub const METHOD_SPIN_UP: &str = "spin_up";
pub const METHOD_DJ: &str = "dj";
pub const METHOD_DJ_FILTER: &str = "dj_filter";
pub const METHOD_WASH: &str = "wash";
pub const METHOD_SPACE_WASH: &str = "space_wash";
pub const METHOD_FREEZE: &str = "freeze";
pub const METHOD_REVERB_FREEZE: &str = "reverb_freeze";
pub const METHOD_CRUSH: &str = "crush";
pub const METHOD_LOFI: &str = "lofi";
pub const METHOD_GATE: &str = "gate";
pub const METHOD_TREMOLO: &str = "tremolo";
pub const METHOD_PUMPER: &str = "pumper";
pub const METHOD_SCRATCH: &str = "scratch";
pub const METHOD_SUB_DROP: &str = "sub_drop";
pub const METHOD_FILL: &str = "fill";
pub const METHOD_FILL_ROLL: &str = "fill_roll";
pub const METHOD_SNARE_FILL: &str = "snare_fill";
pub const METHOD_KICK_FILL: &str = "kick_fill";
pub const METHOD_HIHAT_FILL: &str = "hihat_fill";
pub const METHOD_PICKUP: &str = "pickup";
pub const METHOD_BREAK: &str = "break";
pub const METHOD_TELEPHONE: &str = "telephone";
pub const METHOD_UNDERWATER: &str = "underwater";
pub const METHOD_RADIO: &str = "radio";
pub const METHOD_ACID_SQUELCH: &str = "acid_squelch";
pub const METHOD_SUB_BOOST: &str = "sub_boost";
pub const METHOD_AIR: &str = "air";
pub const METHOD_DUB: &str = "dub";
pub const METHOD_DRIVE: &str = "drive";
pub const METHOD_OVERDRIVE: &str = "overdrive";
pub const METHOD_PRESET_FILTER: &str = "preset_filter";
pub const METHOD_RIFF: &str = "riff";
pub const METHOD_STAB: &str = "stab";
pub const METHOD_DRUNK: &str = "drunk";
pub const METHOD_MUTATE: &str = "mutate";
pub const METHOD_BEND: &str = "bend";
pub const METHOD_SLIDE: &str = "slide";
pub const METHOD_GRACE: &str = "grace";
pub const METHOD_TRIPLETS: &str = "triplets";
pub const METHOD_TRIPLET: &str = "triplet";
pub const METHOD_TRILL: &str = "trill";
pub const METHOD_PHRASE: &str = "phrase";
pub const METHOD_EXPRESSIVE: &str = "expressive";
pub const METHOD_ADSR: &str = "adsr";
pub const METHOD_ATTACK: &str = "attack";
pub const METHOD_DECAY: &str = "decay";
pub const METHOD_SUSTAIN: &str = "sustain";
pub const METHOD_RELEASE: &str = "release";
pub const METHOD_TIMBRE: &str = "timbre";
pub const METHOD_OPEN: &str = "open";
pub const METHOD_CLOSE: &str = "close";
pub const METHOD_STRUM: &str = "strum";
pub const METHOD_HARP: &str = "harp";
pub const METHOD_COMP: &str = "comp";
pub const METHOD_VOICING: &str = "voicing";
pub const METHOD_SLOP: &str = "slop";
pub const METHOD_VIBRATO: &str = "vibrato";
pub const METHOD_REVERSE: &str = "reverse";
pub const METHOD_REV: &str = "rev";
pub const METHOD_INVERT: &str = "invert";
pub const METHOD_INV: &str = "inv";
pub const METHOD_TRANSPOSE: &str = "transpose";
pub const METHOD_SHIFT: &str = "shift";
pub const METHOD_ROTATE: &str = "rotate";
pub const METHOD_SLICE: &str = "slice";
pub const METHOD_TAKE: &str = "take";
pub const METHOD_DROP: &str = "drop";
pub const METHOD_RETROGRADE_INVERT: &str = "retrograde_invert";
pub const METHOD_RI: &str = "ri";
pub const METHOD_SHUFFLE: &str = "shuffle";
pub const METHOD_CHOP: &str = "chop";
pub const METHOD_STRETCH: &str = "stretch";
pub const METHOD_COMPRESS_PATTERN: &str = "compress";
pub const METHOD_QUANTIZE: &str = "quantize";
pub const METHOD_INTERVALS: &str = "intervals";
pub const METHOD_PALINDROME: &str = "palindrome";
pub const METHOD_LINGER: &str = "linger";
pub const METHOD_JUX: &str = "jux";
pub const METHOD_RATCHET: &str = "ratchet";
pub const METHOD_SOMETIMES: &str = "sometimes";
pub const METHOD_OFTEN: &str = "often";
pub const METHOD_RARELY: &str = "rarely";
pub const METHOD_DEGRADE_BY: &str = "degrade_by";
pub const METHOD_DEGRADE: &str = "degrade";
pub const METHOD_INTERLEAVE: &str = "interleave";
pub const METHOD_MASK: &str = "mask";
pub const METHOD_ALTERNATE: &str = "alternate";
pub const METHOD_CLAMP: &str = "clamp";
pub const METHOD_DROP_RESTS: &str = "drop_rests";
pub const METHOD_EVERY: &str = "every";
pub const METHOD_HUMANIZE: &str = "humanize";
pub const METHOD_NUDGE: &str = "nudge";
pub const METHOD_VEL: &str = "vel";
pub const METHOD_VELOCITY: &str = "velocity";
pub const METHOD_GAIN_VEL: &str = "gain_vel";
pub const METHOD_CRESCENDO: &str = "crescendo";
pub const METHOD_SWELL: &str = "swell";
pub const METHOD_DECRESCENDO: &str = "decrescendo";
pub const METHOD_FADE_VEL: &str = "fade_vel";
pub const METHOD_DYNAMICS: &str = "dynamics";
pub const METHOD_ACCENT: &str = "accent";

pub const PARAM_NOMINAL_VEL: &str = "__nominal_vel";
pub const PARAM_NOMINAL_TIME: &str = "__nominal_time";
pub const PARAM_AMT: &str = "amt";
pub const PARAM_BOOST: &str = "boost";
pub const PARAM_MIN: &str = "min";
pub const PARAM_MAX: &str = "max";
pub const PARAM_VEL: &str = "vel";

pub const EVENT_PLAY_CHORD: &str = "play_chord";
pub const EVENT_CHORDS: &str = "chords";
pub const EVENT_STEP: &str = "step";
pub const EVENT_TRIGGER: &str = "trigger";

/// Appendix B removed parameter shorthands and their canonical single-dialect replacements.
pub const REMOVED_PARAM_SPELLINGS: &[(&str, &str)] = &[
    ("cut", PARAM_CUTOFF),
    ("resonance", PARAM_RES),
    ("dec", PARAM_DECAY),
    ("att", PARAM_ATTACK),
    ("sus", PARAM_SUSTAIN),
    ("rel", PARAM_RELEASE),
    ("vol", PARAM_GAIN),
    ("volume", PARAM_GAIN),
    ("level", PARAM_GAIN),
    ("amp", PARAM_GAIN),
    ("duration", "dur"),
    ("length", "dur"),
    ("len", "dur"),
    ("backend", "model"),
    ("engine", "model"),
    ("retune", "speed"),
    ("palette", "theme"),
    ("formant_shift", "formant"),
];

/// Appendix B removed constructor spellings (exact case) and their canonical replacements.
pub const REMOVED_CTOR_SPELLINGS: &[(&str, &str)] = &[
    ("DrumMachine", "Drum"),
    ("Sampler", "Sample"),
    ("Oscillator", "Osc"),
    ("CvGate", "CvOut"),
    ("Plugin", "Vst3(\"...\") or Clap(\"...\")"),
    ("Mic", "Audio(in: 1)"),
    ("AudioIn", "Audio(in: 1)"),
    ("PitchLock", ".pitch_lock(#scale)"),
    ("voice", "Voice(model: #flm)"),
    ("tts", "Voice(model: #flm)"),
    ("ferris_voice", "Voice(model: #flm)"),
    ("vocal", "Voice(model: #flm)"),
];

/// Appendix B removed methods and their canonical single-dialect replacement templates.
pub const REMOVED_METHODS: &[(&str, &str)] = &[
    (METHOD_MUTE, "mix { track mute }"),
    (METHOD_SOLO, "mix { track mute }"),
    ("play", "track [C3 E3]"),
    ("degrees", "track [1 3 5]"),
    (METHOD_MELODY, "track [C3 E3]"),
    ("notes", "track [C3 E3]"),
    (METHOD_CHORDS, "track [Fm9 Db9]"),
    (METHOD_PROGRESSION, "harmony [Fm9 Db9]"),
    (METHOD_STEP, "track [x _ _ _]"),
    ("steps", "track [x _ _ _]"),
    (METHOD_LFO, "Lfo(rate) * depth -> target.param"),
    (METHOD_EUCLID, "track [x(k, n)]"),
    (METHOD_RIFF, "track [C3 E3]"),
    (METHOD_STAB, "track [Fm9 Db9]"),
    ("envelope", "song { } automation lanes"),
    ("automate", "song { } automation lanes"),
    ("ladder", ".lpf(..., type: #ladder)"),
    ("zdf", ".lpf(..., type: #svf)"),
    ("svf", ".lpf(..., type: #svf)"),
    ("chop", ".slice(#transients)"),
    ("slices", ".slice(n)"),
    ("take", "p[0..n]"),
    ("drop", "p[n..len]"),
    ("crescendo", ".vel(0.2 -> 1.0)"),
    ("decrescendo", ".vel(1.0 -> 0.2)"),
    ("send", "mix { track bus: -6db }"),
    ("pan", "mix { track pan: -0.3 }"),
    ("set", "argument in declaration"),
    ("clone", "preset name = ..."),
    ("seq", "track.param [...]"),
    ("legato", ".gate(0.95)"),
    ("staccato", ".gate(0.4)"),
    ("pitchlock", ".pitch_lock(#scale)"),
    ("tune", ".pitch_lock(#scale)"),
    ("clip", "song { } rows"),
    ("clip_fade", "song { } clip fade_in:/fade_out:"),
    ("clip_gain", "song { } clip gain:"),
    ("clip_mute", "song { } clip mute"),
    ("clip_slip", "song { } clip offset:"),
    ("tempo_ramp", "song { bpm 1: 120 5: 140 }"),
    ("bpm_ramp", "song { bpm 1: 120 5: 140 }"),
    ("gain_db", ".gain(-3db) or mix { }"),
    ("say", "lyric line under pattern"),
    ("sing", "lyric line under pattern"),
    ("text", "lyric line under pattern"),
    ("lyrics", "lyric line under pattern"),
];

/// Centralized method definitions and documentation (Single Source of Truth)
pub const METHOD_DOCUMENTATION: &[(&str, &str)] = &[
    (
        METHOD_FOUR,
        "Instant four-on-the-floor kick pattern: kick.four",
    ),
    (METHOD_OFF, "Instant offbeat open hi-hats pattern: hats.off"),
    (
        METHOD_BACKBEAT,
        "Instant hits on beats 2 and 4: clap.backbeat",
    ),
    (METHOD_16THS, "Continuous 16th-note rhythm: shaker.16ths"),
    (METHOD_8THS, "Continuous 8th-note rhythm: hats.8ths"),
    (
        METHOD_FOLLOW,
        "Rolling locked bassline in key: sub.follow(Eb1)",
    ),
    (
        METHOD_WALK,
        "Generative random-walk melodic arp in key: arp.walk(Eb2)",
    ),
    (
        METHOD_DUCK,
        "Instant sidechain pump against kick: sub.duck(kick, depth: 0.85)",
    ),
    (
        METHOD_LPF,
        "Filter sweep automation: arp.lpf(400, 3500, dur: 16.beats)",
    ),
    (
        METHOD_HPF,
        "Highpass filter sweep: track.hpf(20, 600, dur: 16.beats)",
    ),
    (
        METHOD_DIVE,
        "Filter closing sweep before drop: arp.dive(3500, 400)",
    ),
    (
        METHOD_ROLL,
        "Accelerating build roll into drop: snare.roll(16, dur: 4.beats)",
    ),
    (
        METHOD_ARP,
        "Arpeggiator sequence: lead.arp([D4, F4, A4, D5], division: \"1/16\")",
    ),
    (
        METHOD_ARPEGGIATOR,
        "Arpeggiator sequence alias: lead.arpeggiator([D4, F4, A4], 1/16)",
    ),
    (
        METHOD_SWEEP,
        "Automate parameter sweep: lead.cutoff.sweep(from: 200, to: 4000, dur: 16.beats)",
    ),
    (
        METHOD_RAMP,
        "Automate linear parameter ramp: verb.mix.ramp(from: 0.1, to: 0.6, dur: 32.beats)",
    ),
    (
        METHOD_SEND,
        "Route auxiliary effect send: lead.send(0.35) > space > master",
    ),
    (
        METHOD_SET,
        "Set parameter value instantly: filter.cutoff.set(2500)",
    ),
    (
        METHOD_STUTTER,
        "Punch-in beat repeat / micro-loop: snare.stutter(1/16, dur: 1.bar)",
    ),
    (
        METHOD_REPEAT,
        "Punch-in beat repeat: drum.repeat(1/16, count: 4)",
    ),
    (
        METHOD_TAPE_STOP,
        "Turntable brake & tape stop deceleration: master.tape_stop(dur: 1.beat)",
    ),
    (
        METHOD_STOP,
        "Instant tape stop shortcut: track.stop(dur: 1.beat)",
    ),
    (
        METHOD_SPIN_DOWN,
        "Turntable spin-down deceleration: track.spin_down(dur: 2.beats)",
    ),
    (
        METHOD_SPIN_UP,
        "Turntable spin-up acceleration: track.spin_up(dur: 1.beat)",
    ),
    (
        METHOD_DJ,
        "DJ-style bipolar filter (-1.0 LPF to +1.0 HPF): master.dj(-0.6)",
    ),
    (
        METHOD_DJ_FILTER,
        "Bipolar DJ filter sweep: lead.dj_filter(from: -0.8, to: 0.0, dur: 4.beats)",
    ),
    (
        METHOD_WASH,
        "Ambient riser wash (HPF + Reverb + Delay swell): synth.wash(dur: 4.beats)",
    ),
    (
        METHOD_SPACE_WASH,
        "Epic ambient wash explosion: pad.space_wash()",
    ),
    (
        METHOD_FREEZE,
        "Infinite reverb/delay tail freeze: verb.freeze(dur: 4.beats)",
    ),
    (
        METHOD_REVERB_FREEZE,
        "Freeze reverb decay tail: verb.reverb_freeze()",
    ),
    (
        METHOD_CRUSH,
        "Lo-fi bitcrush reduction punch-in: sample.crush(8, dur: 2.beats)",
    ),
    (METHOD_LOFI, "Instant lo-fi grit macro: synth.lofi()"),
    (
        METHOD_GATE,
        "Rhythmic volume chop / tremolo: pad.gate(1/16, depth: 0.9)",
    ),
    (
        METHOD_TREMOLO,
        "Rhythmic volume tremolo: keys.tremolo(rate: 1/8, depth: 0.7)",
    ),
    (
        METHOD_PUMPER,
        "Dynamic pumping sidechain volume modulation: bass.pumper(depth: 0.85)",
    ),
    (
        METHOD_SCRATCH,
        "DJ vinyl scratching modulation burst: sample.scratch(\"fast\", dur: 1.beat)",
    ),
    (
        METHOD_SUB_DROP,
        "Deep sub-bass pitch dive: bass.sub_drop(C2, dur: 2.beats)",
    ),
    (
        METHOD_FILL,
        "Automatic turnaround fill: drums.fill(every: 4.bars)",
    ),
    (
        METHOD_FILL_ROLL,
        "Accelerating turnaround drum roll: snare.fill_roll(every: 4.bars)",
    ),
    (
        METHOD_SNARE_FILL,
        "Syncopated snare turnaround flams & triplets: snare.snare_fill(every: 4.bars)",
    ),
    (
        METHOD_KICK_FILL,
        "Double-kick stutter turnaround: kick.kick_fill(every: 4.bars)",
    ),
    (
        METHOD_HIHAT_FILL,
        "32nd-note ratchet turnaround fill: hat.hihat_fill(every: 2.bars)",
    ),
    (
        METHOD_PICKUP,
        "Melodic / drum upbeat anacrusis before beat 0: lead.pickup([D3, Eb3, F3], step: 1/16)",
    ),
    (
        METHOD_BREAK,
        "Drop-out turnaround pause / drum solo: bass.break(every: 8.bars, dur: 1.bar)",
    ),
    (
        METHOD_TELEPHONE,
        "Instant bandpass phone filter (400Hz-3.2kHz): vocals.telephone()",
    ),
    (
        METHOD_UNDERWATER,
        "Deep 380Hz lowpass + resonance tone: pad.underwater()",
    ),
    (
        METHOD_RADIO,
        "Lo-fi radio bandpass (650Hz-4.2kHz) + saturation: lead.radio()",
    ),
    (
        METHOD_ACID_SQUELCH,
        "Resonant acid squelchy envelope filter (0.92 resonance): bass.acid_squelch()",
    ),
    (
        METHOD_SUB_BOOST,
        "60Hz low shelf punch + subsonic rumble cut: sub.sub_boost()",
    ),
    (METHOD_AIR, "11.5kHz silky high-shelf shimmer: hats.air()"),
    (
        METHOD_DUB,
        "Dub space echo (tape delay + spring reverb): snare.dub()",
    ),
    (
        METHOD_DRIVE,
        "Warm analog saturation & overdrive: synth.drive(0.4)",
    ),
    (
        METHOD_OVERDRIVE,
        "Overdrive saturation: synth.overdrive(2.5)",
    ),
    (
        METHOD_PRESET_FILTER,
        "Apply preset tone filter by symbol tag: lead.preset_filter(#underwater)",
    ),
    (
        METHOD_RIFF,
        "Concise melodic riff player: bass.riff([C2, Eb2, G2], 1/16)",
    ),
    (
        METHOD_STAB,
        "Concise chord stab player: pad.stab([Cm9], 1/4)",
    ),
    (
        METHOD_DRUNK,
        "Random-walk melodic variation on motif: motif.drunk(step: 2)",
    ),
    (
        METHOD_BEND,
        "Expressive note pitch bend & slide: lead.bend(from: D4, to: F4, dur: 1/8)",
    ),
    (
        METHOD_SLIDE,
        "Legato pitch glide between notes: lead.slide([D4, F4, G4], dur: 1/4)",
    ),
    (
        METHOD_GRACE,
        "Expressive grace note / pre-note ornament: lead.grace(note: C5, to: D5)",
    ),
    (
        METHOD_TRIPLETS,
        "Play rhythmic triplet phrasing: lead.triplets([D4, F4, G4], step: 1/12)",
    ),
    (
        METHOD_TRIPLET,
        "Triplet phrasing alias: lead.triplet([D4, F4, G4], dur: 1/2)",
    ),
    (
        METHOD_TRILL,
        "Rapid expressive ornament trill: lead.trill(from: D4, to: Eb4, dur: 1.beat)",
    ),
    (
        METHOD_PHRASE,
        "Expressive solo phrase with velocities and pauses: lead.phrase([D4, 1/8, vel: 0.7, F4, 1/16, vel: 0.95])",
    ),
    (
        METHOD_EXPRESSIVE,
        "Expressive synth solo line with micro-dynamics: lead.expressive(solo_notes)",
    ),
    (
        METHOD_ADSR,
        "Adjust synth ADSR envelope live: lead.adsr(attack: 10.ms, decay: 300.ms, sustain: 0.4, release: 600.ms)",
    ),
    (
        METHOD_ATTACK,
        "Adjust synth attack time live: lead.attack(15.ms)",
    ),
    (
        METHOD_DECAY,
        "Adjust synth decay time live: lead.decay(350.ms)",
    ),
    (
        METHOD_SUSTAIN,
        "Adjust synth sustain level live: lead.sustain(0.4)",
    ),
    (
        METHOD_RELEASE,
        "Adjust synth release time live: lead.release(800.ms)",
    ),
    (
        METHOD_TIMBRE,
        "Adjust synth brightness / timbre live: lead.timbre(0.85)",
    ),
    (
        METHOD_OPEN,
        "Smoothly open filter cutoff / presence: lead.open(from: 400, to: 5000, dur: 8.beats)",
    ),
    (
        METHOD_CLOSE,
        "Smoothly close filter cutoff / darken: lead.close(from: 5000, to: 400, dur: 8.beats)",
    ),
    (
        METHOD_STRUM,
        "Strummed polyphonic chords with spread & octaves: keys.strum(harmony, spread: 18ms, octaves: 2)",
    ),
    (
        METHOD_HARP,
        "Multi-octave arched harp sweep: keys.harp(harmony, spread: 24ms, octaves: 3, direction: #updown)",
    ),
    (
        METHOD_COMP,
        "Idiomatic rhythmic chord comping: keys.comp(harmony, #bossa, voicing: 0.25, bass: true)",
    ),
    (
        METHOD_VOICING,
        "Continuous note-by-note chord voicing glide: keys.voicing(0.2 -> 0.8)",
    ),
    (
        METHOD_SLOP,
        "Unordered finger-drop chord-attack micro-timing without beat drift: keys.slop(18ms)",
    ),
    (
        METHOD_VIBRATO,
        "Expressive LFO pitch vibrato: lead.vibrato(rate: 5.5.hz, depth: 0.35)",
    ),
    (
        METHOD_MUTATE,
        "Scale-aware melodic mutation on motif: motif.mutate(prob: 0.3)",
    ),
];

/// Canonical Touch Pills: Waveforms
pub const CANONICAL_WAVEFORMS: &[(&str, &str)] = &[
    ("sine", "Pure harmonic sinusoidal oscillator wave"),
    (
        "saw",
        "Harmonic-rich sawtooth oscillator wave for leads/supersaws/bass",
    ),
    ("square", "Hollow odd-harmonic square oscillator wave"),
    ("triangle", "Soft mellow triangular oscillator wave"),
    ("pulse", "Variable pulse-width modulation wave"),
    (
        "noise",
        "White/pink noise generator for percussion and risers",
    ),
];

/// Canonical Arpeggiator Direction Modes
pub const CANONICAL_ARP_MODES: &[(&str, &str)] = &[
    ("up", "Ascending pitch arpeggio direction"),
    ("down", "Descending pitch arpeggio direction"),
    ("updown", "Bouncing pendulum up and down arpeggio"),
    (
        "converge",
        "Inward converging arpeggio (outer notes -> center)",
    ),
    (
        "diverge",
        "Outward diverging arpeggio (center notes -> outer)",
    ),
    ("random", "Stochastic random note selection arpeggio"),
];

/// Canonical Rhythmic Time Divisions
pub const CANONICAL_DIVISIONS: &[(&str, &str)] = &[
    ("1/4", "Quarter note division (1 beat)"),
    ("1/8", "Eighth note division (0.5 beats)"),
    ("1/16", "Sixteenth note division (0.25 beats)"),
    ("1/32", "Thirty-second note rapid division (0.125 beats)"),
    ("1/12", "Eighth note triplet division (0.333 beats)"),
    ("1/24", "Sixteenth note triplet division (0.166 beats)"),
];

// Section & routing keyword aliases
pub const KW_ACTIVE: &str = "active";
pub const KW_SOLO_SECTION: &str = "solo_section";

// Audio routing port aliases
pub const PARAM_SIDECHAIN: &str = "sidechain";
pub const PARAM_SC: &str = "sc";

// Auto-filter parameter keys (`PARAM_LPF` comes from `types::constants`)
pub const PARAM_CUTOFF: &str = "cutoff";
pub const PARAM_RESONANCE: &str = "resonance";
pub const PARAM_RES: &str = "res";
pub const PARAM_DRIVE: &str = "drive";
pub const PARAM_MOD: &str = "mod";
pub const PARAM_LFO: &str = "lfo";

/// Suffix appended to a source node name to form its auto-filter node ID.
pub const AUTO_FILTER_SUFFIX: &str = "_filter";

// Node routing aliases (user-facing names that map to canonical node IDs)
pub const ALIAS_REVERB: &str = "reverb";
pub const ALIAS_DELAY: &str = "delay";

// Canonical Functional Callee Constants
pub const CALLEE_SHUFFLE: &str = "shuffle";
pub const CALLEE_SCRAMBLE: &str = "scramble";
pub const CALLEE_RANDOM_NOTES: &str = "random_notes";
pub const CALLEE_RAND_NOTES: &str = "rand_notes";
pub const CALLEE_RANDOM_CHORD: &str = "random_chord";
pub const CALLEE_RAND_CHORD: &str = "rand_chord";
pub const CALLEE_RANDOM_RHYTHM: &str = "random_rhythm";
pub const CALLEE_RAND_RHYTHM: &str = "rand_rhythm";
pub const CALLEE_DOUBLE_TIME: &str = "double_time";
pub const CALLEE_FAST: &str = "fast";
pub const CALLEE_HALF_TIME: &str = "half_time";
pub const CALLEE_SLOW: &str = "slow";
pub const CALLEE_SPEED: &str = "speed";
pub const CALLEE_MAYBE: &str = "maybe";
pub const CALLEE_CHANCE_BLOCK: &str = "chance_block";
pub const CALLEE_EVERY_NTH: &str = "every_nth";
pub const CALLEE_EVERY_N: &str = "every_n";
pub const CALLEE_TEMPO_RAMP: &str = "tempo_ramp";
pub const CALLEE_BPM_RAMP: &str = "bpm_ramp";
pub const CALLEE_AT: &str = "at";
pub const CALLEE_SECTION: &str = "section";
pub const CALLEE_KIT: &str = "kit";
pub const CALLEE_USE: &str = "use";
pub const CALLEE_CHORD: &str = "chord";
pub const CALLEE_NOTES: &str = "notes";
pub const CALLEE_SCALE: &str = "scale";
pub const CALLEE_TRANSITION: &str = "transition";
pub const CALLEE_AUTOMATE: &str = "automate";

pub const STANDARD_ENVIRONMENT_NODES: &[&str] = &[
    NODE_KICK,
    NODE_SNARE,
    NODE_CLAP,
    NODE_HATS,
    NODE_HATS_C,
    NODE_HATS_O,
    NODE_RIDE,
    NODE_PERC,
    NODE_TOM,
    NODE_SUB,
    NODE_BASS,
    NODE_ACID,
    NODE_LEAD,
    NODE_PAD,
    NODE_PLUCK,
    NODE_KEYS,
    NODE_PIANO,
    NODE_TINE_PIANO,
    NODE_GUITAR,
    NODE_UPRIGHT,
    NODE_STRINGS,
    NODE_SAX,
    NODE_HORNS,
    NODE_BRASS,
    NODE_VIBES,
    NODE_SPACE,
    NODE_ECHO,
    NODE_DIST,
    MODULE_REVERB,
    MODULE_DELAY,
];

/// Legacy hardware `#tag` spellings removed per `SPEC.md` Appendix B (`ML.98`).
///
/// Maps each removed tag name to its descriptive canonical `#tag` replacement
/// for strict diagnostics and `tona-fmt --fix`.
pub const REMOVED_BRAND_TAG_SPELLINGS: &[(&str, &str)] = &[
    ("rhodes", "#tine_piano"),
    ("wurlitzer", "#reed_piano"),
    ("wurli", "#reed_piano"),
    ("mpc60", "#vintage_swing"),
    ("mpc_60", "#vintage_swing"),
    ("mpc54", "#swing54"),
    ("mpc_54", "#swing54"),
    ("mpc62", "#swing62"),
    ("mpc66", "#shuffle"),
    ("sp1200", "#gritty_12bit"),
    ("sp404", "#gritty_12bit"),
    ("mpc", "#gritty_12bit"),
    ("tr808", "#sub_boom"),
    ("trap_808", "#sub_boom"),
    ("hiphop_808", "#sub_boom"),
    ("tr909", "#punchy_dance"),
    ("techno_909", "#punchy_dance"),
    ("linn", "#punchy_dance"),
    ("linndrum", "#punchy_dance"),
    ("korg35", "#sallen_key"),
    ("korg35_lp", "#sallen_key_lp"),
    ("korg35_hp", "#sallen_key_hp"),
    ("ms20", "#sallen_key"),
    ("ms20_lp", "#sallen_key_lp"),
    ("ms20_hp", "#sallen_key_hp"),
    ("moog", "#ladder24"),
    ("moog_4p", "#ladder24"),
    ("moog_3p", "#ladder18"),
    ("moog_2p", "#ladder12"),
    ("tb303", "#diode"),
    ("dx7", "#epiano"),
    ("cs80", "#synth_brass"),
    ("obxa", "#synth_brass"),
    ("prophet", "#synth_brass"),
    ("juno", "#synth_brass"),
];

/// Looks up the canonical descriptive `#tag` replacement for a removed brand tag (`ML.98`).
#[must_use]
pub fn removed_brand_tag_replacement(clean_lower: &str) -> Option<&'static str> {
    REMOVED_BRAND_TAG_SPELLINGS
        .iter()
        .find(|&&(legacy, _)| legacy == clean_lower)
        .map(|&(_, canonical)| canonical)
}

#[must_use]
pub fn is_zero_arg_property_macro(prop: &str) -> bool {
    MACRO_FOUR.contains(&prop)
        || MACRO_OFFBEATS.contains(&prop)
        || MACRO_SIXTEENTHS.contains(&prop)
        || MACRO_EIGHTHS.contains(&prop)
        || MACRO_CONTROL.contains(&prop)
        || MACRO_MELODIC.contains(&prop)
        || MACRO_PUNCH_IN.contains(&prop)
}
