//! `M40.8` Single-Pass Batched Multi-Clip Lens Mutations, 24-Track / 64-Bar Latency SLA,
//! Waveform Pyramid Memoization, & Zero-Allocation Real-Time Audio Proof.

use std::{
    alloc::{GlobalAlloc, Layout, System},
    cell::Cell,
    fmt::Write as _,
    sync::atomic::{AtomicBool, Ordering},
    time::Instant,
};

use tonalang::{
    compile,
    ffi_clip_derivation::{
        CompactClipWaveformPyramid, extract_all_tracks_clips_from_source_with_samples,
    },
    formatter::format_script,
    lens::{
        compile_cached_arc, extract_document_lens, extract_document_lens_arc,
        mix::{
            TrackMixMutation, set_track_phase_invert_in_source, set_track_send_pre_fader_in_source,
            update_mix_row,
        },
        workspace::{
            BatchedClipMutationSpec, SongClipMutation, apply_batched_song_clip_mutations_to_source,
            apply_song_clip_mutation_to_source, consolidate_track_clips_in_source,
        },
    },
    runtime::{
        AudioRuntime, PunchInFxKind, SampleBuffer,
        live_control::{LiveSessionLauncher, MasterPunchInFxProcessor},
        mixer_ext::load_graph_with_source_mix_extensions,
    },
    types::constants::SEVERITY_ERROR,
};

struct ThreadCountingAllocator;

std::thread_local! {
    static TRACK_RT_ALLOCS: Cell<bool> = const { Cell::new(false) };
    static RT_ALLOC_COUNT: Cell<usize> = const { Cell::new(0) };
}

static ALLOC_GATE_ENABLED: AtomicBool = AtomicBool::new(false);

// SAFETY: Delegates directly to `std::alloc::System` while incrementing a thread-local counter
// only on threads that explicitly opted into RT allocation tracking.
unsafe impl GlobalAlloc for ThreadCountingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if ALLOC_GATE_ENABLED.load(Ordering::Relaxed) {
            TRACK_RT_ALLOCS.with(|flag| {
                if flag.get() {
                    RT_ALLOC_COUNT.with(|c| c.set(c.get().saturating_add(1)));
                }
            });
        }
        // SAFETY: Forwarded verbatim to `System::alloc`.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: Forwarded verbatim to `System::dealloc`.
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static GLOBAL_ALLOC: ThreadCountingAllocator = ThreadCountingAllocator;

fn measure_rt_allocations<F: FnOnce()>(f: F) -> usize {
    ALLOC_GATE_ENABLED.store(true, Ordering::SeqCst);
    RT_ALLOC_COUNT.with(|c| c.set(0));
    TRACK_RT_ALLOCS.with(|flag| flag.set(true));
    f();
    TRACK_RT_ALLOCS.with(|flag| flag.set(false));
    RT_ALLOC_COUNT.with(Cell::get)
}

const TRACK_COUNT_24: usize = 24;
const SINGLE_PASS_LATENCY_BUDGET_MS: f64 = if cfg!(debug_assertions) { 120.0 } else { 25.0 };
const RELEASE_TARGET_BUDGET_MS: f64 = 25.0;

