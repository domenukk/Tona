//! ROOT C adversarial stress tests — `challenger_rootc_r1_1`.
//!
//! Empirically verifies the `hot_reload_quantized` NodeId-remap fix
//! (`remap_persisted_node_ids`, runtime/mod.rs) across many scenarios: varied
//! graphs / instruments / node counts, multiple `quantize_bars` values, notes
//! before AND after the swap beat, in-flight voice + DSP-tail preservation,
//! node-set changes (add/remove/rename), reused interpose nodes, and multiple
//! CONSECUTIVE quantized swaps (A->B->C...). Every default `compile()` path
//! interposes the M2 default mix/master chain (`__automix` -> `__auto_reverb` /
//! `__auto_delay` -> out), so these all exercise the interpose-active path
//! where the pre-fix bug produced SILENCE.
//!
//! These tests add NO implementation code; they only drive the public
//! `AudioRuntime` API and assert audio (peak/energy) is produced and finite.

use std::collections::HashSet;

use tonalang::{compile, runtime::AudioRuntime};

const SR: f32 = 44100.0;
/// Non-silence threshold for a merged post-swap window (mirrors CRDT E2E).
const THRESH: f32 = 0.01;
/// Weaker threshold for an initial in-flight voice.
const VOICE_THRESH: f32 = 0.001;

fn cg(script: &str) -> tonalang::types::CompiledGraph {
    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "script must compile cleanly, diagnostics: {:?}",
        res.diagnostics
    );
    res.graph.expect("compiled graph")
}

fn peak(s: &[f32]) -> f32 {
    s.iter().fold(0.0_f32, |m, &x| m.max(x.abs()))
}

fn all_finite(l: &[f32], r: &[f32]) -> bool {
    l.iter().chain(r.iter()).all(|s| s.is_finite())
}

fn render(rt: &mut AudioRuntime, frames: usize) -> (Vec<f32>, Vec<f32>) {
    let mut l = vec![0.0_f32; frames];
    let mut r = vec![0.0_f32; frames];
    rt.process(&mut l, &mut r);
    (l, r)
}

/// Render in blocks until `rt.current_beat >= target`, accumulating output.
fn render_to_beat(rt: &mut AudioRuntime, target: f64) -> (Vec<f32>, Vec<f32>) {
    let mut all_l = Vec::new();
    let mut all_r = Vec::new();
    let mut guard = 0;
    while rt.current_beat < target && guard < 4000 {
        let (l, r) = render(rt, 2048);
        all_l.extend_from_slice(&l);
        all_r.extend_from_slice(&r);
        guard += 1;
    }
    (all_l, all_r)
}

// ---------------------------------------------------------------------------
// Script corpus (all use forms proven valid in the existing test suite).
// ---------------------------------------------------------------------------

const A_KICK: &str = r"
bpm: 126
root: G2
scale: #minor
kick = Drum(#kick, punch: 0.9)
kick -> out
#intro 1bar {
    kick.four()
}
";

