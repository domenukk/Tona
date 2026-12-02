//! `M40.8` 24-Track / 64-Bar Large-Session `StudioCore::apply_intent` `< 25 ms` Latency Suite.

use std::{fmt::Write as _, time::Instant};

use tona_studio_core::StudioCore;
use tona_studio_protocol::{
    ids::{Beat, Db, Pan},
    intent::StudioIntent,
};

const TRACK_COUNT_24: usize = 24;
const RELEASE_INTENT_BUDGET_MS: f64 = 25.0;
const DEBUG_INTENT_BUDGET_MS: f64 = 180.0;

const fn active_intent_budget_ms() -> f64 {
    if cfg!(debug_assertions) {
        DEBUG_INTENT_BUDGET_MS
    } else {
        RELEASE_INTENT_BUDGET_MS
    }
}

fn build_24_track_64_bar_studio_script() -> String {
    let mut src = String::from(
        r#"bpm: 128
meter: 4/4
root: C3
scale: #minor

"#,
    );
    for idx in 0..8_usize {
        writeln!(
            src,
            "drum_{idx:02} = Drum(#kick, decay: {}ms).compress(ratio: 4)",
            180 + idx * 15
        )
        .expect("write drum track");
    }
    for idx in 0..16_usize {
        let cutoff = 600 + idx * 140;
        writeln!(
            src,
            "syn_{idx:02} = Saw(cutoff: {cutoff}hz, res: 0.25).lpf(cutoff: {}hz).reverb(mix: 0.14)",
            cutoff + 350
        )
        .expect("write synth track");
    }
    src.push_str("\nmix {\n");
    for idx in 0..8_usize {
        writeln!(src, "    drum_{idx:02}  -6db").expect("write drum mix");
    }
    for idx in 0..16_usize {
        writeln!(src, "    syn_{idx:02}   -8db").expect("write synth mix");
    }
    src.push_str("    master   0db\n}\n");

    let sections = [
        ("intro", 8_u32),
        ("build", 8),
        ("drop_a", 16),
        ("break_a", 8),
        ("drop_b", 16),
        ("outro", 8),
    ];
    for (sec, bars) in sections {
        writeln!(src, "\n#{sec} {bars}bars {{").expect("write section header");
        for idx in 0..8_usize {
            writeln!(
                src,
                "    drum_{idx:02}  [x _ _ _  x _ _ _  x _ _ _  x _ _ _]"
            )
            .expect("write drum pattern");
        }
        for idx in 0..16_usize {
            writeln!(src, "    syn_{idx:02}   [C3 _ Eb3 _  G3 _ Bb3 _]")
                .expect("write synth pattern");
        }
        src.push_str("}\n");
    }
    src.push_str(
        r#"
song {
    loop 1..65
"#,
    );
    for (sec, _) in sections {
        writeln!(src, "    #{sec}").expect("write song section");
    }
    src.push_str("    syn_00  1  _       dur: 64bars\n");
    for step in 0..6_u32 {
        let start_bar = 5 + step * 4;
        writeln!(
            src,
            "    syn_00  {start_bar}  #build  dur: 2bars  name: \"syn00_seg_{step}\""
        )
        .expect("write song clip");
    }
    src.push_str("}\n");
    tonalang::format_script(&src)
}

fn record_budget_check(violations: &mut Vec<String>, label: &str, elapsed_ms: f64) {
    let budget = active_intent_budget_ms();
    eprintln!("[M40.8 StudioCore] {label}: {elapsed_ms:.2} ms (budget < {budget:.1} ms)");
    if elapsed_ms >= budget {
        violations.push(format!(
            "{label} took {elapsed_ms:.2} ms, exceeding budget {budget:.1} ms (release target < {RELEASE_INTENT_BUDGET_MS:.1} ms)"
        ));
    }
}

#[test]
fn m40_8_24_track_64_bar_studio_core_intents_and_batched_multiclip_under_25ms() {
    let mut violations = Vec::new();
    let script = build_24_track_64_bar_studio_script();
    let mut core = StudioCore::new();
    let t_boot = Instant::now();
    core.apply_intent(StudioIntent::EditCodeText { new_text: script })
        .expect("bootstrap 24-track / 64-bar session");
    eprintln!(
        "[M40.8 StudioCore] bootstrap EditCodeText: {:.2} ms",
        t_boot.elapsed().as_secs_f64() * 1_000.0
    );
    core.clear_history();

    let non_master_tracks: Vec<_> = core
        .state()
        .tracks
        .iter()
        .filter(|t| !t.name.eq_ignore_ascii_case("master"))
        .map(|t| {
            (
                t.id,
                t.name.clone(),
                t.clips.iter().map(|c| c.id).collect::<Vec<_>>(),
            )
        })
        .collect();
    assert_eq!(non_master_tracks.len(), TRACK_COUNT_24);

    let syn00 = non_master_tracks
        .iter()
        .find(|(_, n, _)| n == "syn_00")
        .expect("syn_00 present");
    let syn00_tid = syn00.0;
    assert!(
        syn00.2.len() >= 6,
        "syn_00 must have >= 6 arrangement clips, got {}",
        syn00.2.len()
    );

    // 1. Tempo BPM intent
    let t_bpm = Instant::now();
    core.apply_intent(StudioIntent::SetTempoBpm { bpm: 132.0 })
        .expect("SetTempoBpm");
    record_budget_check(
        &mut violations,
        "SetTempoBpm",
        t_bpm.elapsed().as_secs_f64() * 1_000.0,
    );

    // 2. Track fader volume intent
    let t_vol = Instant::now();
    core.apply_intent(StudioIntent::SetTrackVolumeDb {
        track_id: syn00_tid,
        volume: Db(-4.5),
    })
    .expect("SetTrackVolumeDb");
    record_budget_check(
        &mut violations,
        "SetTrackVolumeDb",
        t_vol.elapsed().as_secs_f64() * 1_000.0,
    );

    // 3. Track stereo pan intent
    let t_pan = Instant::now();
    core.apply_intent(StudioIntent::SetTrackPan {
        track_id: syn00_tid,
        pan: Pan(0.25),
    })
    .expect("SetTrackPan");
    record_budget_check(
        &mut violations,
        "SetTrackPan",
        t_pan.elapsed().as_secs_f64() * 1_000.0,
    );

    // 4. Batched 6-clip PasteClips in a single AST pass + single undo step
    let paste_ids: Vec<_> = core
        .state()
        .find_track(syn00_tid)
        .expect("syn_00")
        .clips
        .iter()
        .filter(|c| c.name.contains("syn00_seg_") || c.source_clip_id.contains("syn00_seg_"))
        .take(6)
        .map(|c| c.id)
        .collect();
    assert_eq!(
        paste_ids.len(),
        6,
        "must locate all 6 named clips on syn_00"
    );
    let undo_before_paste = core.undo_depth();

    let t_paste = Instant::now();
    core.apply_intent(StudioIntent::PasteClips {
        target_track_id: syn00_tid,
        paste_at: Beat(128.0),
        clip_ids: paste_ids,
    })
    .expect("single-pass 6-clip PasteClips");
    record_budget_check(
        &mut violations,
        "PasteClips(6 clips)",
        t_paste.elapsed().as_secs_f64() * 1_000.0,
    );
    assert_eq!(
        core.undo_depth(),
        undo_before_paste + 1,
        "batched PasteClips must record exactly 1 atomic undo entry"
    );

    // 5. Batched 6-clip DeleteClips in a single AST pass + single undo step
    let delete_ids: Vec<_> = core
        .state()
        .find_track(syn00_tid)
        .expect("syn_00")
        .clips
        .iter()
        .filter(|c| c.name.contains("syn00_seg_") || c.source_clip_id.contains("syn00_seg_"))
        .take(6)
        .map(|c| c.id)
        .collect();
    let t_del = Instant::now();
    core.apply_intent(StudioIntent::DeleteClips {
        track_id: syn00_tid,
        clip_ids: delete_ids,
    })
    .expect("single-pass 6-clip DeleteClips");
    record_budget_check(
        &mut violations,
        "DeleteClips(6 clips)",
        t_del.elapsed().as_secs_f64() * 1_000.0,
    );
    for step in 0..6_u32 {
        assert!(
            !core
                .state()
                .code_text
                .contains(&format!("\"syn00_seg_{step}\"")),
            "deleted clip syn00_seg_{step} must be removed from song {{ }}"
        );
    }

    // Single Undo atomically restores all 6 deleted clips!
    assert!(core.undo().is_some());
    for step in 0..6_u32 {
        assert!(
            core.state()
                .code_text
                .contains(&format!("\"syn00_seg_{step}\"")),
            "single Undo must atomically restore syn00_seg_{step}"
        );
    }
    assert!(
        violations.is_empty(),
        "M40.8 StudioCore latency violations:\n{}",
        violations.join("\n")
    );
}