/// Builds a realistic 24-track / 64-bar multi-section electronic & live-instrument arrangement.
fn build_24_track_64_bar_session() -> (String, Vec<String>) {
    let mut src = String::from("bpm: 128\nmeter: 4/4\nroot: C3\nscale: #minor\n\n");
    let mut track_names = Vec::with_capacity(TRACK_COUNT_24);

    let drum_specs = [
        ("kick_main", "Drum(#kick, decay: 240ms).compress(ratio: 4)"),
        ("sub_kick", "Drum(#kick, decay: 310ms).lpf(cutoff: 120hz)"),
        ("snare_top", "Drum(#snare, decay: 180ms).eq(high_gain: 2db)"),
        ("clap_wide", "Drum(#clap, decay: 210ms).reverb(mix: 0.18)"),
        ("hat_closed", "Drum(#hat, decay: 65ms).hpf(cutoff: 4500hz)"),
        (
            "hat_open",
            "Drum(#open_hat, decay: 260ms).hpf(cutoff: 3200hz)",
        ),
        (
            "perc_rim",
            "Drum(#snare, decay: 90ms).delay(time: 3/16, mix: 0.2)",
        ),
        ("shaker_top", "Drum(#hat, decay: 55ms).hpf(cutoff: 6000hz)"),
    ];
    for (name, ctor) in drum_specs {
        writeln!(src, "{name} = {ctor}").expect("write drum");
        track_names.push(String::from(name));
    }

    for idx in 0..12_usize {
        let name = format!("synth_{idx:02}");
        let cutoff = 650 + idx * 180;
        let wave = if idx % 3 == 0 {
            "Saw"
        } else if idx % 3 == 1 {
            "Square"
        } else {
            "Triangle"
        };
        writeln!(
            src,
            "{name} = {wave}(cutoff: {cutoff}hz, res: 0.25).lpf(cutoff: {}hz).reverb(mix: 0.15)",
            cutoff + 400
        )
        .expect("write synth");
        track_names.push(name);
    }

    for idx in 0..4_usize {
        let name = format!("stem_{idx:02}");
        writeln!(src, "{name} = Audio()").expect("write stem");
        track_names.push(name);
    }

    let sections = [
        ("intro", 8_u32),
        ("build", 8),
        ("drop_a", 16),
        ("breakdown", 8),
        ("drop_b", 16),
        ("outro", 8),
    ];
    for (sec_name, bars) in sections {
        writeln!(src, "\n#{sec_name} {bars}bars {{").expect("write section");
        src.push_str("    kick_main [x _ _ _ x _ _ _ x _ _ _ x _ _ _]\n");
        src.push_str("    sub_kick [x _ _ _ _ _ _ _ x _ _ _ _ _ _ _]\n");
        src.push_str("    snare_top [_ _ _ _ x _ _ _ _ _ _ _ x _ _ _]\n");
        src.push_str("    clap_wide [_ _ _ _ x _ _ _ _ _ _ _ x _ _ _]\n");
        src.push_str("    hat_closed [_ _ x _ _ _ x _ _ _ x _ _ _ x _]\n");
        src.push_str("    hat_open [_ _ _ _ _ _ x _ _ _ _ _ _ _ x _]\n");
        src.push_str("    perc_rim [_ x _ _ _ _ _ x _ x _ _ _ _ _ _]\n");
        src.push_str("    shaker_top [x x x x x x x x x x x x x x x x]\n");
        for idx in 0..12_usize {
            writeln!(src, "    synth_{idx:02} [C3 _ Eb3 _ G3 _ Bb3 _]")
                .expect("write synth pattern");
        }
        src.push_str("}\n");
    }

    src.push_str("\nmix {\n");
    for name in &track_names {
        writeln!(src, "    {name}: -6db").expect("write mix");
    }
    src.push_str("    master: 0db\n}\n");

    // Explicit 64-bar `song { }` with named clips across synth and audio stem tracks.
    src.push_str("\nsong {\n    loop 1..65\n");
    let mut bar_cursor = 1_u32;
    for (sec_name, bars) in sections {
        writeln!(src, "    #{sec_name} at: {bar_cursor}").expect("write song sec");
        bar_cursor += bars;
    }
    for idx in 0..12_usize {
        let name = format!("synth_{idx:02}");
        let clip_a = format!("{name}_c1");
        let clip_b = format!("{name}_c2");
        writeln!(src, "    {name} 9 #build dur: 4bars name: \"{clip_a}\"").expect("write clip a");
        writeln!(src, "    {name} 25 #drop_a dur: 8bars name: \"{clip_b}\"").expect("write clip b");
    }
    for idx in 0..4_usize {
        let name = format!("stem_{idx:02}");
        writeln!(
            src,
            "    {name} 17 \"samples/stem_{idx:02}.wav\" dur: 8bars name: \"{name}_take\""
        )
        .expect("write stem take");
    }
    src.push_str("}\n");

    assert_eq!(track_names.len(), TRACK_COUNT_24);
    (src, track_names)
}