const B_KICK_HAT_STAB: &str = r"
bpm: 126
root: G2
scale: #minor
kick = Drum(#kick, punch: 0.9)
hat = Drum(#hat_closed)
stab = PolySynth(waveform: #saw, cutoff: 2.4khz)
kick -> out
hat -> out
stab -> out
#groove 1bar {
    kick.four()
    hat ([x x x x  x x x x] * 2).vel(0.6)
    stab [Gm7:2beats Ebmaj7:2beats].vel(0.7)
}
";

/// Synth-heavy graph A: bass + lead with long release (carries a decaying tail).
const A_SYNTHS: &str = r"
bpm: 120
root: C2
scale: #minor
bass = PolySynth(voices: 1, waveform: #saw, cutoff: 300hz, res: 0.5)
lead = PolySynth(voices: 4, waveform: #square, cutoff: 2khz, attack: 5ms, release: 600ms)
bass -> out
lead -> out
#a 1bar {
    bass [C2 C2 Eb2 G2]/4
    lead [Cm7:2beats Abmaj7:2beats].vel(0.7)
}
";

/// Synth graph B: keeps bass+lead, ADDS a pad (new node), different notes.
const B_SYNTHS_PLUS_PAD: &str = r"
bpm: 120
root: C2
scale: #minor
bass = PolySynth(voices: 1, waveform: #saw, cutoff: 300hz, res: 0.5)
lead = PolySynth(voices: 4, waveform: #square, cutoff: 2khz, attack: 5ms, release: 600ms)
pad = PolySynth(voices: 8, waveform: #triangle, cutoff: 900hz, attack: 100ms, release: 700ms)
bass -> out
lead -> out
pad -> out
#b 2bars {
    bass [C2 G2 Eb2 C2  G1 C2 Eb2 G2]/4
    lead [Fm7:1bar Cm7:1bar].vel(0.6)
    pad [<C3 Eb3 G3>:2bars]
}
";

/// Large graph: six instruments (kick, snare, hat, bass, lead, pad).
const A_SIX: &str = r"
bpm: 128
root: A1
scale: #minor
kick = Drum(#kick, punch: 0.9)
snare = Drum(#snare)
hat = Drum(#hat_closed)
bass = PolySynth(voices: 1, waveform: #square, cutoff: 500hz)
lead = PolySynth(voices: 4, waveform: #saw, cutoff: 2.2khz, release: 500ms)
pad = PolySynth(voices: 8, waveform: #triangle, cutoff: 800hz, release: 700ms)
kick -> out
snare -> out
hat -> out
bass -> out
lead -> out
pad -> out
#full 1bar {
    kick.four()
    snare [_ _ _ _  x _ _ _  _ _ _ _  x _ _ _]
    hat ([x x x x  x x x x] * 2).vel(0.5)
    bass [A1 A1 C2 E2]/4
    lead [Am7:2beats Fmaj7:2beats].vel(0.6)
    pad [<A2 C3 E3>:1bar]
}
";

/// Reduced graph: drops snare, hat, pad; keeps kick, bass, lead (node removal).
const B_THREE: &str = r"
bpm: 128
root: A1
scale: #minor
kick = Drum(#kick, punch: 0.9)
bass = PolySynth(voices: 1, waveform: #square, cutoff: 500hz)
lead = PolySynth(voices: 4, waveform: #saw, cutoff: 2.2khz, release: 500ms)
kick -> out
bass -> out
lead -> out
#reduced 2bars {
    kick [x _ _ _  x _ _ _  x _ _ _  x _ _ _] * 2
    bass [A1 C2 E2 A1  C2 E2 G1 A1]/4
    lead [Am7:1bar Dm7:1bar].vel(0.6)
}
";

/// Kick RENAMED to `boom`, plus a new synth; events span past beat 4.
const B_RENAMED: &str = r"
bpm: 126
root: G2
scale: #minor
boom = Drum(#kick, punch: 0.9)
zap = PolySynth(waveform: #saw, cutoff: 1.8khz, release: 300ms)
boom -> out
zap -> out
#renamed 2bars {
    boom [x _ _ _  x _ _ _  x _ _ _  x _ _ _] * 2
    zap [Gm7:1bar Cm7:1bar].vel(0.6)
}
";

// ---------------------------------------------------------------------------
// 1 + 6. Quantized swap produces AUDIO (interpose active) across varied graphs
//        and quantize_bars values (carried in-flight voice), plus quantize=0.
// ---------------------------------------------------------------------------

/// Drives one swap and returns the peak of the immediate post-swap window.
fn swap_and_peak(a: &str, b: &str, q: f64) -> f32 {
    let ga = cg(a);
    let gb = cg(b);
    let mut rt = AudioRuntime::new(SR);
    rt.load_graph(ga, false);
    rt.play();

    let (pl, _pr) = render(&mut rt, 1024);
    let pa = peak(&pl);
    assert!(
        pa > VOICE_THRESH,
        "graph A must produce a pre-swap voice: {pa}"
    );

    rt.hot_reload_quantized(gb, q);
    let (ml, mr) = render(&mut rt, 2048);
    assert!(
        all_finite(&ml, &mr),
        "post-swap output must be finite (q={q})"
    );
    peak(&ml)
}

#[test]
fn quantized_swap_produces_audio_varied_graphs_and_quantize_values() {
    // (label, script_a, script_b)
    let pairs: &[(&str, &str, &str)] = &[
        ("kick->kick+hat+stab", A_KICK, B_KICK_HAT_STAB),
        ("synths->synths+pad", A_SYNTHS, B_SYNTHS_PLUS_PAD),
        ("six->three(removals)", A_SIX, B_THREE),
    ];
    // Multiple bar-quantization values; all should carry the in-flight voice
    // through the immediate post-swap window with the interpose active.
    let quantizes: &[f64] = &[0.5, 1.0, 2.0, 4.0];

    for (label, a, b) in pairs {
        for &q in quantizes {
            let p = swap_and_peak(a, b, q);
            eprintln!("[SCENARIO] varied-graph swap [{label} q={q}] post-swap peak = {p}");
            assert!(
                p > THRESH,
                "[{label} q={q}] quantized swap must preserve the in-flight voice \
                 (interpose active); got silence/low energy: {p}"
            );
        }
    }
}

#[test]
fn immediate_swap_quantize_zero_produces_audio_varied_graphs() {
    let pairs: &[(&str, &str, &str)] = &[
        ("kick->kick+hat+stab", A_KICK, B_KICK_HAT_STAB),
        ("synths->synths+pad", A_SYNTHS, B_SYNTHS_PLUS_PAD),
        ("six->three", A_SIX, B_THREE),
    ];
    for (label, a, b) in pairs {
        let p = swap_and_peak(a, b, 0.0);
        eprintln!("[SCENARIO] immediate swap [{label} q=0.0] post-swap peak = {p}");
        assert!(
            p > THRESH,
            "[{label} q=0.0] immediate swap must produce sound: {p}"
        );
    }
}

// ---------------------------------------------------------------------------
// 1. Notes placed AFTER the swap beat must fire and produce audio.
// ---------------------------------------------------------------------------

#[test]
fn quantized_swap_new_events_after_swap_beat_produce_audio() {
    let ga = cg(A_KICK);
    let gb = cg(B_SYNTHS_PLUS_PAD); // 8-beat section; events at beats 0..7
    let mut rt = AudioRuntime::new(SR);
    rt.load_graph(ga, false);
    rt.play();
    let (pre_l, pre_r) = render(&mut rt, 1024);
    assert_eq!(pre_l.len(), pre_r.len());

    // q=1.0 -> next swap beat = 4.0; graph_b events at beats >= 4 are retained.
    rt.hot_reload_quantized(gb, 1.0);

    // Render past beat 4 into the region where NEW graph_b events fire.
    let (l, r) = render_to_beat(&mut rt, 6.0);
    assert!(
        all_finite(&l, &r),
        "output must be finite while crossing the swap beat"
    );

    // Look at the tail portion (well after beat 4) — it must contain new-event audio.
    let tail_start = l.len().saturating_sub(l.len() / 3);
    let tail_peak = peak(&l[tail_start..]);
    eprintln!("[SCENARIO] notes-after-swap-beat tail peak = {tail_peak}");
    assert!(
        tail_peak > THRESH,
        "notes after the swap beat must produce audio post-swap; tail peak: {tail_peak}"
    );
}

// ---------------------------------------------------------------------------
// 2. Preservation semantics: in-flight voice carries + decays; master output
//    continuous & finite; DSP interpose nodes preserved.
// ---------------------------------------------------------------------------

#[test]
fn in_flight_voice_carries_and_decays_across_quantized_swap() {
    // Graph A: long-release lead chord = an in-flight, decaying voice.
    let ga = cg(A_SYNTHS);
    // Graph B: keeps bass+lead, adds pad, but with q=1.0 no B event fires before
    // beat 4, so any energy in the immediate window is the CARRIED voice/tail.
    let gb = cg(B_SYNTHS_PLUS_PAD);

    let mut rt = AudioRuntime::new(SR);
    rt.load_graph(ga, false);
    rt.play();
    let (pl, _pr) = render(&mut rt, 2048);
    assert!(
        peak(&pl) > VOICE_THRESH,
        "graph A must establish an in-flight voice"
    );

    rt.hot_reload_quantized(gb, 1.0);

    // Two consecutive windows immediately after the swap (both before beat 4).
    let (w1l, w1r) = render(&mut rt, 8192);
    let (w2l, w2r) = render(&mut rt, 8192);
    assert!(
        all_finite(&w1l, &w1r) && all_finite(&w2l, &w2r),
        "carried audio must be finite"
    );

    let p1 = peak(&w1l);
    let p2 = peak(&w2l);
    eprintln!("[SCENARIO] carried-voice decay: window1 peak = {p1}, window2 peak = {p2}");
    assert!(
        p1 > THRESH,
        "carried voice/DSP tail must be audible right after swap: {p1}"
    );
    // A carried voice with NO new note should be decaying (not growing without bound).
    assert!(
        p2 <= p1 * 4.0 + 0.05,
        "carried tail must not explode/click after swap: p1={p1} p2={p2}"
    );
}

// ---------------------------------------------------------------------------
// 3. Node-set changes: removal (no panic, audio, master id stable) & rename.
// ---------------------------------------------------------------------------

#[test]
fn node_removal_across_swap_no_panic_audio_and_stable_master() {
    let ga = cg(A_SIX);
    let gb = cg(B_THREE); // removes snare, hat, pad
    let mut rt = AudioRuntime::new(SR);
    rt.load_graph(ga, false);
    rt.play();

    let master_before = *rt.name_to_node_id.get("out").expect("master present");
    assert!(
        rt.name_to_node_id.contains_key("snare"),
        "snare present in graph A"
    );
    let (pre_l, pre_r) = render(&mut rt, 1024);
    assert_eq!(pre_l.len(), pre_r.len());

    rt.hot_reload_quantized(gb, 1.0);

    let master_after = *rt
        .name_to_node_id
        .get("out")
        .expect("master present after swap");
    assert_eq!(
        master_before, master_after,
        "master id must be stable across removal swap"
    );
    // Removed nodes must be gone from the name map (no duplication).
    assert!(
        !rt.name_to_node_id.contains_key("snare"),
        "removed snare must drop from name map"
    );
    assert!(
        !rt.name_to_node_id.contains_key("pad"),
        "removed pad must drop from name map"
    );

    let (l, r) = render(&mut rt, 2048);
    assert!(all_finite(&l, &r), "output finite after removal swap");
    eprintln!("[SCENARIO] node-removal swap post-swap peak = {}", peak(&l));
    assert!(
        peak(&l) > THRESH,
        "carried voice must survive a removal swap: {}",
        peak(&l)
    );
}

#[test]
fn renamed_node_across_swap_no_panic_new_id_and_audio() {
    let ga = cg(A_KICK);
    let gb = cg(B_RENAMED); // kick -> boom (rename) + new zap
    let mut rt = AudioRuntime::new(SR);
    rt.load_graph(ga, false);
    rt.play();

    let kick_id = *rt.name_to_node_id.get("kick").expect("kick present");
    let old_ids: HashSet<_> = rt.name_to_node_id.values().copied().collect();
    let (pre_l, pre_r) = render(&mut rt, 1024);
    assert_eq!(pre_l.len(), pre_r.len());

    rt.hot_reload_quantized(gb, 1.0);

    // The renamed instrument is treated as a NEW node (fresh id, name-scoped voice).
    assert!(
        !rt.name_to_node_id.contains_key("kick"),
        "old name 'kick' gone after rename"
    );
    let boom_id = *rt
        .name_to_node_id
        .get("boom")
        .expect("renamed 'boom' present");
    assert_ne!(
        boom_id, kick_id,
        "renamed node must get a fresh id, not the old kick id"
    );
    assert!(
        !old_ids.contains(&boom_id),
        "renamed node id must be genuinely new"
    );

    // Render past the swap beat so boom's events fire -> audio (no panic).
    let (l, r) = render_to_beat(&mut rt, 6.0);
    assert!(all_finite(&l, &r), "output finite after rename swap");
    let tail = peak(&l[l.len().saturating_sub(l.len() / 3)..]);
    assert!(
        tail > THRESH,
        "renamed instrument's new events must produce audio: {tail}"
    );
}

// ---------------------------------------------------------------------------
// 4. Multiple CONSECUTIVE quantized swaps (A->B->C...) — ids stable for
//    persisted names, audio after each, no leak/duplication.
// ---------------------------------------------------------------------------

#[test]
fn consecutive_quantized_swaps_keep_persisted_ids_and_audio() {
    let mut rt = AudioRuntime::new(SR);
    rt.load_graph(cg(A_KICK), false);
    rt.play();
    let (pre_l, pre_r) = render(&mut rt, 1024);
    assert_eq!(pre_l.len(), pre_r.len());

    let kick0 = *rt.name_to_node_id.get("kick").expect("kick");
    let master0 = *rt.name_to_node_id.get("out").expect("master");

    // A -> B (kick persists; hat+stab added)
    rt.hot_reload_quantized(cg(B_KICK_HAT_STAB), 1.0);
    let (l1, r1) = render(&mut rt, 2048);
    eprintln!("[SCENARIO] consecutive A->B peak = {}", peak(&l1));
    assert!(
        all_finite(&l1, &r1) && peak(&l1) > THRESH,
        "audio after A->B: {}",
        peak(&l1)
    );
    assert_eq!(
        *rt.name_to_node_id.get("kick").unwrap(),
        kick0,
        "kick id stable A->B"
    );
    assert_eq!(
        *rt.name_to_node_id.get("out").unwrap(),
        master0,
        "master id stable A->B"
    );

    // B -> C (kick still persists; back to kick-only)
    rt.hot_reload_quantized(cg(A_KICK), 1.0);
    let (l2, r2) = render(&mut rt, 2048);
    eprintln!("[SCENARIO] consecutive B->C peak = {}", peak(&l2));
    assert!(
        all_finite(&l2, &r2) && peak(&l2) > THRESH,
        "audio after B->C: {}",
        peak(&l2)
    );
    assert_eq!(
        *rt.name_to_node_id.get("kick").unwrap(),
        kick0,
        "kick id stable B->C"
    );
    assert_eq!(
        *rt.name_to_node_id.get("out").unwrap(),
        master0,
        "master id stable B->C"
    );

    // C -> D (add hat+stab again)
    rt.hot_reload_quantized(cg(B_KICK_HAT_STAB), 1.0);
    let (l3, r3) = render(&mut rt, 2048);
    eprintln!("[SCENARIO] consecutive C->D peak = {}", peak(&l3));
    assert!(
        all_finite(&l3, &r3) && peak(&l3) > THRESH,
        "audio after C->D: {}",
        peak(&l3)
    );
    assert_eq!(
        *rt.name_to_node_id.get("kick").unwrap(),
        kick0,
        "kick id stable C->D"
    );
    assert_eq!(
        *rt.name_to_node_id.get("out").unwrap(),
        master0,
        "master id stable C->D"
    );
}

#[test]
fn many_consecutive_swaps_no_name_map_leak() {
    let mut rt = AudioRuntime::new(SR);
    rt.load_graph(cg(A_KICK), false);
    rt.play();
    let (pre_l, pre_r) = render(&mut rt, 1024);
    assert_eq!(pre_l.len(), pre_r.len());

    let master0 = *rt.name_to_node_id.get("out").expect("master");

    // Alternate A/B ten times; the name map must stay bounded (no duplicate
    // accumulation) and master must remain stable throughout.
    for i in 0..10 {
        let g = if i % 2 == 0 {
            cg(B_KICK_HAT_STAB)
        } else {
            cg(A_KICK)
        };
        rt.hot_reload_quantized(g, 1.0);
        let (l, r) = render(&mut rt, 1024);
        assert!(all_finite(&l, &r), "finite at swap {i}");
        assert_eq!(
            *rt.name_to_node_id.get("out").unwrap(),
            master0,
            "master id stable at swap {i}"
        );
        // Name map should never exceed the largest graph's node count by much.
        assert!(
            rt.name_to_node_id.len() <= 16,
            "name map leaked entries at swap {i}: {}",
            rt.name_to_node_id.len()
        );
    }
    // End on B so kick+hat+stab present, and confirm final audio.
    rt.hot_reload_quantized(cg(B_KICK_HAT_STAB), 1.0);
    let (l, _r) = render(&mut rt, 2048);
    assert!(
        peak(&l) > VOICE_THRESH,
        "final swap must still produce audio: {}",
        peak(&l)
    );
}