#[test]
fn m40_8_batched_multiclip_move_trim_paste_and_delete_match_sequential_and_format_cleanly() {
    let (session_src, _) = build_24_track_64_bar_session();
    let base_lens = extract_document_lens(&session_src);

    // 1. Batched 12-clip Move (+2 bars across 12 independent synth tracks) in ONE pass.
    let move_specs: Vec<BatchedClipMutationSpec> = (0..12_usize)
        .map(|idx| {
            let track = format!("synth_{idx:02}");
            let cid = format!("{track}_c1");
            BatchedClipMutationSpec::new(
                track,
                cid,
                SongClipMutation::Move {
                    new_start_bar: 11.0,
                    target_track_id: None,
                },
            )
        })
        .collect();

    let t0 = Instant::now();
    let moved =
        apply_batched_song_clip_mutations_to_source(&session_src, &move_specs, &base_lens, false)
            .expect("single-pass 12-clip move succeeds");
    let move_ms = t0.elapsed().as_secs_f64() * 1_000.0;
    assert_eq!(moved.applied_count, 12);
    assert_eq!(moved.skipped_count, 0);
    assert_eq!(
        format_script(&moved.new_source),
        moved.new_source,
        "batched move output must be format-idempotent"
    );

    // Verify exact AST parity with 12 sequential mutations (while running orders of magnitude faster).
    let mut seq_src = session_src;
    for spec in &move_specs {
        let l = extract_document_lens(&seq_src);
        let (next, _) = apply_song_clip_mutation_to_source(
            &seq_src,
            &spec.track_id,
            &spec.clip_id,
            &spec.mutation,
            &l,
        )
        .expect("sequential move succeeds");
        seq_src = next;
    }
    assert_eq!(
        moved.new_source, seq_src,
        "single-pass batched 12-clip move must produce byte-identical Tona to sequential moves"
    );
    assert!(
        move_ms < SINGLE_PASS_LATENCY_BUDGET_MS,
        "12-clip batched move exceeded budget ({move_ms:.2} ms >= {SINGLE_PASS_LATENCY_BUDGET_MS:.1} ms; release target < {RELEASE_TARGET_BUDGET_MS:.1} ms)"
    );

    // 2. Batched 12-clip Trim + Batched 12-clip Paste + Batched 12-clip Delete.
    let trim_specs: Vec<BatchedClipMutationSpec> = (0..12_usize)
        .map(|idx| {
            let track = format!("synth_{idx:02}");
            let cid = format!("{track}_c2");
            BatchedClipMutationSpec::new(
                track,
                cid,
                SongClipMutation::Trim {
                    new_start_bar: 25.0,
                    new_length_bars: 6.0,
                },
            )
        })
        .collect();
    let t_trim = Instant::now();
    let trimmed = apply_batched_song_clip_mutations_to_source(
        &moved.new_source,
        &trim_specs,
        &base_lens,
        false,
    )
    .expect("single-pass 12-clip trim succeeds");
    let trim_ms = t_trim.elapsed().as_secs_f64() * 1_000.0;
    assert_eq!(trimmed.applied_count, 12);
    assert!(
        trim_ms < SINGLE_PASS_LATENCY_BUDGET_MS,
        "trim_ms={trim_ms:.2}"
    );

    let paste_specs: Vec<BatchedClipMutationSpec> = (0..12_usize)
        .map(|idx| {
            let track = format!("synth_{idx:02}");
            let cid = format!("{track}_c1");
            BatchedClipMutationSpec::new(
                track,
                cid,
                SongClipMutation::Paste {
                    new_start_bar: Some(49.0),
                    target_track_id: None,
                },
            )
        })
        .collect();
    let t_paste = Instant::now();
    let pasted = apply_batched_song_clip_mutations_to_source(
        &trimmed.new_source,
        &paste_specs,
        &base_lens,
        false,
    )
    .expect("single-pass 12-clip paste succeeds");
    let paste_ms = t_paste.elapsed().as_secs_f64() * 1_000.0;
    assert_eq!(pasted.applied_count, 12);
    assert!(
        paste_ms < SINGLE_PASS_LATENCY_BUDGET_MS,
        "paste_ms={paste_ms:.2}"
    );

    let delete_specs: Vec<BatchedClipMutationSpec> = (0..12_usize)
        .map(|idx| {
            let track = format!("synth_{idx:02}");
            let cid = format!("{track}_c2");
            BatchedClipMutationSpec::new(track, cid, SongClipMutation::Delete)
        })
        .collect();
    let t_del = Instant::now();
    let deleted = apply_batched_song_clip_mutations_to_source(
        &pasted.new_source,
        &delete_specs,
        &base_lens,
        false,
    )
    .expect("single-pass 12-clip delete succeeds");
    let del_ms = t_del.elapsed().as_secs_f64() * 1_000.0;
    assert_eq!(deleted.applied_count, 12);
    assert!(del_ms < SINGLE_PASS_LATENCY_BUDGET_MS, "del_ms={del_ms:.2}");
    for idx in 0..12_usize {
        assert!(!deleted.new_source.contains(&format!("synth_{idx:02}_c2")));
        assert!(deleted.new_source.contains(&format!("synth_{idx:02}_c1")));
    }

    let final_compile = compile_cached_arc(&deleted.new_source);
    let errors: Vec<_> = final_compile
        .diagnostics
        .iter()
        .filter(|d| d.severity == SEVERITY_ERROR && !d.message.contains("stem_"))
        .collect();
    assert_eq!(errors, Vec::<&tonalang::types::Diagnostic>::new());
}

#[test]
fn m40_8_same_track_adjacent_batch_move_and_single_pass_consolidate_preserve_all_siblings() {
    let mut adj_src = String::from(
        "bpm: 128\nmeter: 4/4\nsyn_00 = Saw(cutoff: 900hz)\n\n#intro 4bars {\n    syn_00 [C3 E3 G3 B3]\n}\n\n#drop 4bars {\n    syn_00 [G3 Bb3 D4 F4]\n}\n\nsong {\n    loop 1..65\n    #intro\n    syn_00 1 _ dur: 64bars\n",
    );
    for i in 0..6_u32 {
        let bar = 5 + i * 4;
        let sec = if i % 2 == 0 { "#intro" } else { "#drop" };
        writeln!(
            adj_src,
            "    syn_00 {bar} {sec} dur: 4bars name: \"seg_{i}\""
        )
        .expect("row");
    }
    adj_src.push_str("}\n");
    let adj_src = format_script(&adj_src);
    let adj_lens = extract_document_lens(&adj_src);

    // Shift 6 abutting 4-bar clips right by +4 bars (each onto its right neighbor's prior span).
    let right_specs: Vec<BatchedClipMutationSpec> = (0..6_u32)
        .map(|i| {
            BatchedClipMutationSpec::new(
                "syn_00",
                format!("seg_{i}"),
                SongClipMutation::Move {
                    new_start_bar: f64::from(9 + i * 4),
                    target_track_id: None,
                },
            )
        })
        .collect();
    let shifted_right =
        apply_batched_song_clip_mutations_to_source(&adj_src, &right_specs, &adj_lens, false)
            .expect("adjacent right shift must not clobber later batch siblings");
    assert_eq!(shifted_right.applied_count, 6);
    assert_eq!(shifted_right.skipped_count, 0);
    for i in 0..6_u32 {
        assert!(
            shifted_right.new_source.contains(&format!("\"seg_{i}\"")),
            "missing seg_{i} after right shift:\n{}",
            shifted_right.new_source
        );
    }

    // Shift all 6 back left by -4 bars in REVERSE order (5..=0) to prove order-independence.
    let right_lens = extract_document_lens(&shifted_right.new_source);
    let left_specs: Vec<BatchedClipMutationSpec> = (0..6_u32)
        .rev()
        .map(|i| {
            BatchedClipMutationSpec::new(
                "syn_00",
                format!("seg_{i}"),
                SongClipMutation::Move {
                    new_start_bar: f64::from(5 + i * 4),
                    target_track_id: None,
                },
            )
        })
        .collect();
    let shifted_left = apply_batched_song_clip_mutations_to_source(
        &shifted_right.new_source,
        &left_specs,
        &right_lens,
        false,
    )
    .expect("reverse-order left shift must not shadow earlier rows");
    assert_eq!(shifted_left.applied_count, 6);
    assert_eq!(shifted_left.skipped_count, 0);
    assert_eq!(shifted_left.new_source, adj_src);

    // Single-pass heterogeneous MIDI consolidate across all 6 clips (#intro + #drop) within budget.
    let ids: Vec<String> = (0..6_u32).map(|i| format!("seg_{i}")).collect();
    assert!(compile_cached_arc(&adj_src).graph.is_some());
    let t_cons = Instant::now();
    let consolidated =
        consolidate_track_clips_in_source(&adj_src, "syn_00", &ids, None, None, &adj_lens)
            .expect("single-pass heterogeneous consolidate succeeds");
    let cons_ms = t_cons.elapsed().as_secs_f64() * 1_000.0;
    assert!(
        consolidated.contains("#syn_00_consolidated 24bars"),
        "expected 24-bar consolidated section:\n{consolidated}"
    );
    for i in 0..6_u32 {
        assert!(!consolidated.contains(&format!("\"seg_{i}\"")));
    }
    assert!(
        cons_ms < SINGLE_PASS_LATENCY_BUDGET_MS,
        "single-pass consolidate exceeded budget: {cons_ms:.2} ms"
    );
    let inc_cons_lens = extract_document_lens_arc(&consolidated);
    let full_cons_lens = tonalang::lens::extract_document_lens_with_compile_result(
        &consolidated,
        &compile(&consolidated),
    );
    assert!(
        inc_cons_lens
            .melodic_sequences
            .iter()
            .any(|m| m.section_name == "syn_00_consolidated"),
        "incremental tail lens must extract melodic_sequences from appended #syn_00_consolidated"
    );
    assert_eq!(
        *inc_cons_lens, full_cons_lens,
        "incremental tail lens must match full TonaDocumentLens 1:1 on consolidated melodic section"
    );

    // Also verify appended drum-section consolidation preserves 1:1 `drum_patterns` & `sections` parity.
    let drum_src = format_script(
        "bpm: 128\nmeter: 4/4\nkick_00 = Drum(#kick, decay: 200ms)\n\n#intro 2bars {\n    kick_00 [x _ _ _ x _ _ _]\n}\n\n#drop 2bars {\n    kick_00 [x _ x _ x _ x _]\n}\n\nsong {\n    loop 1..17\n    #intro\n    kick_00 5 #intro dur: 2bars name: \"dk_0\"\n    kick_00 7 #drop dur: 2bars name: \"dk_1\"\n}\n",
    );
    let drum_base_lens = extract_document_lens_arc(&drum_src);
    let drum_ids = vec![String::from("dk_0"), String::from("dk_1")];
    let drum_cons = consolidate_track_clips_in_source(
        &drum_src,
        "kick_00",
        &drum_ids,
        None,
        None,
        &drum_base_lens,
    )
    .expect("drum consolidate succeeds");
    let inc_drum_lens = extract_document_lens_arc(&drum_cons);
    let full_drum_lens =
        tonalang::lens::extract_document_lens_with_compile_result(&drum_cons, &compile(&drum_cons));
    assert!(
        inc_drum_lens
            .drum_patterns
            .iter()
            .any(|d| d.section_name == "kick_00_consolidated"),
        "incremental tail lens must extract drum_patterns from appended #kick_00_consolidated"
    );
    assert_eq!(
        *inc_drum_lens, full_drum_lens,
        "incremental tail lens must match full TonaDocumentLens 1:1 on consolidated drum section"
    );
}

#[test]
fn m40_8_incremental_bpm_and_song_compilers_preserve_exact_fx_ids_shared_patterns_and_tempo_sync() {
    // 1. B4 proof: tempo-synced `.delay(time: 3/16)`, `.strum()`, and `__auto_delay` match `compile` bit-for-bit on BPM change.
    let bpm_src_128 = "\
bpm: 128
meter: 4/4
rim = Drum(#snare, decay: 90ms).delay(time: 3/16, mix: 0.2)
keys = PolySynth(waveform: #saw, cutoff: 1200hz)
#main 2bars {
    rim [x _ _ x  _ _ x _]
    keys [<C4 E4 G4> _ <D4 F4 A4> _].strum()
}
song {
    #main
}
";
    assert!(compile_cached_arc(bpm_src_128).graph.is_some());
    let bpm_src_144 = bpm_src_128.replacen("bpm: 128", "bpm: 144", 1);
    let cached_144 = compile_cached_arc(&bpm_src_144);
    let full_144 = compile(&bpm_src_144);
    let cg = cached_144.graph.as_ref().expect("cached 144 graph");
    let fg = full_144.graph.as_ref().expect("full 144 graph");
    assert_eq!(cg.bpm, fg.bpm);
    assert_eq!(
        cg.nodes, fg.nodes,
        "tempo-synced delay node params must match full compile"
    );
    assert_eq!(
        cg.events, fg.events,
        ".strum() beat timings must match full compile"
    );

    // Also verify `__auto_delay` updates in place when `bpm:` changes on an invariant synth script.
    let auto_delay_120 = "bpm: 120\nlead = Saw(cutoff: 1000hz)\n#main 1bar {\n    lead [C4 E4 G4 B4]\n}\nsong {\n    #main\n}\n";
    assert!(compile_cached_arc(auto_delay_120).graph.is_some());
    let auto_delay_150 = auto_delay_120.replacen("bpm: 120", "bpm: 150", 1);
    let cached_ad = compile_cached_arc(&auto_delay_150);
    let full_ad = compile(&auto_delay_150);
    assert_eq!(
        cached_ad.graph.as_ref().expect("cached ad").nodes,
        full_ad.graph.as_ref().expect("full ad").nodes,
        "__auto_delay time param must rescale on incremental BPM update"
    );

    // 2. B5 proof: incremental song compile preserves `inline_counter` FX node IDs after earlier FX tracks,
    // shared `let pat = [...]` pattern bindings, and `SPAN_INDEX_ID_KEY` active source spans.
    let song_v1 = format_script(
        "\
bpm: 128
meter: 4/4
shared_arp = [C4 E4 G4 B4]
drum_00 = Drum(#kick, decay: 200ms).compress(ratio: 4)
drum_01 = Drum(#snare, decay: 180ms).lpf(cutoff: 4000hz)
syn_02 = Saw(cutoff: 900hz).lpf(cutoff: 1400hz).reverb(mix: 0.15)
mix {
    drum_00 -4db
    drum_01 -5db
    syn_02 -6db
    master 0db
}
#intro 2bars {
    drum_00 [x _ _ _ x _ _ _]
    drum_01 [_ _ x _ _ _ x _]
    syn_02 [C3 _ G3 _]
    syn_02.lpf(cutoff: 600hz -> 2200hz)
}
song {
    loop 1..9
    #intro
    syn_02 1 _ dur: 8bars
    syn_02 3 #intro dur: 2bars name: \"c1\"
    syn_02 7 shared_arp dur: 2bars name: \"c2\"
}
",
    );
    let v1_res = compile_cached_arc(&song_v1);
    assert!(
        v1_res.graph.is_some(),
        "song_v1 must compile cleanly: {:?}",
        v1_res.diagnostics
    );
    let song_v2 = song_v1.replace(
        "syn_02  7  shared_arp  dur: 2bars  name: \"c2\"",
        "syn_02  5  shared_arp  dur: 2bars  name: \"c2\"",
    );
    assert_ne!(
        song_v1, song_v2,
        "song_v2 must modify syn_02 row:\n{song_v1}"
    );
    let inc_song = compile_cached_arc(&song_v2);
    let full_song = compile(&song_v2);
    let ig = inc_song.graph.as_ref().expect("incremental song graph");
    let sg = full_song.graph.as_ref().expect("full song graph");
    assert_eq!(ig.nodes, sg.nodes);
    assert!(
        ig.events
            .iter()
            .all(|e| ig.nodes.contains_key(&e.target_id)),
        "incremental song compile must never emit orphan event target_ids"
    );
    assert_eq!(
        ig.events.len(),
        sg.events.len(),
        "incremental song compile event count (incl. shared_arp & sweep FX) must match full compile"
    );
    assert_eq!(
        ig.section_time_scales.len(),
        sg.section_time_scales.len(),
        "incremental song compile must populate cached active source spans index"
    );
    assert_eq!(
        ig.active_source_spans_at_beat(16.0),
        sg.active_source_spans_at_beat(16.0),
        "active_source_spans_at_beat must match full compile on moved shared_arp clip"
    );
}

#[test]
fn m40_8_24_track_64_bar_indexed_lens_arc_cache_and_memoized_waveform_pyramid_budget() {
    let (session_src, track_names) = build_24_track_64_bar_session();

    // Prime compile cache and verify zero-copy Arc cache + indexed single-pass lens extraction.
    let compiled = compile_cached_arc(&session_src);
    let first_lens = extract_document_lens_arc(&session_src);
    assert_eq!(first_lens.instruments.len(), TRACK_COUNT_24);
    assert_eq!(first_lens.device_chains.len(), TRACK_COUNT_24);
    assert_eq!(first_lens.eq_lenses.len(), TRACK_COUNT_24);

    let t_hit = Instant::now();
    let second_lens = extract_document_lens_arc(&session_src);
    let cache_hit_us = t_hit.elapsed().as_secs_f64() * 1_000_000.0;
    assert!(
        std::sync::Arc::ptr_eq(&first_lens, &second_lens),
        "extract_document_lens_arc must return zero-copy Arc hit on unchanged source"
    );
    assert!(
        cache_hit_us < 1_000.0,
        "Arc lens cache hit must be sub-millisecond, got {cache_hit_us:.1} us"
    );

    // Build 4 realistic stereo 48 kHz audio stems (4 seconds each = 384,000 floats per stem)
    // and verify memoized `CompactClipWaveformPyramid` + single-pass 24-track clip derivation.
    let mut sample_map = std::collections::HashMap::new();
    for idx in 0..4_usize {
        let freq = 110.0 + (idx as f32) * 55.0;
        let data: Vec<f32> = (0..(48_000 * 4 * 2))
            .map(|i| ((i as f32) * freq * core::f32::consts::TAU / 48_000.0).sin() * 0.5)
            .collect();
        sample_map.insert(
            format!("samples/stem_{idx:02}.wav"),
            SampleBuffer {
                data,
                sample_rate: 48_000.0,
                channels: 2,
                slices: Vec::new(),
            },
        );
    }
    let song_block = compiled.ast.as_ref().and_then(|prog| {
        prog.body.iter().find_map(|s| match s {
            tonalang::types::ast::Statement::Song(sb) => Some(sb),
            _ => None,
        })
    });

    // Warm pyramid cache once, then measure warm 24-track clip derivation (what runs on every edit).
    let warm = extract_all_tracks_clips_from_source_with_samples(
        &track_names,
        &session_src,
        &first_lens,
        compiled.graph.as_ref(),
        song_block,
        |k| sample_map.get(k),
    );
    assert_eq!(warm.len(), TRACK_COUNT_24);

    let t_derive = Instant::now();
    let derived = extract_all_tracks_clips_from_source_with_samples(
        &track_names,
        &session_src,
        &first_lens,
        compiled.graph.as_ref(),
        song_block,
        |k| sample_map.get(k),
    );
    let derive_ms = t_derive.elapsed().as_secs_f64() * 1_000.0;
    assert_eq!(derived.len(), TRACK_COUNT_24);
    let stem_0 = derived
        .iter()
        .find(|(t, _)| t == "stem_00")
        .expect("stem_00 derived");
    assert!(
        stem_0.1.iter().any(|c| c.waveform_pyramid.is_some()),
        "audio stem clip must carry real CompactClipWaveformPyramid"
    );
    assert!(
        derive_ms < SINGLE_PASS_LATENCY_BUDGET_MS,
        "24-track clip derivation with 4x 4s stereo stems took {derive_ms:.2} ms (budget < {SINGLE_PASS_LATENCY_BUDGET_MS:.1} ms)"
    );

    // Direct pyramid memoization check on a modified buffer ensures zero stale collision.
    let mut mutated_buf = sample_map.get("samples/stem_00.wav").expect("stem").clone();
    let p1 = CompactClipWaveformPyramid::from_sample_buffer(&mutated_buf);
    mutated_buf.data[0] = 0.99;
    let p2 = CompactClipWaveformPyramid::from_sample_buffer(&mutated_buf);
    assert_ne!(p1.detail_16[0].max_l, p2.detail_16[0].max_l);
}

#[test]
fn m40_8_rt_audio_process_mix_ext_session_launcher_and_punch_in_allocate_zero_bytes() {
    let base = "\
bpm: 128
send_1 = Amplifier(gain: 1.0)
a = Saw(cutoff: 1200hz)
b = Saw(cutoff: 1200hz)
#loop_a 2bars {
    a [C3 E3 G3 B3]
    b [C3 E3 G3 B3]
}
mix {
    a: -6db
    b: -6db
    send_1: 0db
}
song {
    loop 1..3
    #loop_a
}
";
    let with_send = update_mix_row(
        base,
        "a",
        &TrackMixMutation {
            volume_db: Some(-12.0),
            sends: vec![(String::from("send_1"), -3.0)],
            ..TrackMixMutation::default()
        },
    )
    .expect("mix send");
    let with_phase = set_track_phase_invert_in_source(&with_send, "b", true).expect("phase");
    let full_src =
        set_track_send_pre_fader_in_source(&with_phase, "a", "send_1", true).expect("prefader");

    let graph = compile(&full_src).graph.expect("compiled graph");
    let mut rt = AudioRuntime::new(48_000.0);
    load_graph_with_source_mix_extensions(&mut rt, graph, &full_src, false);
    rt.play();

    let mut launcher = LiveSessionLauncher::from_runtime(&rt);
    let mut punch = MasterPunchInFxProcessor::new(48_000.0);
    let mut left = [0.0_f32; 128];
    let mut right = [0.0_f32; 128];

    // Warm up internal DSP state for 8 blocks outside measurement.
    for _ in 0..8 {
        launcher.process_block(&mut rt, &mut left, &mut right, Some((0.0, 8.0)));
        punch.process_stereo(&mut left, &mut right, 128.0, rt.current_beat);
    }
    punch.set_pad(PunchInFxKind::Stutter16, true, 0.8);
    punch.set_pad(PunchInFxKind::DjFilterLp, true, 0.6);

    let mut launcher_allocs = 0usize;
    let mut punch_allocs = 0usize;
    for _ in 0..512 {
        launcher_allocs += measure_rt_allocations(|| {
            launcher.process_block(&mut rt, &mut left, &mut right, Some((0.0, 8.0)));
        });
        punch_allocs += measure_rt_allocations(|| {
            punch.process_stereo(&mut left, &mut right, 128.0, rt.current_beat);
        });
    }
    assert_eq!(
        punch_allocs, 0,
        "MasterPunchInFxProcessor::process_stereo allocated {punch_allocs} times across 512 blocks"
    );
    assert_eq!(
        launcher_allocs, 0,
        "AudioRuntime + TrackMixExtNode + LiveSessionLauncher allocated {launcher_allocs} times across 512 blocks"
    );
}
